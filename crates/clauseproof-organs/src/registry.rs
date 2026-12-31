//! Explicit organ registry: the single place binding slugs to evaluate functions.

use clauseproof_core::packs::{EvaluateFn, Registry};

pub fn evaluate_for(slug: &str) -> Option<EvaluateFn> {
    Some(match slug {
        "bid-conformity" => crate::organs::bid_conformity::evaluate,
        "ebike-limits" => crate::organs::ebike_limits::evaluate,
        "extreme-terms" => crate::organs::extreme_terms::evaluate,
        "food-label" => crate::organs::food_label::evaluate,
        "ghg-ledger" => crate::organs::ghg_ledger::evaluate,
        "income-tax" => crate::organs::income_tax::evaluate,
        "labeling-claims" => crate::organs::labeling_claims::evaluate,
        "labor-entitlement" => crate::organs::labor_entitlement::evaluate,
        "lease-terms" => crate::organs::lease_terms::evaluate,
        "occupational-surveillance" => crate::organs::occupational_surveillance::evaluate,
        "patent-annuity" => crate::organs::patent_annuity::evaluate,
        "petfood-label" => crate::organs::petfood_label::evaluate,
        "pipl-audit" => crate::organs::pipl_audit::evaluate,
        "policy-review" => crate::organs::policy_review::evaluate,
        "safety-fee" => crate::organs::safety_fee::evaluate,
        "two-tickets" => crate::organs::two_tickets::evaluate,
        _ => return None,
    })
}

/// Registry with all 16 built-in organs.
pub fn load() -> Registry {
    Registry::new(evaluate_for)
}
