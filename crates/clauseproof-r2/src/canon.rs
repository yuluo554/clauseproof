//! R2 canonical JSON, hash chain, safeId and money helpers (port of r2/canon.py).

use clauseproof_core::pydec::PyDec;
use organ_core::json::{
    format_float_python, py_float_repr, py_repr_str, py_str, write_py_string, JsonValue,
};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

fn canonical_write(out: &mut String, v: &JsonValue) {
    match v {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Int(i) => out.push_str(&i.to_string()),
        JsonValue::BigInt(s) => out.push_str(s),
        JsonValue::Float(f) => out.push_str(&format_float_python(*f)),
        JsonValue::Str(s) => write_py_string(out, s),
        JsonValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_write(out, item);
            }
            out.push(']');
        }
        JsonValue::Object(pairs) => {
            let mut sorted: Vec<&(String, JsonValue)> = pairs.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, val)) in sorted.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_py_string(out, k);
                out.push(':');
                canonical_write(out, val);
            }
            out.push('}');
        }
    }
}

pub fn canonical_string(obj: &JsonValue) -> String {
    let mut out = String::new();
    canonical_write(&mut out, obj);
    out
}

pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let out = hasher.finalize();
    let mut s = String::with_capacity(64);
    for b in out.iter() {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn sha256_json(obj: &JsonValue) -> String {
    sha256_hex_bytes(canonical_string(obj).as_bytes())
}

pub fn content_sha256(obj: &JsonValue) -> String {
    let mut body = obj.clone();
    body.remove("content_sha256");
    sha256_json(&body)
}

pub fn artifact_sha256(obj: &JsonValue) -> String {
    let mut body = obj.clone();
    body.remove("content_sha256");
    if let JsonValue::Object(pairs) = &mut body {
        if let Some(slot) = pairs.iter_mut().find(|(k, _)| k == "integrity") {
            if let JsonValue::Object(inner) = &mut slot.1 {
                inner.retain(|(k, _)| k != "artifact_sha256");
            }
        }
    }
    sha256_json(&body)
}

pub fn facts_sha256(facts: &JsonValue) -> String {
    sha256_json(facts)
}

fn safe_id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,62}[A-Za-z0-9])?$").unwrap())
}

fn reserved_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"^([Cc][Oo][Nn]|[Pp][Rr][Nn]|[Aa][Uu][Xx]|[Nn][Uu][Ll]|[Cc][Oo][Mm][1-9]|[Ll][Pp][Tt][1-9])(\..*)?$").unwrap()
    })
}

fn amount_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^-?[0-9]+\.[0-9]{2}$").unwrap())
}

fn date_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$").unwrap())
}

pub fn is_safe_id(value: Option<&JsonValue>) -> bool {
    let Some(JsonValue::Str(s)) = value else {
        return false;
    };
    if !safe_id_re().is_match(s) {
        return false;
    }
    !reserved_re().is_match(s)
}

pub fn is_safe_id_str(s: &str) -> bool {
    if !safe_id_re().is_match(s) {
        return false;
    }
    !reserved_re().is_match(s)
}

pub fn valid_iso_date(s: &str) -> bool {
    if !date_re().is_match(s) {
        return false;
    }
    let y: i32 = s[..4].parse().unwrap_or(0);
    let m: u32 = s[5..7].parse().unwrap_or(0);
    let d: u32 = s[8..].parse().unwrap_or(0);
    if y < 1 || !(1..=12).contains(&m) || d < 1 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max_d = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if leap {
                29
            } else {
                28
            }
        }
    };
    d <= max_d
}

pub fn is_date_string(value: Option<&JsonValue>) -> bool {
    match value {
        Some(JsonValue::Str(s)) => valid_iso_date(s),
        _ => false,
    }
}

pub fn is_amount_string(value: Option<&JsonValue>) -> bool {
    match value {
        Some(JsonValue::Str(s)) => amount_re().is_match(s),
        _ => false,
    }
}

/// Python \`Decimal(str(value))\` of a JSON value, or None when not parseable.
fn dec_of_value(v: &JsonValue) -> Option<PyDec> {
    let text = match v {
        JsonValue::Null => return None,
        JsonValue::Str(s) => s.clone(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::BigInt(s) => s.clone(),
        JsonValue::Float(f) => py_float_repr(*f),
        JsonValue::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        other => py_str(other),
    };
    PyDec::parse(text.trim())
}

/// \`money(value)\`: normalise to 2 decimals; None when not parseable.
pub fn money(value: Option<&JsonValue>) -> Option<String> {
    let v = value?;
    if let JsonValue::Str(s) = v {
        if s.is_empty() {
            return None;
        }
    }
    let number = dec_of_value(v)?;
    let q = number.quantize_exp(-2, true)?;
    Some(q.to_py_str())
}

pub fn money_str(value: &str) -> Option<String> {
    let number = PyDec::parse(value.trim())?;
    let q = number.quantize_exp(-2, true)?;
    Some(q.to_py_str())
}

pub fn money_delta(primary: Option<&JsonValue>, contrast: Option<&JsonValue>) -> Option<String> {
    let left = money(primary)?;
    let right = money(contrast)?;
    let l = PyDec::parse(&left)?;
    let r = PyDec::parse(&right)?;
    let diff = r.sub(&l);
    Some(diff.quantize_exp(-2, true)?.to_py_str())
}

pub fn money_delta_str(left: Option<&str>, right: Option<&str>) -> Option<String> {
    let lj = left.map(|s| JsonValue::str(s.to_string()));
    let rj = right.map(|s| JsonValue::str(s.to_string()));
    money_delta(lj.as_ref(), rj.as_ref())
}

pub fn json_display(v: Option<&JsonValue>) -> String {
    match v {
        None => "(none)".to_string(),
        Some(JsonValue::Str(s)) => s.clone(),
        Some(other) => dump_json(other),
    }
}

/// Python \`json.dumps(value, ensure_ascii=False)\` (default separators).
pub fn dump_json(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(true) => "true".to_string(),
        JsonValue::Bool(false) => "false".to_string(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::BigInt(s) => s.clone(),
        JsonValue::Float(f) => format_float_python(*f),
        JsonValue::Str(s) => py_repr_json_str(s),
        JsonValue::Array(items) => {
            let parts: Vec<String> = items.iter().map(dump_json).collect();
            format!("[{}]", parts.join(", "))
        }
        JsonValue::Object(pairs) => {
            let parts: Vec<String> = pairs
                .iter()
                .map(|(k, val)| format!("{}: {}", py_repr_json_str(k), dump_json(val)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn py_repr_json_str(s: &str) -> String {
    let mut out = String::new();
    write_py_string(&mut out, s);
    out
}

pub fn py_repr_opt(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(x) => x.py_repr(),
    }
}

pub fn py_repr_quote(s: &str) -> String {
    py_repr_str(s)
}
