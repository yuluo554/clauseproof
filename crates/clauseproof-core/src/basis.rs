//! Clause basis: the single source of clause anchors for organs.
//!
//! Mirrors legacy `clauseproof.core.basis` (`Clause` + `Basis`) with the same
//! field names, validation order and `ContractError` messages.

use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    pub clause_id: String,
    pub path: String,
    pub version: String,
    pub text: String,
    pub effective: Option<String>,
    pub expires: Option<String>,
}

fn opt_field(v: Option<&JsonValue>) -> Option<String> {
    match v {
        None | Some(JsonValue::Null) => None,
        Some(other) => Some(py_str(other)),
    }
}

impl Clause {
    pub fn as_dict(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("clause_id", JsonValue::str(self.clause_id.clone())),
            ("path", JsonValue::str(self.path.clone())),
            ("version", JsonValue::str(self.version.clone())),
            ("text", JsonValue::str(self.text.clone())),
            (
                "effective",
                match &self.effective {
                    None => JsonValue::Null,
                    Some(s) => JsonValue::str(s.clone()),
                },
            ),
            (
                "expires",
                match &self.expires {
                    None => JsonValue::Null,
                    Some(s) => JsonValue::str(s.clone()),
                },
            ),
        ])
    }

    /// Anchor fields used inside a record's `basis_ref`.
    pub fn anchor_fields(&self) -> Vec<(String, JsonValue)> {
        vec![
            (
                "clause_id".to_string(),
                JsonValue::str(self.clause_id.clone()),
            ),
            ("path".to_string(), JsonValue::str(self.path.clone())),
            ("version".to_string(), JsonValue::str(self.version.clone())),
            ("quote".to_string(), JsonValue::str(self.text.clone())),
        ]
    }

    fn validate(&self) -> Result<(), OrganError> {
        for (name, value) in [
            ("clause_id", &self.clause_id),
            ("path", &self.path),
            ("version", &self.version),
        ] {
            if value.trim().is_empty() {
                return Err(OrganError::contract_error(format!(
                    "条款字段为空：{}",
                    name
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Basis {
    version: String,
    clauses: BTreeMap<String, Clause>,
}

impl Basis {
    pub fn empty() -> Basis {
        Basis::with_version("0").expect("empty basis version")
    }

    pub fn with_version(version: &str) -> Result<Basis, OrganError> {
        if version.trim().is_empty() {
            return Err(OrganError::contract_error("条文库版本为空"));
        }
        Ok(Basis {
            version: version.to_string(),
            clauses: BTreeMap::new(),
        })
    }

    /// `Basis.from_dict` with the exact legacy validation messages.
    pub fn from_dict(data: &JsonValue) -> Result<Basis, OrganError> {
        let version_val = data.get("version");
        let raw = match data.get("clauses") {
            None => &JsonValue::Array(Vec::new()),
            Some(JsonValue::Array(items)) => {
                return Self::from_parts(version_val, items.as_slice());
            }
            Some(_) => return Err(OrganError::contract_error("clauses 必须是数组")),
        };
        let _ = raw;
        Self::from_parts(version_val, &[])
    }

    fn from_parts(version_val: Option<&JsonValue>, raw: &[JsonValue]) -> Result<Basis, OrganError> {
        let version_py = match version_val {
            None | Some(JsonValue::Null) => JsonValue::Null,
            Some(v) => v.clone(),
        };
        let version = match &version_py {
            JsonValue::Null => String::new(),
            other => {
                let s = py_str(other);
                if s.trim().is_empty() {
                    String::new()
                } else {
                    s
                }
            }
        };
        if version.is_empty() {
            return Err(OrganError::contract_error("条文库版本为空"));
        }
        let version_is_str = matches!(version_py, JsonValue::Str(_));
        let mut clauses = BTreeMap::new();
        for item in raw {
            // Python would raise AttributeError on non-dict items; treat as contract breach.
            if item.as_object().is_none() {
                return Err(OrganError::contract_error("clauses 必须是数组"));
            }
            let clause_id = field_str(item, "clause_id", "");
            let path = field_str(item, "path", "");
            let clause_version = match item.get("version") {
                Some(v) => py_str(v),
                None => {
                    if version_is_str {
                        version.clone()
                    } else {
                        String::new()
                    }
                }
            };
            let text = field_str(item, "text", "");
            let clause = Clause {
                clause_id,
                path,
                version: clause_version,
                text,
                effective: opt_field(item.get("effective")),
                expires: opt_field(item.get("expires")),
            };
            clause.validate()?;
            if clause.version != version {
                return Err(OrganError::contract_error(format!(
                    "条款版本与条文库版本不符：{}({}) != {}",
                    clause.clause_id, clause.version, version
                )));
            }
            if clauses.contains_key(&clause.clause_id) {
                return Err(OrganError::contract_error(format!(
                    "条款重复：{}",
                    clause.clause_id
                )));
            }
            clauses.insert(clause.clause_id.clone(), clause);
        }
        Ok(Basis { version, clauses })
    }

    pub fn from_json(path: &str) -> Result<Basis, OrganError> {
        let data = organ_core::io::read_json(path)?;
        Self::from_dict(&data)
    }

    pub fn from_json_text(text: &str) -> Result<Basis, OrganError> {
        let data = organ_core::json::parse(text).map_err(|e| OrganError::json_error(&e))?;
        Self::from_dict(&data)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn len(&self) -> usize {
        self.clauses.len()
    }

    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    pub fn clause_ids(&self) -> Vec<String> {
        self.clauses.keys().cloned().collect()
    }

    pub fn clause(&self, clause_id: &str) -> Option<&Clause> {
        self.clauses.get(clause_id)
    }

    /// `Basis.require`: missing clause is `BasisMissing` (exit code 2 in the CLI).
    pub fn require(&self, clause_id: &str) -> Result<&Clause, OrganError> {
        self.clause(clause_id).ok_or_else(|| {
            OrganError::input(
                "BasisMissing",
                format!("条文库 {} 无此条款：{}", self.version, clause_id),
            )
        })
    }

    /// `Basis.anchor(clause_id)` equivalent: returns the clause used as anchor.
    pub fn anchor(&self, clause_id: &str) -> Result<&Clause, OrganError> {
        self.require(clause_id)
    }

    pub fn has_anchor(&self, clause_id: &str) -> bool {
        self.clauses.contains_key(clause_id)
    }

    pub fn as_dict(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("version", JsonValue::str(self.version.clone())),
            (
                "clauses",
                JsonValue::Array(self.clauses.values().map(|c| c.as_dict()).collect()),
            ),
        ])
    }
}

fn field_str(item: &JsonValue, key: &str, default: &str) -> String {
    match item.get(key) {
        None => default.to_string(),
        Some(JsonValue::Null) => "None".to_string(),
        Some(v) => py_str(v),
    }
}
