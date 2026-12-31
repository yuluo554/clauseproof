//! Organ `income-tax` — ported 1:1 from legacy `src/clauseproof/packs/income-tax/`.

use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;

pub fn evaluate(_subject: &JsonValue, _basis: &Basis) -> Result<Vec<Record>, OrganError> {
    Err(OrganError::input("Unimplemented", "income-tax not ported yet"))
}
