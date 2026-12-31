//! R2 matter: draft validation, staging, fact-card adaptation (port of r2/matter.py).

use crate::canon::{content_sha256, is_date_string, is_safe_id, money, py_repr_opt, py_repr_quote};
use crate::domains::{resolve_adapter, shared_pack_id, Domain};
use crate::schema::validate_document;
use crate::{r2_contract, r2_input};
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use std::path::{Component, Path, PathBuf};

pub const SCHEMA_VERSION: &str = "r2.0";
pub const SUPPORTED_PACK: &str = "income-tax";

fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_path(path: &str) -> PathBuf {
    let p = Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    };
    normalize_path(&abs)
}

pub fn safe_path(path: &str, base: Option<&str>) -> Result<PathBuf, OrganError> {
    let resolved = resolve_path(path);
    if let Some(b) = base {
        let root = resolve_path(b);
        if resolved != root && !resolved.starts_with(&root) {
            return Err(r2_input(format!(
                "路径越出允许目录：{}",
                resolved.display()
            )));
        }
    }
    Ok(resolved)
}

fn safe_path_from(path: &Path, base: &Path) -> Result<PathBuf, OrganError> {
    let resolved = normalize_path(path);
    let root = normalize_path(base);
    if resolved != root && !resolved.starts_with(&root) {
        return Err(r2_input(format!(
            "路径越出允许目录：{}",
            resolved.display()
        )));
    }
    Ok(resolved)
}

fn os_error_text(err: &std::io::Error, target: &Path) -> String {
    let code = err.raw_os_error().unwrap_or(0);
    let msg = match err.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory",
        std::io::ErrorKind::PermissionDenied => "Permission denied",
        _ => "I/O error",
    };
    format!(
        "[Errno {}] {}: {}",
        code,
        msg,
        py_repr_quote(&target.to_string_lossy())
    )
}

pub fn read_json_file(path: &str) -> Result<JsonValue, OrganError> {
    let target = safe_path(path, None)?;
    let bytes = match std::fs::read(&target) {
        Ok(b) => b,
        Err(e) => {
            return Err(r2_input(format!(
                "无法读取 {}：{}",
                path,
                os_error_text(&e, &target)
            )))
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => {
            return Err(r2_input(format!(
                "无法读取 {}：'utf-8' codec can't decode byte",
                path
            )))
        }
    };
    match organ_core::json::parse(&text) {
        Ok(v) => Ok(v),
        Err(e) => Err(r2_input(format!("{} 不是合法 JSON：{}", path, e))),
    }
}

pub fn write_json(
    path: &Path,
    obj: &JsonValue,
    base: Option<&Path>,
) -> Result<PathBuf, OrganError> {
    let target = match base {
        Some(b) => safe_path_from(path, b)?,
        None => normalize_path(path),
    };
    let mut text = obj.to_python();
    text.push('\n');
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(&target, text.as_bytes()) {
        Ok(_) => Ok(target),
        Err(e) => Err(r2_input(format!(
            "无法写入 {}：{}",
            target.display(),
            os_error_text(&e, &target)
        ))),
    }
}

fn validate_fact_value(fact: &JsonValue) -> Result<(), OrganError> {
    if fact.as_object().is_none() {
        return Err(r2_input("facts 的元素必须是对象"));
    }
    let kind = fact.get("kind");
    let value = fact.get("value");
    let fact_id = py_str(fact.get("fact_id").unwrap_or(&JsonValue::Null));
    let kind_s = kind.and_then(|v| v.as_str());
    match kind_s {
        Some("amount") => {
            let normalized = match value {
                Some(JsonValue::Str(_)) => money(value),
                _ => None,
            };
            let ok = match (&normalized, value) {
                (Some(n), Some(JsonValue::Str(v))) => n == v,
                _ => false,
            };
            if !ok {
                return Err(r2_input(format!(
                    "事实 {}：amount 必须是两位小数金额字符串",
                    fact_id
                )));
            }
        }
        Some("count") => {
            let ok = match value {
                Some(JsonValue::Int(i)) => *i >= 0,
                _ => false,
            };
            if !ok {
                return Err(r2_input(format!("事实 {}：count 必须是非负整数", fact_id)));
            }
        }
        Some("ratio") => {
            let Some(JsonValue::Str(s)) = value else {
                return Err(r2_input(format!(
                    "事实 {}：ratio 必须是 0–1 字符串",
                    fact_id
                )));
            };
            let parsed = s.trim().parse::<f64>();
            let Ok(ratio) = parsed else {
                return Err(r2_input(format!(
                    "事实 {}：ratio 必须是 0–1 字符串",
                    fact_id
                )));
            };
            if !(0.0..=1.0).contains(&ratio) {
                return Err(r2_input(format!("事实 {}：ratio 超出 0–1", fact_id)));
            }
        }
        Some("date") => {
            if !is_date_string(value) {
                return Err(r2_input(format!(
                    "事实 {}：date 必须是 YYYY-MM-DD",
                    fact_id
                )));
            }
        }
        Some("boolean") => {
            if !matches!(value, Some(JsonValue::Bool(_))) {
                return Err(r2_input(format!("事实 {}：boolean 必须是布尔值", fact_id)));
            }
        }
        Some("text") => {
            let ok = matches!(value, Some(JsonValue::Str(s)) if !s.is_empty());
            if !ok {
                return Err(r2_input(format!("事实 {}：text 必须是非空字符串", fact_id)));
            }
        }
        Some(_) => {
            return Err(r2_contract(format!(
                "事实 {}：kind 非法 {}",
                fact_id,
                py_repr_opt(kind)
            )));
        }
        None => {
            if let Some(k) = kind {
                if !k.is_null() {
                    return Err(r2_contract(format!(
                        "事实 {}：kind 非法 {}",
                        fact_id,
                        k.py_repr()
                    )));
                }
            }
        }
    }
    Ok(())
}

pub fn adapter_of(obj: &JsonValue) -> Result<Domain, OrganError> {
    resolve_adapter(obj)
}

pub fn pack_id_of(obj: &JsonValue) -> Result<String, OrganError> {
    if obj.as_object().is_none() {
        return Err(r2_input("matter 必须是 JSON 对象"));
    }
    shared_pack_id(obj.get("coordinates"))
}

pub fn validate_input_gates(
    obj: &JsonValue,
    require_domain_facts: bool,
) -> Result<i64, OrganError> {
    if obj.as_object().is_none() {
        return Err(r2_input("matter 必须是 JSON 对象"));
    }
    let event = match obj.get("event") {
        Some(v) if v.as_object().is_some() => v,
        _ => return Err(r2_input("缺少事项 event（event_date/region）")),
    };
    let event_date = event.get("event_date");
    if !event_date.is_some_and(|v| v.truthy()) {
        return Err(r2_input("缺少事项日期 event.event_date"));
    }
    if !is_date_string(event_date) {
        return Err(r2_input("event.event_date 必须是 YYYY-MM-DD"));
    }
    if !event.get("region").is_some_and(|v| v.truthy()) {
        return Err(r2_input("缺少事项地区 event.region"));
    }
    let coordinates = match obj.get("coordinates") {
        Some(JsonValue::Array(items)) if items.len() == 2 => items.clone(),
        _ => {
            return Err(r2_input(
                "coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）",
            ))
        }
    };
    if coordinates[0] == coordinates[1] {
        return Err(r2_input("主坐标与对照坐标不得相同"));
    }
    for (index, coordinate) in coordinates.iter().enumerate() {
        if coordinate.as_object().is_none() {
            return Err(r2_input(format!("coordinates[{}] 必须是对象", index)));
        }
    }
    let adapter = resolve_adapter(obj)?;
    adapter.check_event(event)?;
    for (index, coordinate) in coordinates.iter().enumerate() {
        adapter.check_coordinate(index, coordinate, event)?;
    }
    adapter.check_primary(event, &coordinates[0])?;
    let facts = match obj.get("facts") {
        Some(JsonValue::Array(items)) if !items.is_empty() => items.clone(),
        _ => return Err(r2_input("facts 必须是非空数组")),
    };
    let mut seen: Vec<String> = Vec::new();
    for fact in &facts {
        validate_fact_value(fact)?;
        if let Some(JsonValue::Str(fact_id)) = fact.get("fact_id") {
            if seen.contains(fact_id) {
                return Err(r2_contract(format!("fact_id 重复：{}", fact_id)));
            }
            seen.push(fact_id.clone());
        }
    }
    if require_domain_facts {
        adapter.require_fact_values(&facts)?;
    }
    let date_s = event_date.and_then(|v| v.as_str()).unwrap_or("");
    let prefix: String = date_s.chars().take(4).collect();
    Ok(prefix.trim().parse::<i64>().unwrap_or(0))
}

pub fn open_blocking_pending(matter: &JsonValue) -> Vec<JsonValue> {
    let mut out = Vec::new();
    if let Some(items) = matter.get("pending").and_then(|v| v.as_array()) {
        for item in items {
            let blocking = matches!(item.get("blocking"), Some(JsonValue::Bool(true)));
            let status_open = item.get("status").and_then(|v| v.as_str()) == Some("open");
            if blocking && status_open {
                out.push(item.clone());
            }
        }
    }
    out
}

pub fn normalize_draft(draft: &JsonValue) -> Result<JsonValue, OrganError> {
    validate_input_gates(draft, false)?;
    let coords = draft
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    adapter_of(draft)?.verify_identities(&coords)?;
    let provided_hash = draft.get("content_sha256").cloned();
    let provided_storage = draft.get("storage").cloned();
    let mut matter = draft.clone();
    matter.remove("content_sha256");
    matter.remove("storage");
    if !matter.contains_key("stale") {
        matter.set(
            "stale",
            JsonValue::obj(vec![("is_stale", JsonValue::Bool(false))]),
        );
    }
    let matter_id = matter.get("matter_id").cloned().unwrap_or(JsonValue::Null);
    if !is_safe_id(Some(&matter_id)) {
        return Err(r2_contract(format!(
            "matter_id 不是合法 safeId：{}",
            matter_id.py_repr()
        )));
    }
    let matter_id_s = matter_id.as_str().unwrap_or("").to_string();
    let expected_storage = JsonValue::obj(vec![
        ("staging_dir", JsonValue::str(".staging")),
        (
            "file_name",
            JsonValue::str(format!("{}.matter.json", matter_id_s)),
        ),
    ]);
    if let Some(provided) = &provided_storage {
        if !provided.is_null() && provided != &expected_storage {
            return Err(r2_contract(format!(
                "storage 与契约暂存位不符：{}",
                provided.py_repr()
            )));
        }
    }
    matter.set("storage", expected_storage);
    let computed = content_sha256(&matter);
    if let Some(provided) = &provided_hash {
        if !provided.is_null() && provided.as_str() != Some(computed.as_str()) {
            return Err(r2_contract("提供的 content_sha256 与重算值不符"));
        }
    }
    matter.set("content_sha256", JsonValue::str(computed));
    let errors = validate_document("matter", &matter);
    if let Some(first) = errors.first() {
        return Err(r2_contract(format!("matter schema 违约：{}", first)));
    }
    Ok(matter)
}

pub fn init_matter(request_path: &str, out_dir: &str) -> Result<JsonValue, OrganError> {
    let draft = read_json_file(request_path)?;
    let matter = normalize_draft(&draft)?;
    let staging_str = Path::new(out_dir).join(".staging");
    let staging = safe_path(&staging_str.to_string_lossy(), None)?;
    std::fs::create_dir_all(&staging)
        .map_err(|e| r2_input(format!("无法创建目录：{}", os_error_text(&e, &staging))))?;
    let file_name = matter
        .get("storage")
        .and_then(|s| s.get("file_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let target = safe_path_from(&staging.join(&file_name), &staging)?;
    write_json(&target, &matter, Some(&staging))?;
    Ok(matter)
}

pub fn load_matter(path: &str) -> Result<JsonValue, OrganError> {
    let matter = read_json_file(path)?;
    validate_input_gates(&matter, false)?;
    let errors = validate_document("matter", &matter);
    if let Some(first) = errors.first() {
        return Err(r2_contract(format!("matter schema 违约：{}", first)));
    }
    if !is_safe_id(matter.get("matter_id")) {
        return Err(r2_contract("matter_id 不是合法 safeId"));
    }
    let matter_id = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let expected_storage = JsonValue::obj(vec![
        ("staging_dir", JsonValue::str(".staging")),
        (
            "file_name",
            JsonValue::str(format!("{}.matter.json", matter_id)),
        ),
    ]);
    if matter.get("storage") != Some(&expected_storage) {
        return Err(r2_contract("matter.storage 与契约暂存位不符"));
    }
    if matter.get("content_sha256").and_then(|v| v.as_str())
        != Some(content_sha256(&matter).as_str())
    {
        return Err(r2_contract("matter.content_sha256 与内容不符"));
    }
    let coords = matter
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    adapter_of(&matter)?.verify_identities(&coords)?;
    Ok(matter)
}
