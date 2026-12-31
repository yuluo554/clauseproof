//! Small helpers replicating CPython behaviour that organs depend on.

use organ_core::json::{py_str, JsonValue};

/// CPython `str.strip()` on a str.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

fn is_py_space(c: char) -> bool {
    c.is_whitespace() || (c as u32) >= 0x1c && (c as u32) <= 0x1f
}

/// `value or default` for strings: returns default for None / "" / falsy.
pub fn or_str(value: Option<&JsonValue>, default: &str) -> String {
    match value {
        None => default.to_string(),
        Some(v) => {
            if v.truthy() {
                py_str(v)
            } else {
                default.to_string()
            }
        }
    }
}

/// `isinstance(value, (int, float))` in Python (bool is excluded!).
pub fn is_number(v: &JsonValue) -> bool {
    matches!(
        v,
        JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Float(_)
    )
}

/// `isinstance(value, int) and not isinstance(value, bool)` in Python.
pub fn is_int(v: &JsonValue) -> bool {
    matches!(v, JsonValue::Int(_) | JsonValue::BigInt(_))
}

/// `isinstance(value, (list, tuple))`.
pub fn is_list(v: &JsonValue) -> bool {
    matches!(v, JsonValue::Array(_))
}

/// `isinstance(value, dict)`.
pub fn is_dict(v: &JsonValue) -> bool {
    matches!(v, JsonValue::Object(_))
}

/// Python `round(x, ndigits)` for ndigits >= 0 (banker's rounding on the
/// decimal representation, as CPython does for floats).
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    organ_core::num::py_round(x, ndigits)
}

/// Python f-string of a float with fixed digits (`"%.4f" % x`).
pub fn py_format_fixed(x: f64, digits: usize) -> String {
    organ_core::num::py_format_fixed(x, digits)
}

/// Python `len()` of a string in code points.
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Python `str.splitlines()` (splits on \\n, \\r, \\r\\n, \\v, \\f, \x1c-\x1e, \\u2028, \u2029).
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let c = s[i..].chars().next().unwrap();
        let clen = c.len_utf8();
        let is_break = matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if is_break {
            out.push(&s[start..i]);
            if c == '\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += clen;
            }
            start = i;
        } else {
            i += clen;
        }
    }
    if start < bytes.len() {
        out.push(&s[start..]);
    }
    out
}

/// Python `str.title()`/casefold-free lowercase.
pub fn py_lower(s: &str) -> String {
    s.to_lowercase()
}

/// Normalise CRLF / CR to LF.
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}
