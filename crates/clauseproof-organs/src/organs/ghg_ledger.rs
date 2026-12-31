//! Organ `ghg-ledger` — ported 1:1 from legacy `src/clauseproof/packs/ghg-ledger/`.

use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;

pub fn evaluate(_subject: &JsonValue, _basis: &Basis) -> Result<Vec<Record>, OrganError> {
    Err(OrganError::input("Unimplemented", "ghg-ledger not ported yet"))
}
