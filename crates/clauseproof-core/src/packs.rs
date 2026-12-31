//! Registry metadata frozen from legacy `list --json` (slug / version / summary /
//! input_fields). The actual evaluate functions live in `clauseproof-organs`.

use crate::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub type EvaluateFn = fn(&JsonValue, &Basis) -> Result<Vec<Record>, OrganError>;

#[derive(Debug, Clone)]
pub struct PackMeta {
    pub slug: String,
    pub version: String,
    pub summary: String,
    pub input_fields: Vec<String>,
}

impl PackMeta {
    pub fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("slug", JsonValue::str(self.slug.clone())),
            ("version", JsonValue::str(self.version.clone())),
            ("summary", JsonValue::str(self.summary.clone())),
            (
                "input_fields",
                JsonValue::Array(
                    self.input_fields
                        .iter()
                        .map(|f| JsonValue::str(f.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

const PACKS_JSON: &str = include_str!("../data/packs.json");

pub fn metadata() -> &'static Vec<PackMeta> {
    static META: OnceLock<Vec<PackMeta>> = OnceLock::new();
    META.get_or_init(|| {
        let parsed = organ_core::json::parse(PACKS_JSON).expect("embedded packs.json");
        parsed
            .as_array()
            .expect("packs.json array")
            .iter()
            .map(|item| PackMeta {
                slug: item
                    .get("slug")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                version: item
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                summary: item
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                input_fields: item
                    .get("input_fields")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect()
    })
}

pub struct Pack {
    pub slug: String,
    pub version: String,
    pub summary: String,
    pub input_fields: Vec<String>,
    pub evaluate: EvaluateFn,
}

pub struct Registry {
    packs: BTreeMap<String, Pack>,
}

impl Registry {
    pub fn new(resolver: fn(&str) -> Option<EvaluateFn>) -> Registry {
        let mut packs = BTreeMap::new();
        for meta in metadata() {
            let Some(evaluate) = resolver(&meta.slug) else {
                continue;
            };
            packs.insert(
                meta.slug.clone(),
                Pack {
                    slug: meta.slug.clone(),
                    version: meta.version.clone(),
                    summary: meta.summary.clone(),
                    input_fields: meta.input_fields.clone(),
                    evaluate,
                },
            );
        }
        Registry { packs }
    }

    pub fn get(&self, slug: &str) -> Result<&Pack, OrganError> {
        self.packs
            .get(slug)
            .ok_or_else(|| OrganError::pack_missing(format!("未注册的器官：{}", slug)))
    }

    pub fn all(&self) -> Vec<&Pack> {
        self.packs.values().collect()
    }

    pub fn slugs(&self) -> Vec<&str> {
        self.packs.keys().map(|s| s.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.packs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    pub fn list_json(&self) -> JsonValue {
        JsonValue::Array(
            self.all()
                .iter()
                .map(|p| {
                    JsonValue::obj(vec![
                        ("slug", JsonValue::str(p.slug.clone())),
                        ("version", JsonValue::str(p.version.clone())),
                        ("summary", JsonValue::str(p.summary.clone())),
                        (
                            "input_fields",
                            JsonValue::Array(
                                p.input_fields
                                    .iter()
                                    .map(|f| JsonValue::str(f.clone()))
                                    .collect(),
                            ),
                        ),
                    ])
                })
                .collect(),
        )
    }

    pub fn list_lines(&self) -> Vec<String> {
        if self.packs.is_empty() {
            return vec!["（未注册任何器官）".to_string()];
        }
        self.all()
            .iter()
            .map(|p| format!("{:<28} {:<10} {}", p.slug, p.version, p.summary))
            .collect()
    }
}
