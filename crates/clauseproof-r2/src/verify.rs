//! R2 decision verify: independent rerun, compare, publish (port of r2/verify.py).

use crate::canon::{
    artifact_sha256, content_sha256, facts_sha256, is_safe_id, is_safe_id_str, json_display, money,
};
use crate::decision::{
    build_decision, report_verdict, run_coordinates, unique_keys_public as unique_keys, Report,
};
use crate::domains::{resolve_adapter, Domain};
use crate::matter::{open_blocking_pending, safe_path};
use crate::schema::validate_document;
use crate::{r2_contract, r2_input, VerifyOutcome};
use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use regex::Regex;
use std::sync::OnceLock;

pub const SCHEMA_VERSION: &str = "r2.0";
pub const VERIFY_SUFFIX: &str = "-V1";
pub const NOTES_RECOMPUTED: &str = "本回执由 matter 事实卡独立重跑生成；decision 的金额与结论只在重算完成后逐项比对时读取，不作为计算输入。";
pub const NOTES_BLOCKED: &str = "存在 open blocking pending，未执行逐项金额比对；coordinate_results 的金额仅为事实卡重跑的中间结果，不构成确定结论。";
pub const NOTES_VIOLATION: &str =
    "decision 违反契约，未执行逐项金额比对；coordinate_results 仅来自事实卡重跑。";

fn sha256_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Fa-f0-9]{64}$").unwrap())
}

fn render_json_bytes(obj: &JsonValue) -> Vec<u8> {
    let mut s = obj.to_python();
    s.push('\n');
    s.into_bytes()
}

fn os_err_text(err: &std::io::Error, target: &std::path::Path) -> String {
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
        crate::canon::py_repr_quote(&target.to_string_lossy())
    )
}

pub fn read_decision(path: &str) -> Result<(JsonValue, Vec<u8>), OrganError> {
    let target = safe_path(path, None)?;
    let data = match std::fs::read(&target) {
        Ok(d) => d,
        Err(e) => {
            return Err(r2_input(format!(
                "无法读取 decision {}：{}",
                path,
                os_err_text(&e, &target)
            )))
        }
    };
    let text = match std::str::from_utf8(&data) {
        Ok(t) => t,
        Err(_) => {
            return Err(r2_input(format!(
                "{} 不是合法 JSON：'utf-8' codec can't decode byte",
                path
            )))
        }
    };
    let obj = match organ_core::json::parse(text) {
        Ok(v) => v,
        Err(e) => return Err(r2_input(format!("{} 不是合法 JSON：{}", path, e))),
    };
    if obj.as_object().is_none() {
        return Err(r2_contract("decision 必须是 JSON 对象"));
    }
    Ok((obj, data))
}

pub fn verify_id_for(matter_id: &str) -> Result<String, OrganError> {
    let max = 64 - VERIFY_SUFFIX.len();
    let base: String = matter_id.chars().take(max).collect();
    let trimmed = base.trim_end_matches(['.', '_', '-']).to_string();
    let base = if trimmed.is_empty() {
        "V".to_string()
    } else {
        trimmed
    };
    let candidate = format!("{}{}", base, VERIFY_SUFFIX);
    if !is_safe_id_str(&candidate) {
        return Err(r2_contract("verify_id 不能由 matter_id 派生为 safeId"));
    }
    Ok(candidate)
}

fn decision_storage(matter_id: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("staging_dir", JsonValue::str(".staging")),
        (
            "file_name",
            JsonValue::str(format!("{}.decision.json", matter_id)),
        ),
    ])
}

fn verify_storage(matter_id: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("staging_dir", JsonValue::str(".staging")),
        (
            "file_name",
            JsonValue::str(format!("{}.verify.json", matter_id)),
        ),
    ])
}

struct Identity {
    decision_id: String,
    decision_sha256: String,
}

fn identity(decision: &JsonValue, _matter: &JsonValue) -> Result<Identity, OrganError> {
    let decision_id = decision.get("decision_id");
    if !is_safe_id(decision_id) {
        return Err(r2_contract("decision_id 不是 safeId，无法生成 verify"));
    }
    if !is_safe_id(decision.get("matter_id")) {
        return Err(r2_contract(
            "decision.matter_id 不是 safeId，无法生成 verify",
        ));
    }
    let declared = decision.get("content_sha256");
    let declared_s = match declared {
        Some(JsonValue::Str(s)) if sha256_re().is_match(s) => s.clone(),
        _ => {
            return Err(r2_contract(
                "decision.content_sha256 不是 64 位十六进制，无法生成 verify",
            ))
        }
    };
    Ok(Identity {
        decision_id: decision_id
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        decision_sha256: declared_s,
    })
}

struct StaleStatus {
    is_stale: bool,
    reason: Option<String>,
}

fn stale_status(decision: &JsonValue, matter: &JsonValue) -> StaleStatus {
    let raw = decision
        .get("stale")
        .filter(|v| v.as_object().is_some())
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let mut reasons: Vec<String> = Vec::new();
    if matches!(raw.get("is_stale"), Some(JsonValue::Bool(true))) {
        reasons.push("decision.stale.is_stale=true".to_string());
    }
    let declared_basis = raw.get("based_on_matter_sha256");
    let current = matter.get("content_sha256");
    if declared_basis != current {
        reasons.push(format!(
            "decision 基于旧事实卡：stale.based_on_matter_sha256={}，当前 matter.content_sha256={}",
            crate::canon::py_repr_opt(declared_basis),
            crate::canon::py_repr_opt(current)
        ));
    }
    StaleStatus {
        is_stale: !reasons.is_empty(),
        reason: if reasons.is_empty() {
            None
        } else {
            Some(reasons.join("；"))
        },
    }
}

fn req(cond: bool, msg: impl Into<String>) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg.into())
    }
}

fn check_internal(
    decision: &JsonValue,
    matter: &JsonValue,
    stale: &StaleStatus,
    adapter: Domain,
) -> Result<(), String> {
    let errors = validate_document("decision", decision);
    if let Some(first) = errors.first() {
        return Err(format!("decision schema 违约：{}", first));
    }
    req(
        decision.get("schema_version").and_then(|v| v.as_str()) == Some(SCHEMA_VERSION),
        "decision.schema_version 非法",
    )?;
    req(
        is_safe_id(decision.get("decision_id")),
        "decision.decision_id 不是 safeId",
    )?;
    req(
        is_safe_id(decision.get("matter_id")),
        "decision.matter_id 不是 safeId",
    )?;
    req(
        decision.get("matter_id") == matter.get("matter_id"),
        "decision.matter_id 与 matter 不符",
    )?;
    let status = decision
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    req(
        ["draft", "staged", "blocked", "incomplete", "rejected"].contains(&status),
        "decision.status 非法",
    )?;
    let raw_stale = decision.get("stale");
    req(
        raw_stale.is_some_and(|v| v.as_object().is_some()),
        "decision.stale 缺失",
    )?;
    let raw_stale = raw_stale.unwrap();
    req(
        decision.get("matter_sha256") == raw_stale.get("based_on_matter_sha256"),
        "decision.matter_sha256 与 stale.based_on_matter_sha256 不符",
    )?;
    req(
        decision.get("facts_sha256").and_then(|v| v.as_str())
            == Some(facts_sha256(decision.get("facts").unwrap_or(&JsonValue::Null)).as_str()),
        "decision.facts_sha256 与 facts 不符",
    )?;
    let results = match decision.get("results") {
        Some(JsonValue::Array(items)) if items.len() == 2 => items.clone(),
        _ => return Err("decision.results 必须恰好 2 项".to_string()),
    };
    for (index, result) in results.iter().enumerate() {
        req(
            result.as_object().is_some(),
            "decision.results 项必须是对象",
        )?;
        req(
            result.get("coordinate_index").and_then(|v| v.as_i64()) == Some(index as i64),
            format!("results[{}].coordinate_index 顺序错误", index),
        )?;
        let expected_role = if index == 0 { "primary" } else { "contrast" };
        req(
            result.get("coordinate_role").and_then(|v| v.as_str()) == Some(expected_role),
            format!("results[{}].coordinate_role 错误", index),
        )?;
        req(
            result.get("facts_sha256") == decision.get("facts_sha256"),
            format!(
                "results[{}].facts_sha256 与 decision.facts_sha256 不符",
                index
            ),
        )?;
        let records = result
            .get("records")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        req(
            !records.is_empty(),
            format!("results[{}] 无 records", index),
        )?;
        let mut keys: Vec<String> = Vec::new();
        for record in &records {
            req(
                record.as_object().is_some() && is_safe_id(record.get("record_key")),
                format!("results[{}] record_key 不是 safeId", index),
            )?;
            req(
                adapter.owns_record(record.get("organ_record_id")),
                format!(
                    "跨域记录：{} 不属于 {}（两域不得混算）",
                    crate::decision::py_repr_string_opt(record.get("organ_record_id")),
                    adapter.pack_id()
                ),
            )?;
            keys.push(
                record
                    .get("record_key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            );
        }
        let unique: std::collections::BTreeSet<String> = keys.iter().cloned().collect();
        req(
            keys.len() == unique.len(),
            format!("results[{}] record_key 重复", index),
        )?;
    }
    let primary_keys: Vec<String> = results[0]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|r| {
                    r.get("record_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    let contrast_keys: Vec<String> = results[1]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|r| {
                    r.get("record_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    req(
        primary_keys == contrast_keys,
        "decision 主/对照记录无法按 record_key 对齐",
    )?;
    let matter_id = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    req(
        decision.get("storage") == Some(&decision_storage(matter_id)),
        "decision.storage 与契约暂存位不符",
    )?;
    let integrity = decision.get("integrity");
    req(
        integrity.is_some_and(|v| {
            v.as_object().is_some()
                && v.get("scope").and_then(|s| s.as_str()) == Some("artifact_bytes_only")
        }),
        "decision.integrity.scope 非法",
    )?;
    let integrity = integrity.unwrap();
    req(
        matches!(
            integrity.get("asserts_correctness"),
            Some(JsonValue::Bool(false))
        ),
        "decision.integrity.asserts_correctness 必须为 false",
    )?;
    req(
        integrity.get("artifact_sha256").and_then(|v| v.as_str())
            == Some(artifact_sha256(decision).as_str()),
        "decision.integrity.artifact_sha256 与工件不符",
    )?;
    let recompute = decision.get("recompute");
    req(
        recompute.is_some_and(|v| {
            v.as_object().is_some()
                && v.get("scope").and_then(|s| s.as_str()) == Some("independent_rerun")
                && v.get("status").and_then(|s| s.as_str()) == Some("not_run")
        }),
        "decision.recompute 只允许 independent_rerun/not_run",
    )?;
    if !stale.is_stale {
        req(
            decision.get("facts") == matter.get("facts"),
            "decision.facts 与当前 matter.facts 不一致",
        )?;
        req(
            decision.get("coordinates") == matter.get("coordinates"),
            "decision.coordinates 与当前 matter 不一致",
        )?;
    }
    Ok(())
}

fn check_blocked_decision(decision: &JsonValue) -> Result<(), String> {
    let status = decision
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    req(
        status == "blocked" || status == "incomplete",
        format!(
            "存在 open blocking pending，但 decision.status={} 未标记阻断",
            crate::decision::py_repr_string_opt(decision.get("status"))
        ),
    )?;
    if let Some(results) = decision.get("results").and_then(|v| v.as_array()) {
        for result in results {
            if let Some(records) = result.get("records").and_then(|v| v.as_array()) {
                for record in records {
                    req(
                        record.get("verdict").and_then(|v| v.as_str()) == Some("blocked"),
                        format!(
                            "阻断 pending 下 record {} 给出了确定结论",
                            crate::decision::py_repr_string_opt(record.get("record_key"))
                        ),
                    )?;
                    req(
                        !record.contains_key("amount"),
                        format!(
                            "阻断 pending 下 record {} 写了金额",
                            crate::decision::py_repr_string_opt(record.get("record_key"))
                        ),
                    )?;
                }
            }
        }
    }
    Ok(())
}

type ExpectedRecord = (String, String, Option<String>);

fn expected_records(report: &Report, masked: bool, adapter: Domain) -> Vec<ExpectedRecord> {
    let keys = unique_keys(&report.findings, adapter);
    let mut records = Vec::new();
    for (index, finding) in report.findings.iter().enumerate() {
        if masked {
            records.push((keys[index].clone(), "blocked".to_string(), None));
        } else {
            records.push((
                keys[index].clone(),
                finding.verdict.clone(),
                adapter.record_amount(&finding.key, &finding.evidence),
            ));
        }
    }
    records
}

type PerCoordinate = Vec<(i64, i64)>;

fn compare_records(
    decision: &JsonValue,
    expected: &[Vec<ExpectedRecord>],
) -> Result<(PerCoordinate, Option<JsonValue>), String> {
    let results = match decision.get("results") {
        Some(JsonValue::Array(items)) if items.len() == 2 => items.clone(),
        _ => return Err("decision.results 必须恰好 2 项".to_string()),
    };
    let mut per: Vec<(i64, i64)> = Vec::new();
    let mut first: Option<JsonValue> = None;
    for (index, coordinate_expected) in expected.iter().enumerate() {
        let result = &results[index];
        req(
            result.as_object().is_some(),
            format!("results[{}] 必须是对象", index),
        )?;
        let actual_records = match result.get("records") {
            Some(JsonValue::Array(items)) => items.clone(),
            _ => return Err(format!("results[{}].records 缺失", index)),
        };
        let mut actual_keys: Vec<String> = Vec::new();
        for record in &actual_records {
            match record.get("record_key") {
                Some(JsonValue::Str(s)) if record.as_object().is_some() => {
                    actual_keys.push(s.clone())
                }
                _ => return Err(format!("results[{}] 记录缺少 record_key", index)),
            }
        }
        let expected_keys: Vec<String> = coordinate_expected
            .iter()
            .map(|(k, _, _)| k.clone())
            .collect();
        req(
            actual_keys == expected_keys,
            format!("results[{}] 记录无法按 record_key 与重跑对齐", index),
        )?;
        let compared = coordinate_expected.len() as i64;
        let mut matched = 0i64;
        for (item, record) in coordinate_expected.iter().zip(actual_records.iter()) {
            let (key, verdict, amount) = item;
            let mut record_ok = true;
            let actual_verdict = record.get("verdict");
            if actual_verdict.and_then(|v| v.as_str()) != Some(verdict.as_str()) {
                record_ok = false;
                if first.is_none() {
                    first = Some(JsonValue::obj(vec![
                        ("record_key", JsonValue::str(key.clone())),
                        ("field", JsonValue::str("verdict")),
                        ("expected", JsonValue::str(verdict.clone())),
                        ("actual", JsonValue::str(json_display(actual_verdict))),
                    ]));
                }
            }
            let actual_amount = record.get("amount");
            let actual_money = money(actual_amount);
            if actual_money != *amount {
                record_ok = false;
                if first.is_none() {
                    let actual_display = match &actual_money {
                        Some(m) => m.clone(),
                        None => json_display(actual_amount),
                    };
                    first = Some(JsonValue::obj(vec![
                        ("record_key", JsonValue::str(key.clone())),
                        ("field", JsonValue::str("amount")),
                        (
                            "expected",
                            JsonValue::str(json_display(
                                amount.as_ref().map(|a| JsonValue::str(a.clone())).as_ref(),
                            )),
                        ),
                        ("actual", JsonValue::str(actual_display)),
                    ]));
                }
            }
            if record_ok {
                matched += 1;
            }
        }
        per.push((compared, matched));
    }
    Ok((per, first))
}

const COMPARE_FIELDS: [&str; 16] = [
    "differences",
    "applicability",
    "results",
    "coordinates",
    "facts",
    "pending",
    "status",
    "stale",
    "disclaimer",
    "schema_version",
    "decision_id",
    "matter_id",
    "matter_sha256",
    "facts_sha256",
    "storage",
    "recompute",
];

fn same_scalar(expected: &JsonValue, actual: Option<&JsonValue>) -> bool {
    let Some(actual) = actual else {
        return matches!(expected, JsonValue::Null);
    };
    match (expected, actual) {
        (JsonValue::Null, JsonValue::Null) => true,
        (JsonValue::Bool(a), JsonValue::Bool(b)) => a == b,
        (JsonValue::Str(a), JsonValue::Str(b)) => a == b,
        (JsonValue::Int(a), JsonValue::Int(b)) => a == b,
        (JsonValue::BigInt(a), JsonValue::BigInt(b)) => a == b,
        (JsonValue::Float(a), JsonValue::Float(b)) => a == b,
        _ => false,
    }
}

fn first_field_diff(
    expected: &JsonValue,
    actual: Option<&JsonValue>,
    path: &str,
) -> Option<(String, String, String)> {
    if let Some(epairs) = expected.as_object() {
        let Some(JsonValue::Object(apairs)) = actual else {
            return Some((
                path.to_string(),
                json_display(Some(expected)),
                json_display(actual),
            ));
        };
        for (key, eval) in epairs {
            let child = format!("{}.{}", path, key);
            match apairs.iter().find(|(k, _)| k == key) {
                None => return Some((child, json_display(Some(eval)), "(missing)".to_string())),
                Some((_, aval)) => {
                    if let Some(d) = first_field_diff(eval, Some(aval), &child) {
                        return Some(d);
                    }
                }
            }
        }
        for (key, aval) in apairs {
            if !epairs.iter().any(|(k, _)| k == key) {
                let child = format!("{}.{}", path, key);
                return Some((child, "(absent)".to_string(), json_display(Some(aval))));
            }
        }
        return None;
    }
    if let Some(eitems) = expected.as_array() {
        let Some(JsonValue::Array(aitems)) = actual else {
            return Some((
                path.to_string(),
                json_display(Some(expected)),
                json_display(actual),
            ));
        };
        if eitems.len() != aitems.len() {
            return Some((
                format!("{}.length", path),
                eitems.len().to_string(),
                aitems.len().to_string(),
            ));
        }
        for (index, (left, right)) in eitems.iter().zip(aitems.iter()).enumerate() {
            if let Some(d) = first_field_diff(left, Some(right), &format!("{}[{}]", path, index)) {
                return Some(d);
            }
        }
        return None;
    }
    if same_scalar(expected, actual) {
        return None;
    }
    Some((
        path.to_string(),
        json_display(Some(expected)),
        json_display(actual),
    ))
}

fn anchor_record_key(field: &str, expected_decision: &JsonValue, fallback: &str) -> String {
    let re_diff = Regex::new(r"^differences\[([0-9]+)\]").unwrap();
    if let Some(caps) = re_diff.captures(field) {
        let index: usize = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
        if let Some(differences) = expected_decision
            .get("differences")
            .and_then(|v| v.as_array())
        {
            if let Some(diff) = differences.get(index) {
                let key = diff.get("record_key");
                if is_safe_id(key) {
                    return key.and_then(|v| v.as_str()).unwrap_or(fallback).to_string();
                }
            }
        }
    }
    let re_rec = Regex::new(r"^results\[([0-9]+)\]\.records\[([0-9]+)\]").unwrap();
    if let Some(caps) = re_rec.captures(field) {
        let ci: usize = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
        let ri: usize = caps.get(2).unwrap().as_str().parse().unwrap_or(0);
        if let Some(results) = expected_decision.get("results").and_then(|v| v.as_array()) {
            if let Some(result) = results.get(ci) {
                if let Some(records) = result.get("records").and_then(|v| v.as_array()) {
                    if let Some(record) = records.get(ri) {
                        let key = record.get("record_key");
                        if is_safe_id(key) {
                            return key.and_then(|v| v.as_str()).unwrap_or(fallback).to_string();
                        }
                    }
                }
            }
        }
    }
    fallback.to_string()
}

fn compare_decision(
    decision: &JsonValue,
    expected_decision: &JsonValue,
    matter_id: &str,
) -> Option<JsonValue> {
    let fallback = if is_safe_id_str(matter_id) {
        matter_id
    } else {
        "decision"
    };
    for field in COMPARE_FIELDS {
        let exp_val = expected_decision
            .get(field)
            .cloned()
            .unwrap_or(JsonValue::Null);
        let actual_val = decision.get(field);
        if let Some((path, expected, actual)) = first_field_diff(&exp_val, actual_val, field) {
            let key = anchor_record_key(&path, expected_decision, fallback);
            return Some(JsonValue::obj(vec![
                ("record_key", JsonValue::str(key)),
                ("field", JsonValue::str(path)),
                ("expected", JsonValue::str(expected)),
                ("actual", JsonValue::str(actual)),
            ]));
        }
    }
    None
}

fn validate_verify(verify: &JsonValue) -> Result<(), OrganError> {
    let errors = validate_document("decision-verify", verify);
    if let Some(first) = errors.first() {
        return Err(r2_contract(format!("verify schema 违约：{}", first)));
    }
    Ok(())
}

struct BuildVerifyInput<'a> {
    matter: &'a JsonValue,
    decision: &'a JsonValue,
    identity: &'a Identity,
    integrity_matched: bool,
    recompute_status: &'a str,
    per: &'a [(i64, i64)],
    first: Option<&'a JsonValue>,
    stale: &'a StaleStatus,
    amounts: &'a [String],
    verdicts: &'a [String],
    outcome: &'a str,
    exit_code: i32,
    notes: &'a str,
}

fn build_verify(inp: BuildVerifyInput) -> Result<JsonValue, OrganError> {
    let digest = facts_sha256(inp.matter.get("facts").unwrap_or(&JsonValue::Null));
    let coords = inp
        .matter
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut coordinate_results: Vec<JsonValue> = Vec::new();
    for (index, coordinate) in coords.iter().enumerate() {
        let (compared, matched) = inp.per.get(index).cloned().unwrap_or((0, 0));
        let c_exit = if compared > 0 && matched == compared {
            0
        } else {
            1
        };
        coordinate_results.push(JsonValue::obj(vec![
            ("coordinate_index", JsonValue::Int(index as i64)),
            (
                "coordinate_role",
                JsonValue::str(if index == 0 { "primary" } else { "contrast" }),
            ),
            (
                "year",
                JsonValue::Int(coordinate.get("year").and_then(|v| v.as_i64()).unwrap_or(0)),
            ),
            (
                "region",
                coordinate.get("region").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "ruleset",
                coordinate
                    .get("ruleset")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            ("facts_sha256", JsonValue::str(digest.clone())),
            (
                "recomputed_result_amount",
                JsonValue::str(inp.amounts.get(index).cloned().unwrap_or_default()),
            ),
            (
                "recomputed_verdict",
                JsonValue::str(inp.verdicts.get(index).cloned().unwrap_or_default()),
            ),
            ("exit_code", JsonValue::Int(c_exit)),
            ("records_compared", JsonValue::Int(compared)),
            ("records_matched", JsonValue::Int(matched)),
        ]));
    }
    let compared_total: i64 = inp.per.iter().map(|(c, _)| *c).sum();
    let matched_total: i64 = inp.per.iter().map(|(_, m)| *m).sum();
    let mut recompute_pairs: Vec<(String, JsonValue)> = vec![
        ("mode".to_string(), JsonValue::str("independent_rerun")),
        (
            "status".to_string(),
            JsonValue::str(inp.recompute_status.to_string()),
        ),
        (
            "records_compared".to_string(),
            JsonValue::Int(compared_total),
        ),
        ("records_matched".to_string(), JsonValue::Int(matched_total)),
    ];
    if let Some(first) = inp.first {
        recompute_pairs.push(("first_divergence".to_string(), first.clone()));
    }
    let recompute = JsonValue::Object(recompute_pairs);
    let mut stale_pairs: Vec<(String, JsonValue)> = vec![
        ("is_stale".to_string(), JsonValue::Bool(inp.stale.is_stale)),
        (
            "based_on_decision_sha256".to_string(),
            JsonValue::str(inp.identity.decision_sha256.clone()),
        ),
    ];
    if let Some(reason) = &inp.stale.reason {
        if !reason.is_empty() {
            stale_pairs.push(("reason".to_string(), JsonValue::str(reason.clone())));
        }
    }
    let verify_stale = JsonValue::Object(stale_pairs);
    let matter_id = inp
        .matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let verify_id = verify_id_for(matter_id)?;
    let mut verify = JsonValue::obj(vec![
        ("schema_version", JsonValue::str(SCHEMA_VERSION)),
        ("verify_id", JsonValue::str(verify_id)),
        ("matter_id", JsonValue::str(matter_id.to_string())),
        (
            "matter_sha256",
            inp.matter
                .get("content_sha256")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "decision_id",
            JsonValue::str(inp.identity.decision_id.clone()),
        ),
        (
            "decision_sha256",
            JsonValue::str(inp.identity.decision_sha256.clone()),
        ),
        (
            "numbers_source",
            JsonValue::str("recomputed_from_matter_facts"),
        ),
        ("trusted_decision_numbers", JsonValue::Bool(false)),
        (
            "integrity",
            JsonValue::obj(vec![
                ("scope", JsonValue::str("artifact_bytes_only")),
                (
                    "decision_sha256_matched",
                    JsonValue::Bool(inp.integrity_matched),
                ),
                ("asserts_correctness", JsonValue::Bool(false)),
            ]),
        ),
        ("recompute", recompute),
        ("coordinate_results", JsonValue::Array(coordinate_results)),
        ("exit_code", JsonValue::Int(inp.exit_code as i64)),
        ("outcome", JsonValue::str(inp.outcome.to_string())),
        ("stale", verify_stale),
        ("storage", verify_storage(matter_id)),
        ("notes", JsonValue::str(inp.notes.to_string())),
    ]);
    let c = content_sha256(&verify);
    verify.set("content_sha256", JsonValue::str(c));
    validate_verify(&verify)?;
    Ok(verify)
}

fn atomic_write_bytes(path: &std::path::Path, data: &[u8]) -> Result<(), OrganError> {
    let parent = path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let tmp = parent.join(format!(".tmp-{}.part", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, data) {
        let _ = std::fs::remove_file(&tmp);
        return Err(r2_input(format!("无法写入 {}：{}", path.display(), e)));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(r2_input(format!("无法写入 {}：{}", path.display(), e)));
    }
    Ok(())
}

fn newline_err() {}

pub fn verify_and_publish(
    matter: &JsonValue,
    basis: &Basis,
    decision: &JsonValue,
    decision_bytes: &[u8],
    out_dir: &str,
) -> Result<VerifyOutcome, OrganError> {
    let adapter = resolve_adapter(matter)?;
    let ident = identity(decision, matter)?;
    let computed = content_sha256(decision);
    let integrity_matched = ident.decision_sha256 == computed;
    let stale = stale_status(decision, matter);
    let blocking = !open_blocking_pending(matter).is_empty();
    let mut violation: Option<String> = None;
    if integrity_matched {
        if let Err(v) = check_internal(decision, matter, &stale, adapter) {
            violation = Some(v);
        }
    }
    let (_adapter, reports) = run_coordinates(matter, basis)?;
    let expected: Vec<Vec<ExpectedRecord>> = reports
        .iter()
        .map(|r| expected_records(r, blocking, adapter))
        .collect();
    let mut amounts: Vec<String> = Vec::new();
    for r in &reports {
        amounts.push(adapter.result_amount(&r.findings)?);
    }
    let verdicts: Vec<String> = reports
        .iter()
        .map(|r| {
            if blocking {
                "blocked".to_string()
            } else {
                report_verdict(&r.findings)
            }
        })
        .collect();
    let expected_decision = build_decision(matter, &reports, Some(basis))?;
    if integrity_matched && violation.is_none() && blocking {
        if let Err(v) = check_blocked_decision(decision) {
            violation = Some(v);
        }
    }
    let mut per: Vec<(i64, i64)> = vec![(0, 0), (0, 0)];
    let mut first: Option<JsonValue> = None;
    let recompute_status: String;
    let mut message: String;
    if violation.is_some() || blocking {
        recompute_status = "blocked".to_string();
        message = violation
            .clone()
            .unwrap_or_else(|| "存在 open blocking pending，未执行逐项比对".to_string());
    } else {
        match compare_records(decision, &expected) {
            Err(v) => {
                if integrity_matched {
                    violation = Some(v.clone());
                }
                per = vec![(0, 0), (0, 0)];
                first = None;
                recompute_status = "blocked".to_string();
                message = violation.clone().unwrap_or(v);
            }
            Ok((per_, first_)) => {
                let structural = compare_decision(
                    decision,
                    &expected_decision,
                    matter
                        .get("matter_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                );
                let structural_is_none = structural.is_none();
                per = per_;
                first = if first_.is_none() { structural } else { first_ };
                let compared_total: i64 = per.iter().map(|(c, _)| *c).sum();
                let matched_total: i64 = per.iter().map(|(_, m)| *m).sum();
                recompute_status = if compared_total == matched_total
                    && compared_total > 0
                    && structural_is_none
                {
                    "matched".to_string()
                } else {
                    "mismatched".to_string()
                };
                message = if recompute_status == "matched" {
                    "独立重跑与 decision 逐项一致（records/differences/applicability）".to_string()
                } else {
                    "独立重跑与 decision 不一致".to_string()
                };
            }
        }
    }
    let outcome: &str;
    let exit_code: i32;
    if let Some(v) = &violation {
        outcome = "contract_violation";
        exit_code = 3;
        message = v.clone();
    } else if !integrity_matched {
        outcome = "mismatched";
        exit_code = 1;
        message =
            "decision 内容哈希与声明不符（integrity.decision_sha256_matched=false）".to_string();
    } else if stale.is_stale {
        outcome = "mismatched";
        exit_code = 1;
        message = format!(
            "decision 已过期：{}",
            stale.reason.clone().unwrap_or_else(|| "stale".to_string())
        );
    } else if blocking || recompute_status != "matched" {
        outcome = "mismatched";
        exit_code = 1;
    } else {
        outcome = "matched";
        exit_code = 0;
    }
    let notes = if violation.is_some() {
        NOTES_VIOLATION
    } else if blocking {
        NOTES_BLOCKED
    } else {
        NOTES_RECOMPUTED
    };
    let verify = build_verify(BuildVerifyInput {
        matter,
        decision,
        identity: &ident,
        integrity_matched,
        recompute_status: &recompute_status,
        per: &per,
        first: first.as_ref(),
        stale: &stale,
        amounts: &amounts,
        verdicts: &verdicts,
        outcome,
        exit_code,
        notes,
    })?;
    let _ = newline_err;
    let root = safe_path(out_dir, None)?;
    std::fs::create_dir_all(&root).map_err(|e| r2_input(format!("无法创建目录：{}", e)))?;
    let staging_str = root.join(".staging");
    let staging = safe_path(
        &staging_str.to_string_lossy(),
        Some(&root.to_string_lossy()),
    )?;
    std::fs::create_dir_all(&staging).map_err(|e| r2_input(format!("无法创建目录：{}", e)))?;
    let verify_bytes = render_json_bytes(&verify);
    let matter_id = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let verify_path = safe_path(
        &staging
            .join(format!("{}.verify.json", matter_id))
            .to_string_lossy(),
        Some(&staging.to_string_lossy()),
    )?;
    atomic_write_bytes(&verify_path, &verify_bytes)?;
    let mut published_files: Vec<String> = Vec::new();
    if exit_code == 0 {
        let matter_bytes = render_json_bytes(matter);
        let matter_name = format!("{}.matter.json", matter_id);
        let decision_name = format!("{}.decision.json", matter_id);
        let verify_name = format!("{}.verify.json", matter_id);
        atomic_write_bytes(
            &safe_path(
                &staging.join(&matter_name).to_string_lossy(),
                Some(&staging.to_string_lossy()),
            )?,
            &matter_bytes,
        )?;
        atomic_write_bytes(
            &safe_path(
                &staging.join(&decision_name).to_string_lossy(),
                Some(&staging.to_string_lossy()),
            )?,
            decision_bytes,
        )?;
        atomic_write_bytes(
            &safe_path(
                &root.join(&matter_name).to_string_lossy(),
                Some(&root.to_string_lossy()),
            )?,
            &matter_bytes,
        )?;
        atomic_write_bytes(
            &safe_path(
                &root.join(&decision_name).to_string_lossy(),
                Some(&root.to_string_lossy()),
            )?,
            decision_bytes,
        )?;
        atomic_write_bytes(
            &safe_path(
                &root.join(&verify_name).to_string_lossy(),
                Some(&root.to_string_lossy()),
            )?,
            &verify_bytes,
        )?;
        published_files = vec![matter_name, decision_name, verify_name];
    }
    Ok(VerifyOutcome {
        verify,
        published: !published_files.is_empty(),
        published_files,
        message,
        exit_code,
    })
}

pub fn default_decision_path(out_dir: &str, matter_id: &str) -> String {
    std::path::Path::new(out_dir)
        .join(".staging")
        .join(format!("{}.decision.json", matter_id))
        .to_string_lossy()
        .to_string()
}
