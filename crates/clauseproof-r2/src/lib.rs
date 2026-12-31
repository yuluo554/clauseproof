//! R2 matter/decision chain (port of `src/clauseproof/r2/`).

use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;

fn not_impl() -> OrganError {
    OrganError::input("Unimplemented", "R2 not ported yet")
}

/// Result of `decision verify`: the verify document plus publish outcome.
#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    pub verify: JsonValue,
    pub published: bool,
    pub published_files: Vec<String>,
    pub message: String,
    pub exit_code: i32,
}

pub fn init_matter(_request: &str, _out: &str) -> Result<JsonValue, OrganError> {
    Err(not_impl())
}
pub fn load_matter(_path: &str) -> Result<JsonValue, OrganError> {
    Err(not_impl())
}
pub fn pack_id_of(_matter: &JsonValue) -> String {
    String::new()
}
pub fn load_basis(_path: Option<&str>, _pack_id: String) -> Result<Basis, OrganError> {
    Err(not_impl())
}
pub fn decide(_matter: &JsonValue, _basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    Err(not_impl())
}
pub fn assemble(_matter: &JsonValue, _basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    Err(not_impl())
}
pub fn write_decision(_decision: &JsonValue, _out: &str) -> Result<(), OrganError> {
    Err(not_impl())
}
pub fn default_decision_path(_out: &str, _matter_id: &str) -> String {
    String::new()
}
pub fn read_decision(_path: &str) -> Result<(JsonValue, Vec<u8>), OrganError> {
    Err(not_impl())
}
pub fn verify_and_publish(
    _matter: &JsonValue,
    _basis: &Basis,
    _decision: &JsonValue,
    _decision_bytes: &[u8],
    _out: &str,
) -> Result<VerifyOutcome, OrganError> {
    Err(not_impl())
}
