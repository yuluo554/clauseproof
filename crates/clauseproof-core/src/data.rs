//! Compile-time embedded copy of the 147 frozen data JSON files under
//! `src/clauseproof/packs/<organ>/data/*.json` (3.30 MB, byte-frozen).
//!
//! `tools/check_data_sha256.py` compares the on-disk files against
//! `data/MANIFEST.sha256`; the build script embeds the very same files.

use organ_core::json::JsonValue;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

include!(concat!(env!("OUT_DIR"), "/data_index.rs"));

/// Raw text of one frozen pack file.
pub fn file(organ: &str, name: &str) -> Option<&'static str> {
    FILES
        .iter()
        .find(|(o, n, _)| *o == organ && *n == name)
        .map(|(_, _, s)| *s)
}

/// Parse one frozen pack file on every call (fresh `JsonValue`).
pub fn json(organ: &str, name: &str) -> JsonValue {
    let text = file(organ, name)
        .unwrap_or_else(|| panic!("missing embedded pack data {}/{}", organ, name));
    organ_core::json::parse(text)
        .unwrap_or_else(|e| panic!("invalid embedded json {}/{}: {}", organ, name, e))
}

/// Parse one frozen pack file once and return a process-wide shared reference.
pub fn json_static(organ: &str, name: &str) -> &'static JsonValue {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), &'static JsonValue>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap();
    let key = (organ.to_string(), name.to_string());
    if let Some(v) = guard.get(&key) {
        return v;
    }
    let parsed: &'static JsonValue = Box::leak(Box::new(json(organ, name)));
    guard.insert(key, parsed);
    parsed
}

/// List every embedded file as `(organ, name)` sorted.
pub fn listing() -> Vec<(&'static str, &'static str)> {
    FILES.iter().map(|(o, n, _)| (*o, *n)).collect()
}
