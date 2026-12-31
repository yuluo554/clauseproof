//! `Finding` — the clauseproof ledger row before it becomes an organ-core
//! `Record`. Mirrors legacy `clauseproof.core.ledger.Finding` validation.

use crate::basis::Clause;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;

pub const PASS: &str = "pass";
pub const FAIL: &str = "fail";
pub const NOT_APPLICABLE: &str = "not_applicable";

#[derive(Debug, Clone)]
pub struct Finding {
    pub rule_id: String,
    pub verdict: String,
    pub message: String,
    pub anchor: Option<Clause>,
    pub evidence: Vec<(String, JsonValue)>,
}

impl Finding {
    pub fn new(
        rule_id: impl Into<String>,
        verdict: &str,
        message: impl Into<String>,
        anchor: Option<&Clause>,
    ) -> Finding {
        Finding {
            rule_id: rule_id.into(),
            verdict: verdict.to_string(),
            message: message.into(),
            anchor: anchor.cloned(),
            evidence: Vec::new(),
        }
    }

    pub fn pass(
        rule_id: impl Into<String>,
        message: impl Into<String>,
        anchor: &Clause,
    ) -> Finding {
        Finding::new(rule_id, PASS, message, Some(anchor))
    }

    pub fn fail(
        rule_id: impl Into<String>,
        message: impl Into<String>,
        anchor: &Clause,
    ) -> Finding {
        Finding::new(rule_id, FAIL, message, Some(anchor))
    }

    pub fn not_applicable(rule_id: impl Into<String>, message: impl Into<String>) -> Finding {
        Finding::new(rule_id, NOT_APPLICABLE, message, None)
    }

    pub fn with_anchor(mut self, anchor: &Clause) -> Finding {
        self.anchor = Some(anchor.clone());
        self
    }

    pub fn evidence(mut self, key: &str, value: impl Into<JsonValue>) -> Finding {
        self.evidence.push((key.to_string(), value.into()));
        self
    }

    pub fn evidence_entries(mut self, entries: Vec<(String, JsonValue)>) -> Finding {
        self.evidence.extend(entries);
        self
    }

    pub fn set_evidence(&mut self, key: &str, value: JsonValue) {
        if let Some(slot) = self.evidence.iter_mut().find(|(k, _)| k == key) {
            slot.1 = value;
        } else {
            self.evidence.push((key.to_string(), value));
        }
    }

    /// Validate the legacy invariants and convert to an organ-core `Record`.
    pub fn to_record(&self) -> Result<Record, OrganError> {
        if self.rule_id.trim().is_empty() {
            return Err(OrganError::contract_error("rule_id 为空"));
        }
        if self.verdict != PASS && self.verdict != FAIL && self.verdict != NOT_APPLICABLE {
            return Err(OrganError::contract_error(format!(
                "非法结论：{}（允许 ('pass', 'fail', 'not_applicable')）",
                self.verdict
            )));
        }
        if self.verdict != NOT_APPLICABLE && self.anchor.is_none() {
            return Err(OrganError::contract_error(format!(
                "无条款锚点不得下判定（rule={}, verdict={}）",
                self.rule_id, self.verdict
            )));
        }
        let mut rec = Record::new(
            "rule_id",
            self.rule_id.clone(),
            self.verdict.clone(),
            self.message.clone(),
        );
        match &self.anchor {
            Some(clause) => {
                rec = rec.with_id(format!("{}@{}", self.rule_id, clause.clause_id));
                rec = rec.basis_fields(clause.anchor_fields());
            }
            None => {
                rec = rec.with_id(format!("{}@na", self.rule_id));
            }
        }
        rec = rec.evidence_entries(self.evidence.clone());
        Ok(rec)
    }
}

/// Convert a finding list into records (validating each row).
pub fn to_records(findings: Vec<Finding>) -> Result<Vec<Record>, OrganError> {
    findings.iter().map(|f| f.to_record()).collect()
}
