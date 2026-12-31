//! R2 contract schema validation (JSON Schema draft-07 subset; port of r2/schema.py).

use crate::canon::dump_json;
use organ_core::json::{py_str, JsonValue};
use regex::Regex;
use std::sync::OnceLock;

const MATTER_SCHEMA: &str = include_str!("../../../docs/schemas/matter.schema.json");
const DECISION_SCHEMA: &str = include_str!("../../../docs/schemas/decision.schema.json");
const VERIFY_SCHEMA: &str = include_str!("../../../docs/schemas/decision-verify.schema.json");

fn schema_doc(kind: &str) -> Option<&'static JsonValue> {
    static MATTER: OnceLock<JsonValue> = OnceLock::new();
    static DECISION: OnceLock<JsonValue> = OnceLock::new();
    static VERIFY: OnceLock<JsonValue> = OnceLock::new();
    match kind {
        "matter" => Some(
            MATTER.get_or_init(|| organ_core::json::parse(MATTER_SCHEMA).expect("matter schema")),
        ),
        "decision" => Some(
            DECISION
                .get_or_init(|| organ_core::json::parse(DECISION_SCHEMA).expect("decision schema")),
        ),
        "decision-verify" => Some(
            VERIFY.get_or_init(|| organ_core::json::parse(VERIFY_SCHEMA).expect("verify schema")),
        ),
        _ => None,
    }
}

pub fn validate_document(kind: &str, obj: &JsonValue) -> Vec<String> {
    match schema_doc(kind) {
        None => Vec::new(),
        Some(schema) => validate(obj, schema, schema, "$"),
    }
}

fn resolve_ref<'a>(root: &'a JsonValue, reference: &str) -> Option<&'a JsonValue> {
    let rest = reference.strip_prefix("#/")?;
    let mut node = root;
    for part in rest.split('/') {
        let part = part.replace("~1", "/").replace("~0", "~");
        node = node.get(&part)?;
    }
    if node.as_object().is_some() {
        Some(node)
    } else {
        None
    }
}

fn is_number(v: &JsonValue) -> bool {
    matches!(
        v,
        JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Float(_)
    )
}

fn type_matches(obj: &JsonValue, expected: &JsonValue) -> bool {
    match expected {
        JsonValue::Array(items) => items.iter().any(|e| type_matches(obj, e)),
        JsonValue::Str(e) => match e.as_str() {
            "object" => obj.as_object().is_some(),
            "array" => obj.as_array().is_some(),
            "string" => matches!(obj, JsonValue::Str(_)),
            "integer" => matches!(obj, JsonValue::Int(_) | JsonValue::BigInt(_)),
            "number" => is_number(obj),
            "boolean" => matches!(obj, JsonValue::Bool(_)),
            "null" => matches!(obj, JsonValue::Null),
            _ => true,
        },
        _ => true,
    }
}

fn expected_type_text(v: &JsonValue) -> String {
    match v {
        JsonValue::Str(s) => s.clone(),
        other => dump_json(other),
    }
}

/// JSON-semantic equality: booleans and numbers never compare equal.
fn same_value(left: &JsonValue, right: &JsonValue) -> bool {
    match (left, right) {
        (JsonValue::Bool(a), JsonValue::Bool(b)) => a == b,
        (JsonValue::Null, JsonValue::Null) => true,
        (JsonValue::Str(a), JsonValue::Str(b)) => a == b,
        (JsonValue::Int(a), JsonValue::Int(b)) => a == b,
        (JsonValue::BigInt(a), JsonValue::BigInt(b)) => a == b,
        (JsonValue::Int(a), JsonValue::BigInt(b)) | (JsonValue::BigInt(b), JsonValue::Int(a)) => {
            a.to_string() == *b
        }
        (JsonValue::Float(a), JsonValue::Float(b)) => a == b,
        (JsonValue::Int(a), JsonValue::Float(b)) => (*a as f64) == *b,
        (JsonValue::Float(a), JsonValue::Int(b)) => *a == (*b as f64),
        (JsonValue::Array(a), JsonValue::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| same_value(x, y))
        }
        (JsonValue::Object(a), JsonValue::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, v)| {
                    b.iter()
                        .find(|(bk, _)| bk == k)
                        .is_some_and(|(_, bv)| same_value(v, bv))
                })
        }
        _ => false,
    }
}

fn num_of(v: &JsonValue) -> Option<clauseproof_core::pydec::PyDec> {
    match v {
        JsonValue::Int(i) => Some(clauseproof_core::pydec::PyDec::from_i64(*i)),
        JsonValue::BigInt(s) => clauseproof_core::pydec::PyDec::parse(s),
        JsonValue::Float(f) => {
            clauseproof_core::pydec::PyDec::parse(&organ_core::json::py_float_repr(*f))
        }
        _ => None,
    }
}

fn validate_inner(
    obj: &JsonValue,
    schema: &JsonValue,
    root: &JsonValue,
    path: &str,
) -> Vec<String> {
    if schema.as_object().is_none() {
        return Vec::new();
    }
    if let Some(reference) = schema.get("$ref").and_then(|v| v.as_str()) {
        return match resolve_ref(root, reference) {
            None => vec![format!("{}: 无法解析 $ref {}", path, reference)],
            Some(target) => validate_inner(obj, target, root, path),
        };
    }
    let mut errors: Vec<String> = Vec::new();
    if let Some(expected) = schema.get("type") {
        if !type_matches(obj, expected) {
            return vec![format!(
                "{}: 类型应为 {}，实为 {}",
                path,
                expected_type_text(expected),
                obj.type_name()
            )];
        }
    }
    if let Some(c) = schema.get("const") {
        if !same_value(obj, c) {
            errors.push(format!(
                "{}: 应为常量 {}，实为 {}",
                path,
                c.py_repr(),
                obj.py_repr()
            ));
        }
    }
    if let Some(JsonValue::Array(options)) = schema.get("enum") {
        if !options.iter().any(|item| same_value(obj, item)) {
            errors.push(format!(
                "{}: 不在枚举 {} 中（实为 {}）",
                path,
                schema.get("enum").unwrap().py_repr(),
                obj.py_repr()
            ));
        }
    }
    if let JsonValue::Str(s) = obj {
        if let Some(pattern) = schema.get("pattern").and_then(|v| v.as_str()) {
            let matched = Regex::new(pattern)
                .map(|re| re.is_match(s))
                .unwrap_or(false);
            if !matched {
                errors.push(format!(
                    "{}: 不匹配 pattern {}（实为 {}）",
                    path,
                    pattern,
                    obj.py_repr()
                ));
            }
        }
        if let Some(min_len) = schema.get("minLength").and_then(|v| v.as_i64()) {
            if (s.chars().count() as i64) < min_len {
                errors.push(format!("{}: 长度小于 {}", path, min_len));
            }
        }
        if let Some(max_len) = schema.get("maxLength").and_then(|v| v.as_i64()) {
            if (s.chars().count() as i64) > max_len {
                errors.push(format!("{}: 长度大于 {}", path, max_len));
            }
        }
        if schema.get("format").and_then(|v| v.as_str()) == Some("date")
            && !crate::canon::valid_iso_date(s)
        {
            errors.push(format!("{}: 不是合法日期 {}", path, obj.py_repr()));
        }
    }
    if is_number(obj) {
        if let (Some(num), Some(min)) = (num_of(obj), schema.get("minimum")) {
            if let Some(min_dec) = num_of(min) {
                if num.cmp_val(&min_dec) == std::cmp::Ordering::Less {
                    errors.push(format!("{}: 小于 minimum {}", path, min.py_repr()));
                }
            }
        }
        if let (Some(num), Some(max)) = (num_of(obj), schema.get("maximum")) {
            if let Some(max_dec) = num_of(max) {
                if num.cmp_val(&max_dec) == std::cmp::Ordering::Greater {
                    errors.push(format!("{}: 大于 maximum {}", path, max.py_repr()));
                }
            }
        }
    }
    if let JsonValue::Array(items) = obj {
        if let Some(min_items) = schema.get("minItems").and_then(|v| v.as_i64()) {
            if (items.len() as i64) < min_items {
                errors.push(format!("{}: 元素少于 {}", path, min_items));
            }
        }
        if let Some(max_items) = schema.get("maxItems").and_then(|v| v.as_i64()) {
            if (items.len() as i64) > max_items {
                errors.push(format!("{}: 元素多于 {}", path, max_items));
            }
        }
        if matches!(schema.get("uniqueItems"), Some(JsonValue::Bool(true))) {
            let mut seen: Vec<(String, usize)> = Vec::new();
            for (index, item) in items.iter().enumerate() {
                let key = crate::canon::canonical_string(item);
                if let Some((_, prev)) = seen.iter().find(|(k, _)| k == &key) {
                    errors.push(format!("{}: 第 {} 项与第 {} 项重复", path, index, prev));
                } else {
                    seen.push((key, index));
                }
            }
        }
        if let Some(item_schema) = schema.get("items") {
            if item_schema.as_object().is_some() {
                for (index, item) in items.iter().enumerate() {
                    errors.extend(validate_inner(
                        item,
                        item_schema,
                        root,
                        &format!("{}[{}]", path, index),
                    ));
                }
            }
        }
    }
    if obj.as_object().is_some() {
        let Some(pairs) = obj.as_object() else {
            return errors;
        };
        if let Some(JsonValue::Array(required)) = schema.get("required") {
            for name in required {
                if let Some(n) = name.as_str() {
                    if !pairs.iter().any(|(k, _)| k == n) {
                        errors.push(format!("{}: 缺少必填字段 {}", path, n));
                    }
                }
            }
        }
        let properties = schema.get("properties");
        if let Some(JsonValue::Object(props)) = properties {
            for (name, sub_schema) in props {
                if let Some(v) = obj.get(name) {
                    errors.extend(validate_inner(
                        v,
                        sub_schema,
                        root,
                        &format!("{}.{}", path, name),
                    ));
                }
            }
            if matches!(
                schema.get("additionalProperties"),
                Some(JsonValue::Bool(false))
            ) {
                let mut extras: Vec<String> = pairs
                    .iter()
                    .map(|(k, _)| k.clone())
                    .filter(|k| !props.iter().any(|(pk, _)| pk == k))
                    .collect();
                extras.sort();
                for name in extras {
                    errors.push(format!("{}: 不允许的字段 {}", path, name));
                }
            }
        }
    }
    if let Some(JsonValue::Array(all_of)) = schema.get("allOf") {
        for sub in all_of {
            errors.extend(validate_inner(obj, sub, root, path));
        }
    }
    if let Some(JsonValue::Array(one_of)) = schema.get("oneOf") {
        let mut matched = 0;
        for option in one_of {
            if validate_inner(obj, option, root, path).is_empty() {
                matched += 1;
            }
        }
        if matched != 1 {
            errors.push(format!(
                "{}: oneOf 命中 {} 项（应恰好 1 项）",
                path, matched
            ));
        }
    }
    if let Some(if_schema) = schema.get("if") {
        if if_schema.as_object().is_some() && validate_inner(obj, if_schema, root, path).is_empty()
        {
            if let Some(then_schema) = schema.get("then") {
                if then_schema.as_object().is_some() {
                    errors.extend(validate_inner(obj, then_schema, root, path));
                }
            }
        }
    }
    if let Some(not_schema) = schema.get("not") {
        if not_schema.as_object().is_some()
            && validate_inner(obj, not_schema, root, path).is_empty()
        {
            errors.push(format!("{}: 命中 not 排除条件", path));
        }
    }
    errors
}

pub fn validate(obj: &JsonValue, schema: &JsonValue, root: &JsonValue, path: &str) -> Vec<String> {
    validate_inner(obj, schema, root, path)
}

pub fn _unused_py_str(v: &JsonValue) -> String {
    py_str(v)
}
