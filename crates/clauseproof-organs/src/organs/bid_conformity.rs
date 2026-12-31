//! Organ `bid-conformity` — ported 1:1 from legacy `src/clauseproof/packs/bid-conformity/`.

use clauseproof_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;

pub fn evaluate(_subject: &JsonValue, _basis: &Basis) -> Result<Vec<Record>, OrganError> {
    Err(OrganError::input("Unimplemented", "bid-conformity not ported yet"))
}
