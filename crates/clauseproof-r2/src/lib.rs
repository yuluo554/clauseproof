#![allow(dead_code)]
//! R2 matter/decision chain (port of \`src/clauseproof/r2/\`).

pub mod canon;
pub mod decision;
pub mod domains;
pub mod matter;
pub mod schema;
pub mod verify;

use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;

pub fn r2_input(msg: impl Into<String>) -> OrganError {
    OrganError::input("R2InputError", msg)
}

pub fn r2_contract(msg: impl Into<String>) -> OrganError {
    OrganError::contract("R2ContractError", msg)
}

/// Result of \`decision verify\`: the verify document plus publish outcome.
#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    pub verify: JsonValue,
    pub published: bool,
    pub published_files: Vec<String>,
    pub message: String,
    pub exit_code: i32,
}

pub fn init_matter(request: &str, out: &str) -> Result<JsonValue, OrganError> {
    matter::init_matter(request, out)
}

pub fn load_matter(path: &str) -> Result<JsonValue, OrganError> {
    matter::load_matter(path)
}

pub fn pack_id_of(matter: &JsonValue) -> Result<String, OrganError> {
    matter::pack_id_of(matter)
}

pub fn load_basis(path: Option<&str>, pack_id: Option<&str>) -> Result<Basis, OrganError> {
    decision::load_basis(path, pack_id)
}

pub fn decide(matter: &JsonValue, basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    decision::decide(matter, basis)
}

pub fn assemble(matter: &JsonValue, basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    decision::assemble(matter, basis)
}

pub fn write_decision(decision: &JsonValue, out: &str) -> Result<(), OrganError> {
    decision::write_decision(decision, out).map(|_| ())
}

pub fn default_decision_path(out: &str, matter_id: &str) -> String {
    verify::default_decision_path(out, matter_id)
}

pub fn read_decision(path: &str) -> Result<(JsonValue, Vec<u8>), OrganError> {
    verify::read_decision(path)
}

pub fn verify_and_publish(
    matter: &JsonValue,
    basis: &Basis,
    decision: &JsonValue,
    decision_bytes: &[u8],
    out: &str,
) -> Result<VerifyOutcome, OrganError> {
    verify::verify_and_publish(matter, basis, decision, decision_bytes, out)
}
