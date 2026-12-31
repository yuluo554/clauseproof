//! Organ \`safety-fee\` — 1:1 port of legacy \`src/clauseproof/packs/safety-fee/\`
//! (manifest + units + gate + tiered + accrual + spending + diff + pipeline + __init__).

use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pydec::PyDec;
use clauseproof_core::pyutil::py_strip;
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::BTreeMap;

const VERSION: &str = "2026-10-14";
const SLUG: &str = "safety-fee";
const CLAUSE_VERSION: &str = "contract.version";
const CLAUSE_RULES: &str = "contract.rules";
const CLAUSE_GATE: &str = "contract.gate";
const CLAUSE_BASIS: &str = "contract.basis";
const CLAUSE_SPENDING: &str = "contract.spending";
const CLAUSE_PROGRESS: &str = "contract.progress";
const CLAUSE_DIFF: &str = "contract.diff";
const CLAUSE_SUMMARY: &str = "contract.summary";
const _: &str = CLAUSE_VERSION;

const RULE_RULES: &str = "fee.rules";
const RULE_GATE: &str = "fee.gate";
const RULE_BASIS: &str = "fee.basis";
const RULE_ACCRUAL: &str = "fee.accrual";
const RULE_SPENDING: &str = "fee.spending";
const RULE_PROGRESS: &str = "fee.progress";
const RULE_DIFF: &str = "fee.diff";
const RULE_SUMMARY: &str = "fee.summary";

const ALLOWED_KEYS: [&str; 6] = [
    "case_id", "profile", "ledger", "progress", "compare", "note",
];
const PROFILE_KEYS: [&str; 15] = [
    "enterprise_id",
    "enterprise_name",
    "industry_id",
    "year",
    "basis_kind",
    "basis_value",
    "basis_unit",
    "variant_id",
    "mine_type",
    "hazards",
    "businesses",
    "revenue",
    "purchased_cost",
    "is_contractor",
    "note",
];
const MECHANISMS: [&str; 4] = [
    "by_output",
    "by_revenue_tiered",
    "by_revenue_rate",
    "by_project_cost",
];
const IN_SCOPE_INDUSTRIES: [&str; 12] = [
    "coal",
    "noncoal_mine",
    "oil_gas",
    "construction",
    "hazardous_chemicals",
    "transport",
    "metallurgy",
    "machinery",
    "fireworks",
    "civil_explosives",
    "weapons",
    "power",
];
const STATE_COMPLIANT: &str = "符合";
const STATE_NONCOMPLIANT: &str = "不符合";
const STATE_NOT_ASSESSED: &str = "未评估";

// ------------------------------------------------------------------ helpers

fn verr(msg: impl Into<String>) -> OrganError {
    OrganError::value_error(msg)
}

fn pairs_of(v: &JsonValue) -> Vec<(String, JsonValue)> {
    match v {
        JsonValue::Object(p) => p.clone(),
        _ => Vec::new(),
    }
}

fn get_str_default(v: &JsonValue, key: &str, default: &str) -> String {
    match v.get(key) {
        None => default.to_string(),
        Some(x) => py_str(x),
    }
}

fn truthy_opt(v: Option<&JsonValue>) -> bool {
    v.is_some_and(|x| x.truthy())
}

fn or_default_truthy(v: Option<&JsonValue>, default: &str) -> String {
    match v {
        Some(x) if x.truthy() => py_str(x),
        _ => default.to_string(),
    }
}

fn quote(s: &str) -> String {
    py_repr_str(s)
}

fn dec_str(s: &str) -> Result<PyDec, String> {
    PyDec::parse(py_strip(s)).ok_or_else(|| "[<class 'decimal.ConversionSyntax'>]".to_string())
}

fn dec_of(v: &JsonValue) -> Result<PyDec, String> {
    dec_str(&py_str(v))
}

fn quantize_money(value: &PyDec) -> Result<PyDec, String> {
    value
        .quantize_exp(-2, true)
        .ok_or_else(|| "quantize".to_string())
}

fn py_int_opt(v: Option<&JsonValue>) -> Option<i64> {
    match v {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Bool(b)) => Some(if *b { 1 } else { 0 }),
        Some(JsonValue::Int(i)) => Some(*i),
        Some(JsonValue::BigInt(s)) => s.trim().parse::<i64>().ok(),
        Some(JsonValue::Float(f)) => {
            if f.is_finite() {
                Some(f.trunc() as i64)
            } else {
                None
            }
        }
        Some(JsonValue::Str(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn sorted_keys(v: &JsonValue) -> Vec<String> {
    let mut keys: Vec<String> = v
        .as_object()
        .map(|p| p.iter().map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

// ------------------------------------------------------------------ dates

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    y: i32,
    m: u32,
    d: u32,
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            if leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl Date {
    fn new(y: i32, m: u32, d: u32) -> Result<Date, String> {
        if !(1..=9999).contains(&y) {
            return Err(format!("year {} is out of range", y));
        }
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return Err("day is out of range for month".to_string());
        }
        Ok(Date { y, m, d })
    }
    fn parse(value: Option<&JsonValue>) -> Result<Date, String> {
        let Some(v) = value else {
            return Err("日期字段应为 ISO 字符串：None".to_string());
        };
        let Some(s) = v.as_str() else {
            return Err(format!("日期字段应为 ISO 字符串：{}", v.py_repr()));
        };
        let bytes = s.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes[..4].iter().all(|b| b.is_ascii_digit())
            || !bytes[5..7].iter().all(|b| b.is_ascii_digit())
            || !bytes[8..].iter().all(|b| b.is_ascii_digit())
        {
            return Err(format!("日期字段不是 ISO 格式（YYYY-MM-DD）：{}", quote(s)));
        }
        let y: i32 = s[..4].parse().unwrap();
        let m: u32 = s[5..7].parse().unwrap();
        let d: u32 = s[8..].parse().unwrap();
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return Err(format!("日期字段不是 ISO 格式（YYYY-MM-DD）：{}", quote(s)));
        }
        Ok(Date { y, m, d })
    }
    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
}

// ------------------------------------------------------------------ manifest

struct RRef {
    ruleset_id: String,
    version: String,
    directory: String,
    doc_no: String,
    doc_title: String,
    effective_from: Date,
    effective_to: Option<Date>,
    status: String,
    files: Vec<(String, String)>,
}

impl RRef {
    fn covers(&self, day: Date) -> bool {
        if day < self.effective_from {
            return false;
        }
        match self.effective_to {
            None => true,
            Some(to) => day <= to,
        }
    }
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("ruleset_id", JsonValue::str(self.ruleset_id.clone())),
            ("version", JsonValue::str(self.version.clone())),
            ("doc_no", JsonValue::str(self.doc_no.clone())),
            ("doc_title", JsonValue::str(self.doc_title.clone())),
            ("effective_from", JsonValue::str(self.effective_from.iso())),
            (
                "effective_to",
                match &self.effective_to {
                    Some(d) => JsonValue::str(d.iso()),
                    None => JsonValue::Null,
                },
            ),
            ("status", JsonValue::str(self.status.clone())),
        ])
    }
}

struct Manifest {
    refs: Vec<RRef>,
    next_review: String,
    review_interval: String,
}

fn version_of(ruleset_id: &str) -> Result<String, String> {
    let parts: Vec<&str> = ruleset_id.split('-').collect();
    if parts.len() < 2 || parts[1].is_empty() || !parts[1].bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "无法从 ruleset_id 推导版本年度：{}",
            quote(ruleset_id)
        ));
    }
    Ok(parts[1].to_string())
}

fn flat_name(kind: &str, version: &str) -> String {
    format!("{}-{}.json", kind, version)
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let out = hasher.finalize();
    let mut s = String::with_capacity(64);
    for b in out.iter() {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn build_manifest() -> Result<Manifest, String> {
    let raw = data::json_static(SLUG, "rules-manifest.json");
    let schema = raw.get("schema_version");
    let schema_ok = matches!(schema, Some(JsonValue::Int(1)));
    if !schema_ok {
        return Err(format!(
            "rules-manifest schema_version 非法：{}",
            match schema {
                None => "None".to_string(),
                Some(v) => v.py_repr(),
            }
        ));
    }
    let mut refs: Vec<RRef> = Vec::new();
    if let Some(items) = raw.get("rulesets").and_then(|v| v.as_array()) {
        for item in items {
            let ruleset_id = match item.get("ruleset_id") {
                Some(JsonValue::Str(s)) => s.clone(),
                _ => return Err("rules-manifest rulesets 条目缺字段：'ruleset_id'".to_string()),
            };
            let directory = match item.get("dir") {
                Some(JsonValue::Str(s)) => s.clone(),
                _ => return Err("rules-manifest rulesets 条目缺字段：'dir'".to_string()),
            };
            let doc_no = match item.get("doc_no") {
                Some(JsonValue::Str(s)) => s.clone(),
                _ => return Err("rules-manifest rulesets 条目缺字段：'doc_no'".to_string()),
            };
            let effective_from = Date::parse(item.get("effective_from"))?;
            let effective_to = if truthy_opt(item.get("effective_to")) {
                Some(Date::parse(item.get("effective_to"))?)
            } else {
                None
            };
            let version = version_of(&ruleset_id)?;
            let doc_title = get_str_default(item, "doc_title", "");
            let status = get_str_default(item, "status", "pending");
            let mut files: Vec<(String, String)> = Vec::new();
            if let Some(f) = item.get("files").filter(|v| v.truthy()) {
                if let Some(pairs) = f.as_object() {
                    for (k, v) in pairs {
                        files.push((k.clone(), py_str(v)));
                    }
                }
            }
            refs.push(RRef {
                ruleset_id: ruleset_id.clone(),
                version,
                directory,
                doc_no,
                doc_title,
                effective_from,
                effective_to,
                status,
                files,
            });
        }
    }
    Ok(Manifest {
        refs,
        next_review: get_str_default(raw, "next_review", ""),
        review_interval: get_str_default(raw, "review_interval", ""),
    })
}

impl Manifest {
    fn resolve(&self, day: Date) -> Result<&RRef, String> {
        let matched: Vec<&RRef> = self.refs.iter().filter(|r| r.covers(day)).collect();
        if matched.is_empty() {
            return Err(format!("年度 {} 没有适用的规则集版本", day.iso()));
        }
        if matched.len() > 1 {
            let ids: Vec<String> = matched.iter().map(|r| r.ruleset_id.clone()).collect();
            return Err(format!(
                "时点 {} 匹配到多个规则集：{}",
                day.iso(),
                ids.join(", ")
            ));
        }
        Ok(matched[0])
    }
    fn resolve_year(&self, year: i64) -> Result<&RRef, String> {
        let day = Date::new(year as i32, 1, 1)?;
        self.resolve(day)
    }
}

fn verify_integrity(manifest: &Manifest) -> Result<(), String> {
    for r in &manifest.refs {
        for (rel, expected) in &r.files {
            let kind = rel.split('.').next().unwrap_or("");
            let name = flat_name(kind, &r.version);
            let Some(text) = data::file(SLUG, &name) else {
                return Err(format!("rules-manifest 登记的规则文件缺失：{}", name));
            };
            let actual = sha256_hex(text);
            if &actual != expected {
                return Err(format!(
                    "规则文件指纹不符（规则包被手改？）：{} 期望 {} 实际 {}",
                    name, expected, actual
                ));
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ units

struct UnitConverter {
    factors: BTreeMap<String, PyDec>,
}

impl UnitConverter {
    fn build(raw: &JsonValue) -> Result<UnitConverter, String> {
        let factors_v = raw.get("factors");
        let Some(factors) = factors_v.filter(|v| v.as_object().is_some()) else {
            return Err("units.json 结构错误：缺少 factors 对象".to_string());
        };
        let mut factors_map = BTreeMap::new();
        for (k, v) in factors.as_object().unwrap() {
            factors_map.insert(k.clone(), dec_str(&py_str(v))?);
        }
        for req in ["CNY", "CNY10k", "CNY100m", "ton"] {
            if !factors_map.contains_key(req) {
                let missing: Vec<&str> = ["CNY", "CNY10k", "CNY100m", "ton"]
                    .iter()
                    .filter(|k| !factors_map.contains_key(**k))
                    .cloned()
                    .collect();
                return Err(format!("units.json 缺少必需单位：{}", missing.join(", ")));
            }
        }
        Ok(UnitConverter {
            factors: factors_map,
        })
    }

    fn factor(&self, unit: &str) -> Result<&PyDec, String> {
        self.factors
            .get(unit)
            .ok_or_else(|| format!("未知单位：{}（units.json 未登记）", quote(unit)))
    }

    fn to_base(&self, value: &PyDec, unit: &str) -> Result<(PyDec, Option<String>), String> {
        let factor = self.factor(unit)?;
        if factor == &PyDec::from_i64(1) {
            return Ok((value.clone(), None));
        }
        let converted = value.mul(factor);
        Ok((
            converted,
            Some(format!(
                "输入单位 {} 与规则包期望单位不一致，已按定义性换算（×{}）",
                unit,
                factor.to_py_str()
            )),
        ))
    }
}

// ------------------------------------------------------------------ gate

#[derive(Clone)]
struct GateBlocker {
    path: String,
    clause: String,
    status: String,
    reason: String,
}

#[derive(Clone)]
struct GateResult {
    scope: String,
    ok: bool,
    blockers: Vec<GateBlocker>,
}

impl GateResult {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("scope", JsonValue::str(self.scope.clone())),
            ("ok", JsonValue::Bool(self.ok)),
            (
                "blockers",
                JsonValue::Array(
                    self.blockers
                        .iter()
                        .map(|b| {
                            JsonValue::obj(vec![
                                ("path", JsonValue::str(b.path.clone())),
                                ("clause", JsonValue::str(b.clause.clone())),
                                ("status", JsonValue::str(b.status.clone())),
                                ("reason", JsonValue::str(b.reason.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

fn iter_statused(node: &JsonValue, path: &str, out: &mut Vec<(String, String, String, String)>) {
    if node.as_object().is_some() {
        if node.get("status").is_some() {
            out.push((
                path.to_string(),
                get_str_default(node, "clause", ""),
                py_str(node.get("status").unwrap()),
                get_str_default(node, "reason", "未挂原文核对"),
            ));
            return;
        }
        for (key, value) in node.as_object().unwrap() {
            iter_statused(value, &format!("{}.{}", path, key), out);
        }
    } else if let Some(items) = node.as_array() {
        for (index, value) in items.iter().enumerate() {
            iter_statused(value, &format!("{}[{}]", path, index), out);
        }
    }
}

fn collect_blockers(payload: &JsonValue, root: &str) -> Vec<GateBlocker> {
    let mut entries = Vec::new();
    iter_statused(payload, root, &mut entries);
    entries
        .into_iter()
        .filter(|(_, _, status, _)| status != "verified" && status != "input_required")
        .map(|(path, clause, status, reason)| GateBlocker {
            path,
            clause,
            status,
            reason,
        })
        .collect()
}

fn calc_blockers(ruleset: &JsonValue, industry_id: Option<&str>) -> Vec<GateBlocker> {
    let mut blockers = Vec::new();
    if let Some(m) = ruleset.get("mechanisms") {
        blockers.extend(collect_blockers(m, "mechanisms"));
    }
    if let Some(items) = ruleset.get("industries").and_then(|v| v.as_array()) {
        for (index, industry) in items.iter().enumerate() {
            if industry.get("implementation").and_then(|v| v.as_str()) == Some("deferred") {
                continue;
            }
            if let Some(iid) = industry_id {
                if industry.get("industry_id").and_then(|v| v.as_str()) != Some(iid) {
                    continue;
                }
            }
            blockers.extend(collect_blockers(
                industry,
                &format!("industries[{}]", index),
            ));
        }
    }
    blockers
}

fn check_scope(
    ruleset: &JsonValue,
    scope: &str,
    spending: Option<&JsonValue>,
    progress: Option<&JsonValue>,
    industry_id: Option<&str>,
) -> Result<GateResult, String> {
    if !["calc", "check", "progress"].contains(&scope) {
        return Err(format!(
            "未知门控作用域：{}（支持 {}）",
            quote(scope),
            ["calc", "check", "progress"].join(", ")
        ));
    }
    let blockers = match scope {
        "calc" => calc_blockers(ruleset, industry_id),
        "check" => {
            let Some(sp) = spending else {
                return Err("作用域 check 需提供 spending 规则".to_string());
            };
            let entries = sp
                .get("entries")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![]));
            collect_blockers(&entries, "entries")
        }
        _ => {
            let Some(pr) = progress else {
                return Err("作用域 progress 需提供 progress 规则".to_string());
            };
            let th = pr
                .get("thresholds")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![]));
            collect_blockers(&th, "thresholds")
        }
    };
    Ok(GateResult {
        scope: scope.to_string(),
        ok: blockers.is_empty(),
        blockers,
    })
}

// ------------------------------------------------------------------ tiered

#[derive(Clone)]
struct TierSpec {
    lower: PyDec,
    upper: Option<PyDec>,
    rate: Option<PyDec>,
    clause: String,
}

#[derive(Clone)]
struct TierLine {
    index: usize,
    lower: PyDec,
    upper: Option<PyDec>,
    base_in_tier: PyDec,
    rate: Option<PyDec>,
    amount: PyDec,
    clause: String,
}

impl TierLine {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("index", JsonValue::Int(self.index as i64)),
            ("lower", JsonValue::str(self.lower.to_py_str())),
            (
                "upper",
                match &self.upper {
                    Some(u) => JsonValue::str(u.to_py_str()),
                    None => JsonValue::Null,
                },
            ),
            (
                "base_in_tier",
                JsonValue::str(self.base_in_tier.to_py_str()),
            ),
            (
                "rate",
                match &self.rate {
                    Some(r) => JsonValue::str(r.to_py_str()),
                    None => JsonValue::Null,
                },
            ),
            ("amount", JsonValue::str(self.amount.to_py_str())),
            ("clause", JsonValue::str(self.clause.clone())),
        ])
    }
}

fn tier_base(value: &PyDec, spec: &TierSpec) -> PyDec {
    let remaining = value.sub(&spec.lower);
    if remaining.cmp_val(&PyDec::zero()) != Ordering::Greater {
        return PyDec::zero();
    }
    match &spec.upper {
        None => remaining,
        Some(u) => {
            let width = u.sub(&spec.lower);
            if remaining.cmp_val(&width) == Ordering::Greater {
                width
            } else {
                remaining
            }
        }
    }
}

fn compute_tiered(value: &PyDec, tiers: &[TierSpec]) -> Result<Vec<TierLine>, String> {
    if value.cmp_val(&PyDec::zero()) != Ordering::Greater {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    for (idx, spec) in tiers.iter().enumerate() {
        let base = tier_base(value, spec);
        let rate = spec.rate.clone().unwrap_or_else(PyDec::zero);
        let amount = quantize_money(&base.mul(&rate))?;
        lines.push(TierLine {
            index: idx + 1,
            lower: spec.lower.clone(),
            upper: spec.upper.clone(),
            base_in_tier: base,
            rate: spec.rate.clone(),
            amount,
            clause: spec.clause.clone(),
        });
    }
    Ok(lines)
}

fn tiered_total(lines: &[TierLine]) -> PyDec {
    let mut total = PyDec::zero();
    for line in lines {
        total = total.add(&line.amount);
    }
    total
}

fn tiers_from_rules(segments: &[JsonValue]) -> Result<Vec<TierSpec>, String> {
    let dec_opt = |raw: Option<&JsonValue>| -> Result<Option<PyDec>, String> {
        match raw {
            None | Some(JsonValue::Null) => Ok(None),
            Some(v) => Ok(Some(dec_str(&py_str(v))?)),
        }
    };
    let mut specs = Vec::new();
    for segment in segments {
        let lower = dec_opt(segment.get("lower"))?.unwrap_or_else(PyDec::zero);
        let upper = dec_opt(segment.get("upper"))?;
        let rate = dec_opt(segment.get("rate"))?;
        specs.push(TierSpec {
            lower,
            upper,
            rate,
            clause: get_str_default(segment, "clause", ""),
        });
    }
    specs.sort_by(|a, b| a.lower.cmp_val(&b.lower));
    Ok(specs)
}

// ------------------------------------------------------------------ accrual

struct AccrualRequest {
    industry_id: String,
    basis_kind: String,
    basis_value: PyDec,
    basis_unit: String,
    variant_id: Option<String>,
    warnings: Vec<String>,
}

struct AccrualResult {
    amount: PyDec,
    mechanism: String,
    formula: String,
    clause: String,
    industry_name: String,
    variant_name: Option<String>,
    tiers: Vec<TierLine>,
    warnings: Vec<String>,
    provenance: Vec<JsonValue>,
    basis: Option<JsonValue>,
}

impl AccrualResult {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("amount", JsonValue::str(self.amount.to_py_str())),
            ("mechanism", JsonValue::str(self.mechanism.clone())),
            ("formula", JsonValue::str(self.formula.clone())),
            ("clause", JsonValue::str(self.clause.clone())),
            ("industry_name", JsonValue::str(self.industry_name.clone())),
            (
                "variant_name",
                match &self.variant_name {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            (
                "tiers",
                JsonValue::Array(self.tiers.iter().map(|l| l.as_json()).collect()),
            ),
            (
                "warnings",
                JsonValue::Array(
                    self.warnings
                        .iter()
                        .map(|w| JsonValue::str(w.clone()))
                        .collect(),
                ),
            ),
            ("provenance", JsonValue::Array(self.provenance.clone())),
            ("basis", self.basis.clone().unwrap_or(JsonValue::Null)),
        ])
    }
}

fn find_industry<'a>(ruleset: &'a JsonValue, industry_id: &str) -> Result<&'a JsonValue, String> {
    if let Some(items) = ruleset.get("industries").and_then(|v| v.as_array()) {
        for item in items {
            if item.get("industry_id").and_then(|v| v.as_str()) == Some(industry_id) {
                return Ok(item);
            }
        }
    }
    Err(format!("规则包未登记行业：{}", quote(industry_id)))
}

fn find_variant<'a>(
    industry: &'a JsonValue,
    variant_id: Option<&str>,
) -> Result<Option<&'a JsonValue>, String> {
    let variants: &[JsonValue] = industry
        .get("variants")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    if variants.is_empty() {
        return Ok(None);
    }
    match variant_id {
        None => {
            if variants.len() == 1 {
                return Ok(Some(&variants[0]));
            }
            let opts: Vec<String> = variants
                .iter()
                .map(|v| py_str(v.get("variant_id").unwrap_or(&JsonValue::Null)))
                .collect();
            Err(format!(
                "行业 {} 有多个变体，须显式指定 variant_id（可选：{}）",
                py_str(industry.get("industry_id").unwrap_or(&JsonValue::Null)),
                opts.join(", ")
            ))
        }
        Some(vid) => {
            for variant in variants {
                if variant.get("variant_id").and_then(|v| v.as_str()) == Some(vid) {
                    return Ok(Some(variant));
                }
            }
            Err(format!(
                "行业 {} 无此变体：{}",
                py_str(industry.get("industry_id").unwrap_or(&JsonValue::Null)),
                quote(vid)
            ))
        }
    }
}

fn require_value<'a>(
    node: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, String> {
    match node.get(key) {
        None | Some(JsonValue::Null) => Err(format!(
            "{} 的 {} 未落值（status={}）——门控应已拦截；未核对的值绝不参与计算",
            where_,
            py_repr_str(key),
            get_str_default(node, "status", "pending")
        )),
        Some(v) => Ok(v),
    }
}

fn prov_of(node: &JsonValue, industry: &JsonValue) -> Vec<JsonValue> {
    let prov = node
        .get("provenance")
        .filter(|v| v.truthy())
        .or_else(|| industry.get("provenance").filter(|v| v.truthy()));
    match prov {
        None => vec![],
        Some(JsonValue::Object(_)) => vec![prov.unwrap().clone()],
        Some(JsonValue::Array(items)) => items.clone(),
        Some(other) => other.as_array().map(|a| a.to_vec()).unwrap_or_default(),
    }
}

fn variant_name_of(variant: Option<&JsonValue>, node: &JsonValue) -> Option<String> {
    match variant {
        None => None,
        Some(_) => {
            node.get("variant_name")
                .and_then(|v| if v.is_null() { None } else { Some(py_str(v)) })
        }
    }
}

fn accrual_compute(ruleset: &JsonValue, request: &AccrualRequest) -> Result<AccrualResult, String> {
    let industry = find_industry(ruleset, &request.industry_id)?;
    if industry.get("implementation").and_then(|v| v.as_str()) == Some("deferred") {
        return Err(format!(
            "行业 {}（{}）属首期未覆盖范围，暂不输出结论",
            py_str(industry.get("industry_id").unwrap_or(&JsonValue::Null)),
            get_str_default(industry, "industry_name", "")
        ));
    }
    let variant = find_variant(industry, request.variant_id.as_deref())?;
    let node = variant.unwrap_or(industry);
    let mechanism_val = match node.get("mechanism").filter(|v| v.truthy()) {
        Some(v) => Some(v),
        None => industry.get("mechanism").filter(|v| v.truthy()),
    };
    let mechanism = mechanism_val.and_then(|v| v.as_str()).unwrap_or("");
    let mech_repr = match mechanism_val {
        Some(v) => v.py_repr(),
        None => "None".to_string(),
    };
    if !MECHANISMS.contains(&mechanism) {
        return Err(format!(
            "未知计提机制：{}（支持 {}）",
            mech_repr,
            MECHANISMS.join(", ")
        ));
    }
    let expected_kind = match mechanism {
        "by_output" => "output",
        "by_revenue_tiered" | "by_revenue_rate" => "revenue",
        _ => "project_cost",
    };
    if request.basis_kind != expected_kind {
        return Err(format!(
            "行业 {} 的计提机制为 {}，依据类型应为 {}，收到 {}",
            request.industry_id,
            mechanism,
            quote(expected_kind),
            quote(&request.basis_kind)
        ));
    }
    let warnings = request.warnings.clone();
    let clause = match node.get("clause").filter(|v| v.truthy()) {
        Some(v) => py_str(v),
        None => get_str_default(industry, "clause", ""),
    };
    let industry_name = get_str_default(industry, "industry_name", "");
    let variant_name = variant_name_of(variant, node);
    let provenance = prov_of(node, industry);

    if mechanism == "by_output" {
        let value_v = require_value(node, "value", "industry/variant")?;
        let unit_value = dec_str(&py_str(value_v))?;
        let amount = quantize_money(&unit_value.mul(&request.basis_value))?;
        let formula = format!(
            "{}（{}） × {} = {} 元",
            get_str_default(node, "unit", ""),
            unit_value.to_py_str(),
            request.basis_value.to_py_str(),
            amount.to_py_str()
        );
        return Ok(AccrualResult {
            amount,
            mechanism: mechanism.to_string(),
            formula,
            clause,
            industry_name,
            variant_name,
            tiers: vec![],
            warnings,
            provenance,
            basis: None,
        });
    }
    if mechanism == "by_revenue_tiered" {
        let segments = node
            .get("segments")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        if segments.is_empty() {
            return Err(format!(
                "超额累退行业 {} 缺少 segments",
                request.industry_id
            ));
        }
        let specs = tiers_from_rules(segments)?;
        let lines = compute_tiered(&request.basis_value, &specs)?;
        let amount = tiered_total(&lines);
        let parts: Vec<String> = lines
            .iter()
            .filter(|l| l.base_in_tier.cmp_val(&PyDec::zero()) == Ordering::Greater)
            .map(|l| {
                format!(
                    "{}×{}",
                    l.base_in_tier.to_py_str(),
                    match &l.rate {
                        Some(r) => r.to_py_str(),
                        None => "None".to_string(),
                    }
                )
            })
            .collect();
        let formula = format!(
            "超额累退逐段：{} = {} 元",
            parts.join(" + "),
            amount.to_py_str()
        );
        return Ok(AccrualResult {
            amount,
            mechanism: mechanism.to_string(),
            formula,
            clause,
            industry_name,
            variant_name,
            tiers: lines,
            warnings,
            provenance,
            basis: None,
        });
    }
    let rate_v = require_value(node, "rate", "industry/variant")?;
    let rate = dec_str(&py_str(rate_v))?;
    let amount = quantize_money(&rate.mul(&request.basis_value))?;
    let formula = if mechanism == "by_revenue_rate" {
        format!(
            "营业收入 {} 元 × 费率 {} = {} 元",
            request.basis_value.to_py_str(),
            rate.to_py_str(),
            amount.to_py_str()
        )
    } else {
        format!(
            "工程造价 {} 元 × 费率 {} = {} 元",
            request.basis_value.to_py_str(),
            rate.to_py_str(),
            amount.to_py_str()
        )
    };
    Ok(AccrualResult {
        amount,
        mechanism: mechanism.to_string(),
        formula,
        clause,
        industry_name,
        variant_name,
        tiers: vec![],
        warnings,
        provenance,
        basis: None,
    })
}

// ------------------------------------------------------------------ basis decisions

#[derive(Clone)]
struct BasisDecision {
    kind: String,
    clause: String,
    chosen_variant: Option<String>,
    chosen_industry: Option<String>,
    excluded: Vec<(String, String)>,
    inputs_required: Vec<String>,
    basis_value: Option<String>,
    notes: Vec<String>,
}

impl BasisDecision {
    fn none(clause: String) -> BasisDecision {
        BasisDecision {
            kind: "none".to_string(),
            clause,
            chosen_variant: None,
            chosen_industry: None,
            excluded: Vec::new(),
            inputs_required: Vec::new(),
            basis_value: None,
            notes: Vec::new(),
        }
    }
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("kind", JsonValue::str(self.kind.clone())),
            ("clause", JsonValue::str(self.clause.clone())),
            (
                "chosen_variant",
                match &self.chosen_variant {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            (
                "chosen_industry",
                match &self.chosen_industry {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            (
                "excluded",
                JsonValue::Array(
                    self.excluded
                        .iter()
                        .map(|(item, reason)| {
                            JsonValue::obj(vec![
                                ("item", JsonValue::str(item.clone())),
                                ("reason", JsonValue::str(reason.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "inputs_required",
                JsonValue::Array(
                    self.inputs_required
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
            (
                "basis_value",
                match &self.basis_value {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            (
                "notes",
                JsonValue::Array(
                    self.notes
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

fn choose_mine_variant(
    industry: &JsonValue,
    mine_type: Option<&JsonValue>,
    hazards: &[JsonValue],
) -> Result<BasisDecision, String> {
    let variants: &[JsonValue] = industry
        .get("variants")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    if variants.is_empty() {
        return Ok(BasisDecision::none(get_str_default(industry, "clause", "")));
    }
    let mine_type_present = mine_type.is_some_and(|v| !v.is_null());
    if !mine_type_present && hazards.is_empty() {
        let mut d = BasisDecision::none(get_str_default(industry, "clause", ""));
        d.kind = "mine_variant".to_string();
        d.inputs_required = vec!["mine_type".to_string()];
        return Ok(d);
    }
    let mut matched: Vec<&JsonValue> = Vec::new();
    for variant in variants {
        let empty = JsonValue::Object(vec![]);
        let conditions = variant
            .get("conditions")
            .filter(|v| v.truthy())
            .unwrap_or(&empty);
        if let Some(mt) = conditions.get("mine_type") {
            if let Some(mine) = mine_type {
                if mt == mine {
                    matched.push(variant);
                }
            }
        }
        let hz: &[JsonValue] = conditions
            .get("hazards")
            .and_then(|v| v.as_array())
            .unwrap_or(&[]);
        for hazard in hazards {
            if hz.iter().any(|h| h == hazard) {
                matched.push(variant);
            }
        }
    }
    if matched.is_empty() {
        let hz_repr = format!(
            "[{}]",
            hazards
                .iter()
                .map(|h| h.py_repr())
                .collect::<Vec<_>>()
                .join(", ")
        );
        return Err(format!(
            "行业 {} 未匹配到任何矿井变体（mine_type={}, hazards={}）",
            py_str(industry.get("industry_id").unwrap_or(&JsonValue::Null)),
            match mine_type {
                None => "None".to_string(),
                Some(v) => v.py_repr(),
            },
            hz_repr
        ));
    }
    matched.sort_by(|a, b| {
        let sa = py_int_opt(a.get("severity")).unwrap_or(0);
        let sb = py_int_opt(b.get("severity")).unwrap_or(0);
        let ord = sb.cmp(&sa); // -severity ascending == severity descending
        if ord != Ordering::Equal {
            return ord;
        }
        let va = py_str(a.get("variant_id").unwrap_or(&JsonValue::Null));
        let vb = py_str(b.get("variant_id").unwrap_or(&JsonValue::Null));
        va.cmp(&vb)
    });
    let chosen = matched[0];
    let excluded: Vec<(String, String)> = matched[1..]
        .iter()
        .map(|v| {
            (
                py_str(v.get("variant_id").unwrap_or(&JsonValue::Null)),
                "severity 低于选定变体（从高提取）".to_string(),
            )
        })
        .collect();
    let clause = match chosen.get("clause").filter(|v| v.truthy()) {
        Some(v) => py_str(v),
        None => get_str_default(industry, "clause", ""),
    };
    Ok(BasisDecision {
        kind: "mine_variant".to_string(),
        clause,
        chosen_variant: Some(py_str(chosen.get("variant_id").unwrap_or(&JsonValue::Null))),
        chosen_industry: None,
        excluded,
        inputs_required: vec![],
        basis_value: None,
        notes: vec!["多种灾害并存矿井从高提取".to_string()],
    })
}

fn resolve_multi_business(
    ruleset: &JsonValue,
    businesses: &[JsonValue],
) -> Result<BasisDecision, String> {
    let rule = ruleset
        .get("basis_rules")
        .filter(|v| v.truthy())
        .and_then(|v| v.get("multi_business"))
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let clause = get_str_default(&rule, "clause", "第五十二条");
    if businesses.is_empty() {
        return Ok(BasisDecision::none(clause));
    }
    let can_separate = businesses
        .iter()
        .all(|b| truthy_opt(b.get("separate_accounting")));
    if can_separate {
        let notes: Vec<String> = businesses
            .iter()
            .map(|b| {
                format!(
                    "分别核算：{} 营收 {}",
                    py_str(b.get("industry_id").unwrap_or(&JsonValue::Null)),
                    py_str(b.get("revenue").unwrap_or(&JsonValue::Null))
                )
            })
            .collect();
        let mut d = BasisDecision::none(clause);
        d.kind = "multi_business".to_string();
        d.notes = notes;
        return Ok(d);
    }
    let mut ranked: Vec<&JsonValue> = businesses.iter().collect();
    let revenue_of = |b: &JsonValue| -> Result<PyDec, String> {
        dec_str(&py_str(b.get("revenue").unwrap_or(&JsonValue::Int(0))))
    };
    let mut rev: Vec<PyDec> = Vec::new();
    for b in &ranked {
        rev.push(revenue_of(b)?);
    }
    let mut idx: Vec<usize> = (0..ranked.len()).collect();
    let mut err: Option<String> = None;
    idx.sort_by(|&i, &j| {
        let cmp = rev[j].cmp_val(&rev[i]);
        if cmp != Ordering::Equal {
            return cmp;
        }
        let ia = py_str(ranked[i].get("industry_id").unwrap_or(&JsonValue::Null));
        let ib = py_str(ranked[j].get("industry_id").unwrap_or(&JsonValue::Null));
        ia.cmp(&ib)
    });
    let ordered: Vec<&JsonValue> = idx.iter().map(|&i| ranked[i]).collect();
    let _ = &mut ranked;
    let _ = &mut err;
    let chosen = ordered[0];
    let excluded: Vec<(String, String)> = ordered[1..]
        .iter()
        .map(|b| {
            (
                py_str(b.get("industry_id").unwrap_or(&JsonValue::Null)),
                "营业收入占比低于选定业务（不能分别核算）".to_string(),
            )
        })
        .collect();
    let mut d = BasisDecision::none(clause);
    d.kind = "multi_business".to_string();
    d.chosen_industry = Some(py_str(
        chosen.get("industry_id").unwrap_or(&JsonValue::Null),
    ));
    d.excluded = excluded;
    d.notes = vec!["不能分别核算：按营业收入占比最高业务对合计营业收入计提".to_string()];
    Ok(d)
}

fn resolve_net_basis(
    ruleset: &JsonValue,
    revenue: Option<PyDec>,
    purchased_cost: Option<PyDec>,
    is_contractor: bool,
) -> Result<BasisDecision, String> {
    let rule = ruleset
        .get("basis_rules")
        .filter(|v| v.truthy())
        .and_then(|v| v.get("net_basis"))
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let clause = get_str_default(&rule, "clause", "第五十三条");
    if !is_contractor {
        return Ok(BasisDecision::none(clause));
    }
    let (Some(revenue), Some(purchased_cost)) = (revenue, purchased_cost) else {
        let mut d = BasisDecision::none(clause);
        d.kind = "net_basis".to_string();
        d.inputs_required = vec!["revenue".to_string(), "purchased_cost".to_string()];
        return Ok(d);
    };
    let threshold = dec_str(&get_str_default(&rule, "threshold", "0"))?;
    let ratio = if revenue.is_zero() {
        PyDec::zero()
    } else {
        purchased_cost
            .div(&revenue)
            .ok_or_else(|| "division".to_string())?
    };
    let q2 = |d: &PyDec| -> String {
        let q = d
            .mul(&PyDec::from_i64(100))
            .quantize_exp(-2, false)
            .unwrap_or_else(|| d.mul(&PyDec::from_i64(100)));
        q.to_py_str()
    };
    if ratio.cmp_val(&threshold) == Ordering::Greater {
        let net = revenue.sub(&purchased_cost);
        let mut d = BasisDecision::none(clause);
        d.kind = "net_basis".to_string();
        d.basis_value = Some(net.to_py_str());
        d.notes = vec![format!(
            "外购成本占营业收入 {}%（> 规则包阈值 {}%）→ 按净额计提",
            q2(&ratio),
            q2(&threshold)
        )];
        return Ok(d);
    }
    let mut d = BasisDecision::none(clause);
    d.kind = "net_basis".to_string();
    d.notes = vec![format!(
        "外购成本占营业收入 {}%（未高于阈值 {}%）→ 不适用净额口径",
        q2(&ratio),
        q2(&threshold)
    )];
    Ok(d)
}

fn decide_basis(ruleset: &JsonValue, case: &Case) -> Result<BasisDecision, String> {
    let raw = &case.raw;
    let businesses: &[JsonValue] = raw
        .get("businesses")
        .filter(|v| v.truthy())
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    if !businesses.is_empty() {
        let multi = resolve_multi_business(ruleset, businesses)?;
        if multi
            .chosen_industry
            .as_ref()
            .is_some_and(|s| !s.is_empty())
        {
            return Ok(multi);
        }
        if multi.kind != "none" {
            return Ok(multi);
        }
    }
    let revenue = raw.get("revenue");
    let is_contractor = truthy_opt(raw.get("is_contractor"));
    let purchased_present = raw.get("purchased_cost").is_some_and(|v| !v.is_null());
    if is_contractor || purchased_present {
        let revenue_dec = match revenue {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(dec_str(&py_str(v))?),
        };
        let purchased_dec = match raw.get("purchased_cost") {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(dec_str(&py_str(v))?),
        };
        let net = resolve_net_basis(ruleset, revenue_dec, purchased_dec, is_contractor)?;
        if !net.inputs_required.is_empty() || net.basis_value.is_some() {
            return Ok(net);
        }
    }
    let industry = find_industry(ruleset, &case.industry_id)?;
    let variants: &[JsonValue] = industry
        .get("variants")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    let any_conditions = variants.iter().any(|v| truthy_opt(v.get("conditions")));
    if !variants.is_empty() && any_conditions && case.variant_id.is_none() {
        let hazards: Vec<JsonValue> = raw
            .get("hazards")
            .filter(|v| v.truthy())
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        return choose_mine_variant(industry, raw.get("mine_type"), &hazards);
    }
    Ok(BasisDecision::none(get_str_default(industry, "clause", "")))
}

// ------------------------------------------------------------------ spending

struct LedgerItem {
    item_key: String,
    subject: String,
    summary: String,
    amount: PyDec,
}

#[derive(Clone)]
struct CheckFinding {
    item_key: String,
    subject: String,
    summary: String,
    amount: PyDec,
    state: String,
    clause: String,
    entry_id: String,
    reason: String,
}

impl CheckFinding {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("item_key", JsonValue::str(self.item_key.clone())),
            ("subject", JsonValue::str(self.subject.clone())),
            ("summary", JsonValue::str(self.summary.clone())),
            ("amount", JsonValue::str(self.amount.to_py_str())),
            ("state", JsonValue::str(self.state.clone())),
            ("clause", JsonValue::str(self.clause.clone())),
            ("entry_id", JsonValue::str(self.entry_id.clone())),
            ("reason", JsonValue::str(self.reason.clone())),
        ])
    }
}

struct CheckReport {
    industry_id: String,
    findings: Vec<CheckFinding>,
    redlines: Vec<CheckFinding>,
}

impl CheckReport {
    fn counts(&self) -> Vec<(String, i64)> {
        let mut out: Vec<(String, i64)> = Vec::new();
        for f in &self.findings {
            if let Some(slot) = out.iter_mut().find(|(k, _)| k == &f.state) {
                slot.1 += 1;
            } else {
                out.push((f.state.clone(), 1));
            }
        }
        out
    }
    fn as_json(&self) -> JsonValue {
        let mut counts = JsonValue::Object(vec![]);
        for (k, n) in self.counts() {
            counts.set(&k, JsonValue::Int(n));
        }
        JsonValue::obj(vec![
            ("industry_id", JsonValue::str(self.industry_id.clone())),
            ("counts", counts),
            (
                "findings",
                JsonValue::Array(self.findings.iter().map(|f| f.as_json()).collect()),
            ),
            (
                "redlines",
                JsonValue::Array(self.redlines.iter().map(|f| f.as_json()).collect()),
            ),
        ])
    }
}

fn entry_matches(entry: &JsonValue, item: &LedgerItem) -> bool {
    let keywords: &[JsonValue] = entry
        .get("match_keywords")
        .filter(|v| v.truthy())
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    if keywords.is_empty() {
        return false;
    }
    let haystack = format!("{} {}", item.subject, item.summary);
    keywords.iter().any(|kw| haystack.contains(&py_str(kw)))
}

fn check_ledger(
    rules: &JsonValue,
    industry_id: &str,
    items: &[LedgerItem],
) -> Result<CheckReport, String> {
    if !IN_SCOPE_INDUSTRIES.contains(&industry_id) {
        return Err(format!(
            "行业 {} 的支出范围核查属首期未覆盖（首期：{}），不臆造结论",
            industry_id,
            IN_SCOPE_INDUSTRIES.join("、")
        ));
    }
    let entries: Vec<&JsonValue> = rules
        .get("entries")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|e| match e.get("industry_id").and_then(|v| v.as_str()) {
                    Some(iid) => iid == industry_id || iid == "*",
                    None => false,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut findings: Vec<CheckFinding> = Vec::new();
    for item in items {
        let allowed: Vec<&JsonValue> = entries
            .iter()
            .filter(|e| {
                e.get("category").and_then(|v| v.as_str()) == Some("允许") && entry_matches(e, item)
            })
            .cloned()
            .collect();
        let forbidden: Vec<&JsonValue> = entries
            .iter()
            .filter(|e| {
                e.get("category").and_then(|v| v.as_str()) == Some("禁止") && entry_matches(e, item)
            })
            .cloned()
            .collect();
        if !forbidden.is_empty() {
            let entry = forbidden[0];
            findings.push(CheckFinding {
                item_key: item.item_key.clone(),
                subject: item.subject.clone(),
                summary: item.summary.clone(),
                amount: item.amount.clone(),
                state: STATE_NONCOMPLIANT.to_string(),
                clause: get_str_default(entry, "clause", ""),
                entry_id: get_str_default(entry, "entry_id", ""),
                reason: "命中禁止性条目（红线）".to_string(),
            });
        } else if !allowed.is_empty() {
            let entry = allowed[0];
            findings.push(CheckFinding {
                item_key: item.item_key.clone(),
                subject: item.subject.clone(),
                summary: item.summary.clone(),
                amount: item.amount.clone(),
                state: STATE_COMPLIANT.to_string(),
                clause: get_str_default(entry, "clause", ""),
                entry_id: get_str_default(entry, "entry_id", ""),
                reason: "命中允许条目".to_string(),
            });
        } else {
            findings.push(CheckFinding {
                item_key: item.item_key.clone(),
                subject: item.subject.clone(),
                summary: item.summary.clone(),
                amount: item.amount.clone(),
                state: STATE_NOT_ASSESSED.to_string(),
                clause: String::new(),
                entry_id: String::new(),
                reason: "无可适用条目（**未评估**，非'符合'）".to_string(),
            });
        }
    }
    let redlines = findings
        .iter()
        .filter(|f| f.state == STATE_NONCOMPLIANT)
        .cloned()
        .collect();
    Ok(CheckReport {
        industry_id: industry_id.to_string(),
        findings,
        redlines,
    })
}

struct ProgressResult {
    year: i64,
    accrued: PyDec,
    used: PyDec,
    ratio: PyDec,
    threshold: PyDec,
    applicable: bool,
    disclosure_required: bool,
    clause: String,
    points: Vec<String>,
}

impl ProgressResult {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("year", JsonValue::Int(self.year)),
            ("accrued", JsonValue::str(self.accrued.to_py_str())),
            ("used", JsonValue::str(self.used.to_py_str())),
            ("ratio", JsonValue::str(self.ratio.to_py_str())),
            ("threshold", JsonValue::str(self.threshold.to_py_str())),
            ("applicable", JsonValue::Bool(self.applicable)),
            (
                "disclosure_required",
                JsonValue::Bool(self.disclosure_required),
            ),
            ("clause", JsonValue::str(self.clause.clone())),
            (
                "points",
                JsonValue::Array(
                    self.points
                        .iter()
                        .map(|p| JsonValue::str(p.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

fn compute_progress(
    progress_rules: &JsonValue,
    year: i64,
    accrued: PyDec,
    used: PyDec,
    threshold_id: &str,
) -> Result<ProgressResult, String> {
    let thresholds = progress_rules
        .get("thresholds")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    let node = thresholds
        .iter()
        .find(|c| c.get("threshold_id").and_then(|v| v.as_str()) == Some(threshold_id));
    let Some(node) = node else {
        return Err(format!("progress.json 未登记门槛：{}", quote(threshold_id)));
    };
    let thr_v = node
        .get("threshold")
        .ok_or_else(|| format!("progress.json 未登记门槛：{}", quote(threshold_id)))?;
    let threshold = dec_str(&py_str(thr_v))?;
    let clause = get_str_default(node, "clause", "");
    let points: Vec<String> = node
        .get("disclosure_points")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(py_str).collect())
        .unwrap_or_default();
    if accrued.is_zero() {
        return Ok(ProgressResult {
            year,
            accrued,
            used,
            ratio: PyDec::zero(),
            threshold,
            applicable: false,
            disclosure_required: false,
            clause,
            points,
        });
    }
    let raw_ratio = used
        .div(&accrued)
        .ok_or_else(|| "division by zero".to_string())?;
    let ratio = quantize_money(&raw_ratio)?;
    let disclosure_required = ratio.cmp_val(&threshold) == Ordering::Less;
    Ok(ProgressResult {
        year,
        accrued,
        used,
        ratio,
        threshold,
        applicable: true,
        disclosure_required,
        clause,
        points,
    })
}

// ------------------------------------------------------------------ diff

struct DiffItem {
    industry_id: String,
    variant_id: Option<String>,
    kind: String,
    old_value: Option<String>,
    new_value: Option<String>,
    old_clause: String,
    new_clause: String,
    old_doc_no: String,
    new_doc_no: String,
}

impl DiffItem {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("industry_id", JsonValue::str(self.industry_id.clone())),
            (
                "variant_id",
                match &self.variant_id {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            ("kind", JsonValue::str(self.kind.clone())),
            (
                "old_value",
                match &self.old_value {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            (
                "new_value",
                match &self.new_value {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
            ("old_clause", JsonValue::str(self.old_clause.clone())),
            ("new_clause", JsonValue::str(self.new_clause.clone())),
            ("old_doc_no", JsonValue::str(self.old_doc_no.clone())),
            ("new_doc_no", JsonValue::str(self.new_doc_no.clone())),
        ])
    }
}

struct DiffReport {
    old_doc_no: String,
    new_doc_no: String,
    items: Vec<DiffItem>,
    compared_industries: Vec<String>,
}

impl DiffReport {
    fn counts(&self) -> Vec<(String, i64)> {
        let mut out: Vec<(String, i64)> = Vec::new();
        for item in &self.items {
            if let Some(slot) = out.iter_mut().find(|(k, _)| k == &item.kind) {
                slot.1 += 1;
            } else {
                out.push((item.kind.clone(), 1));
            }
        }
        out
    }
    fn as_json(&self) -> JsonValue {
        let mut counts = JsonValue::Object(vec![]);
        for (k, n) in self.counts() {
            counts.set(&k, JsonValue::Int(n));
        }
        JsonValue::obj(vec![
            ("old_doc_no", JsonValue::str(self.old_doc_no.clone())),
            ("new_doc_no", JsonValue::str(self.new_doc_no.clone())),
            ("counts", counts),
            (
                "compared_industries",
                JsonValue::Array(
                    self.compared_industries
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
            (
                "items",
                JsonValue::Array(self.items.iter().map(|i| i.as_json()).collect()),
            ),
        ])
    }
}

fn index_ruleset(ruleset: &JsonValue) -> BTreeMap<(String, Option<String>), JsonValue> {
    let mut index = BTreeMap::new();
    if let Some(industries) = ruleset.get("industries").and_then(|v| v.as_array()) {
        for industry in industries {
            let industry_id = py_str(industry.get("industry_id").unwrap_or(&JsonValue::Null));
            let variants: &[JsonValue] = industry
                .get("variants")
                .filter(|v| v.truthy())
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            if variants.is_empty() {
                let mut node = industry.clone();
                node.set("_industry_id", JsonValue::str(industry_id.clone()));
                index.insert((industry_id.clone(), None), node);
            }
            for variant in variants {
                let mut node = variant.clone();
                node.set("_industry_id", JsonValue::str(industry_id.clone()));
                let mech = industry
                    .get("mechanism")
                    .cloned()
                    .unwrap_or(JsonValue::Null);
                if !node.contains_key("mechanism") {
                    node.set("mechanism", mech);
                }
                let vid = py_str(variant.get("variant_id").unwrap_or(&JsonValue::Null));
                index.insert((industry_id.clone(), Some(vid)), node);
            }
        }
    }
    index
}

fn metric_of(node: &JsonValue) -> (Option<String>, Option<String>) {
    let value = node.get("value").filter(|v| !v.is_null()).map(py_str);
    let mut rate = node.get("rate").filter(|v| !v.is_null()).map(py_str);
    let segments = node
        .get("segments")
        .filter(|v| v.truthy())
        .and_then(|v| v.as_array());
    if let Some(segs) = segments {
        if value.is_none() && rate.is_none() {
            let parts: Vec<String> = segs
                .iter()
                .map(|seg| py_str(seg.get("rate").unwrap_or(&JsonValue::Null)))
                .collect();
            rate = Some(parts.join("|"));
        }
    }
    (value, rate)
}

fn compare_rulesets(old_ruleset: &JsonValue, new_ruleset: &JsonValue) -> DiffReport {
    let old_index = index_ruleset(old_ruleset);
    let new_index = index_ruleset(new_ruleset);
    let old_doc = get_str_default(old_ruleset, "doc_no", "");
    let new_doc = get_str_default(new_ruleset, "doc_no", "");
    let mut keys: Vec<(String, Option<String>)> = old_index.keys().cloned().collect();
    for k in new_index.keys() {
        if !old_index.contains_key(k) {
            keys.push(k.clone());
        }
    }
    keys.sort_by(|a, b| {
        let av = a.1.clone().unwrap_or_default();
        let bv = b.1.clone().unwrap_or_default();
        (a.0.as_str(), av.as_str()).cmp(&(b.0.as_str(), bv.as_str()))
    });
    let mut items: Vec<DiffItem> = Vec::new();
    for key in keys {
        let (industry_id, variant_id) = key.clone();
        let old_node = old_index.get(&key);
        let new_node = new_index.get(&key);
        match (old_node, new_node) {
            (None, Some(new_node)) => {
                let (new_value, new_rate) = metric_of(new_node);
                let nv = new_value.filter(|s| !s.is_empty()).or(new_rate);
                items.push(DiffItem {
                    industry_id,
                    variant_id,
                    kind: "added".to_string(),
                    old_value: None,
                    new_value: nv,
                    old_clause: String::new(),
                    new_clause: get_str_default(new_node, "clause", ""),
                    old_doc_no: old_doc.clone(),
                    new_doc_no: new_doc.clone(),
                });
            }
            (Some(old_node), None) => {
                let (old_value, old_rate) = metric_of(old_node);
                let ov = old_value.filter(|s| !s.is_empty()).or(old_rate);
                items.push(DiffItem {
                    industry_id,
                    variant_id,
                    kind: "removed".to_string(),
                    old_value: ov,
                    new_value: None,
                    old_clause: get_str_default(old_node, "clause", ""),
                    new_clause: String::new(),
                    old_doc_no: old_doc.clone(),
                    new_doc_no: new_doc.clone(),
                });
            }
            (Some(old_node), Some(new_node)) => {
                let (old_value, old_rate) = metric_of(old_node);
                let (new_value, new_rate) = metric_of(new_node);
                if old_value != new_value {
                    items.push(DiffItem {
                        industry_id: industry_id.clone(),
                        variant_id: variant_id.clone(),
                        kind: "value_changed".to_string(),
                        old_value,
                        new_value,
                        old_clause: get_str_default(old_node, "clause", ""),
                        new_clause: get_str_default(new_node, "clause", ""),
                        old_doc_no: old_doc.clone(),
                        new_doc_no: new_doc.clone(),
                    });
                }
                if old_rate != new_rate {
                    items.push(DiffItem {
                        industry_id,
                        variant_id,
                        kind: "rate_changed".to_string(),
                        old_value: old_rate,
                        new_value: new_rate,
                        old_clause: get_str_default(old_node, "clause", ""),
                        new_clause: get_str_default(new_node, "clause", ""),
                        old_doc_no: old_doc.clone(),
                        new_doc_no: new_doc.clone(),
                    });
                }
            }
            (None, None) => {}
        }
    }
    let mut compared: Vec<String> = old_index
        .keys()
        .map(|(i, _)| i.clone())
        .filter(|i| new_index.keys().any(|(j, _)| j == i))
        .collect();
    compared.sort();
    compared.dedup();
    DiffReport {
        old_doc_no: old_doc,
        new_doc_no: new_doc,
        items,
        compared_industries: compared,
    }
}

// ------------------------------------------------------------------ context + pipeline

struct Context {
    manifest: Manifest,
    units: UnitConverter,
}

impl Context {
    fn load() -> Result<Context, String> {
        let manifest = build_manifest()?;
        verify_integrity(&manifest)?;
        let units_raw = data::json_static(SLUG, "units.json");
        let units = UnitConverter::build(units_raw)?;
        Ok(Context { manifest, units })
    }
    fn ruleset(&self, r: &RRef) -> &'static JsonValue {
        data::json_static(SLUG, &flat_name("ruleset", &r.version))
    }
    fn spending(&self, r: &RRef) -> &'static JsonValue {
        data::json_static(SLUG, &flat_name("spending", &r.version))
    }
    fn progress(&self, r: &RRef) -> &'static JsonValue {
        data::json_static(SLUG, &flat_name("progress", &r.version))
    }
    fn coordinate(&self, r: &RRef) -> JsonValue {
        let mut coords = r.as_json();
        coords.set(
            "next_review",
            JsonValue::str(self.manifest.next_review.clone()),
        );
        coords.set(
            "review_interval",
            JsonValue::str(self.manifest.review_interval.clone()),
        );
        coords
    }
}

#[derive(Clone)]
struct Case {
    enterprise_id: String,
    enterprise_name: String,
    industry_id: String,
    year: i64,
    basis_kind: String,
    basis_value: PyDec,
    basis_unit: String,
    variant_id: Option<String>,
    raw: JsonValue,
}

impl Case {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("enterprise_id", JsonValue::str(self.enterprise_id.clone())),
            (
                "enterprise_name",
                JsonValue::str(self.enterprise_name.clone()),
            ),
            ("industry_id", JsonValue::str(self.industry_id.clone())),
            ("year", JsonValue::Int(self.year)),
            ("basis_kind", JsonValue::str(self.basis_kind.clone())),
            ("basis_value", JsonValue::str(self.basis_value.to_py_str())),
            ("basis_unit", JsonValue::str(self.basis_unit.clone())),
            (
                "variant_id",
                match &self.variant_id {
                    Some(s) => JsonValue::str(s.clone()),
                    None => JsonValue::Null,
                },
            ),
        ])
    }
}

fn build_case(payload: &JsonValue) -> Result<Case, String> {
    if payload.as_object().is_none() {
        return Err("企业档案必须是 JSON 对象".to_string());
    }
    let unknown: Vec<String> = sorted_keys(payload)
        .into_iter()
        .filter(|k| !PROFILE_KEYS.contains(&k.as_str()))
        .collect();
    if !unknown.is_empty() {
        return Err(format!("企业档案含未知字段：{}", unknown.join(", ")));
    }
    let required = [
        "enterprise_id",
        "enterprise_name",
        "industry_id",
        "year",
        "basis_kind",
        "basis_value",
        "basis_unit",
    ];
    let missing: Vec<&str> = required
        .iter()
        .filter(|key| match payload.get(key) {
            None | Some(JsonValue::Null) => true,
            Some(JsonValue::Str(s)) => s.is_empty(),
            _ => false,
        })
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(format!("企业档案缺少必填字段：{}", missing.join(", ")));
    }
    let year_opt = py_int_opt(payload.get("year"));
    let basis_dec = match payload.get("basis_value") {
        Some(v) => dec_of(v).ok(),
        None => None,
    };
    let (Some(year), Some(basis_value)) = (year_opt, basis_dec) else {
        return Err("year / basis_value 不可解析".to_string());
    };
    if !(1900..=2200).contains(&year) {
        return Err(format!(
            "year 超出合理范围：{}",
            payload
                .get("year")
                .map(|v| v.py_repr())
                .unwrap_or_else(|| "None".to_string())
        ));
    }
    Ok(Case {
        enterprise_id: py_str(payload.get("enterprise_id").unwrap()),
        enterprise_name: py_str(payload.get("enterprise_name").unwrap()),
        industry_id: py_str(payload.get("industry_id").unwrap()),
        year,
        basis_kind: py_str(payload.get("basis_kind").unwrap()),
        basis_value,
        basis_unit: py_str(payload.get("basis_unit").unwrap()),
        variant_id: payload.get("variant_id").filter(|v| v.truthy()).map(py_str),
        raw: payload.clone(),
    })
}

struct CalcReport {
    coordinate: JsonValue,
    case: Case,
    result: Option<AccrualResult>,
    gate: GateResult,
    warnings: Vec<String>,
    basis: Option<BasisDecision>,
    inputs_required: Vec<String>,
}

fn compute_calc(ctx: &Context, case: &Case) -> Result<CalcReport, String> {
    let ref_ = ctx.manifest.resolve_year(case.year)?;
    let ruleset = ctx.ruleset(ref_);
    let gate = check_scope(ruleset, "calc", None, None, Some(&case.industry_id))?;
    let coordinate = ctx.coordinate(ref_);
    let mut warnings: Vec<String> = Vec::new();
    let (basis_value_init, unit_warning) =
        ctx.units.to_base(&case.basis_value, &case.basis_unit)?;
    if let Some(w) = unit_warning {
        warnings.push(w);
    }
    if !gate.ok {
        return Ok(CalcReport {
            coordinate,
            case: case.clone(),
            result: None,
            gate,
            warnings,
            basis: None,
            inputs_required: Vec::new(),
        });
    }
    let decision = decide_basis(ruleset, case)?;
    if !decision.inputs_required.is_empty() {
        let inputs_required = decision.inputs_required.clone();
        return Ok(CalcReport {
            coordinate,
            case: case.clone(),
            result: None,
            gate,
            warnings,
            basis: Some(decision),
            inputs_required,
        });
    }
    let variant_id = case
        .variant_id
        .clone()
        .or_else(|| decision.chosen_variant.clone());
    let mut basis_value = basis_value_init;
    if let Some(bv) = &decision.basis_value {
        basis_value = dec_str(bv)?;
        warnings.push(format!(
            "依据选择：第五十三条净额口径生效——依据量取净额 {} 元",
            bv
        ));
    }
    let request = AccrualRequest {
        industry_id: case.industry_id.clone(),
        basis_kind: case.basis_kind.clone(),
        basis_value,
        basis_unit: if case.basis_kind != "output" {
            "CNY".to_string()
        } else {
            case.basis_unit.clone()
        },
        variant_id,
        warnings: warnings.clone(),
    };
    let mut result = accrual_compute(ruleset, &request)?;
    let mut merged: Vec<String> = Vec::new();
    for w in warnings.iter().chain(result.warnings.iter()) {
        if !merged.contains(w) {
            merged.push(w.clone());
        }
    }
    let basis_payload = if decision.kind != "none" {
        Some(decision.as_json())
    } else {
        None
    };
    if basis_payload.is_some() && result.basis.is_none() {
        result.basis = basis_payload.clone();
    }
    Ok(CalcReport {
        coordinate,
        case: case.clone(),
        result: Some(result),
        gate,
        warnings: merged,
        basis: basis_payload.map(|_| decision),
        inputs_required: Vec::new(),
    })
}

fn build_ledger(raw_items: &JsonValue) -> Result<Vec<LedgerItem>, String> {
    let Some(arr) = raw_items.as_array() else {
        return Err("ledger 必须是数组".to_string());
    };
    let mut items = Vec::new();
    for (index, raw) in arr.iter().enumerate() {
        if raw.as_object().is_none() {
            return Err(format!("ledger[{}] 必须是对象", index));
        }
        let missing: Vec<&str> = ["item_key", "subject", "summary", "amount"]
            .iter()
            .filter(|key| match raw.get(key) {
                None | Some(JsonValue::Null) => true,
                Some(JsonValue::Str(s)) => s.is_empty(),
                _ => false,
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(format!("ledger[{}] 缺字段：{}", index, missing.join(", ")));
        }
        let amount = match dec_of(raw.get("amount").unwrap()).and_then(|d| quantize_money(&d)) {
            Ok(a) => a,
            Err(_) => return Err(format!("ledger[{}].amount 不可解析", index)),
        };
        items.push(LedgerItem {
            item_key: py_str(raw.get("item_key").unwrap()),
            subject: py_str(raw.get("subject").unwrap()),
            summary: py_str(raw.get("summary").unwrap()),
            amount,
        });
    }
    Ok(items)
}

enum SpendOutcome {
    Blocked(GateResult),
    Report(CheckReport),
}

enum ProgressOutcome {
    Blocked(GateResult),
    Report(ProgressResult),
}

fn check_spending(
    ctx: &Context,
    case: &Case,
    items: &[LedgerItem],
) -> Result<SpendOutcome, String> {
    let ref_ = ctx.manifest.resolve_year(case.year)?;
    let ruleset = ctx.ruleset(ref_);
    let rules = ctx.spending(ref_);
    let gate = check_scope(ruleset, "check", Some(rules), None, None)?;
    if !gate.ok {
        return Ok(SpendOutcome::Blocked(gate));
    }
    let report = check_ledger(rules, &case.industry_id, items)?;
    Ok(SpendOutcome::Report(report))
}

fn progress_for(
    ctx: &Context,
    case: &Case,
    accrued: PyDec,
    used: PyDec,
    threshold_id: &str,
) -> Result<ProgressOutcome, String> {
    let ref_ = ctx.manifest.resolve_year(case.year)?;
    let ruleset = ctx.ruleset(ref_);
    let rules = ctx.progress(ref_);
    let gate = check_scope(ruleset, "progress", None, Some(rules), None)?;
    if !gate.ok {
        return Ok(ProgressOutcome::Blocked(gate));
    }
    let result = compute_progress(rules, case.year, accrued, used, threshold_id)?;
    Ok(ProgressOutcome::Report(result))
}

fn diff_for(ctx: &Context, from_year: i64, to_year: i64) -> Result<Option<DiffReport>, String> {
    let old_ref = ctx.manifest.resolve_year(from_year)?;
    let new_ref = ctx.manifest.resolve_year(to_year)?;
    if old_ref.ruleset_id == new_ref.ruleset_id {
        return Ok(None);
    }
    Ok(Some(compare_rulesets(
        ctx.ruleset(old_ref),
        ctx.ruleset(new_ref),
    )))
}

// ------------------------------------------------------------------ findings

fn anchor_fee<'a>(basis: &'a Basis, clause_id: &str) -> Result<&'a Clause, OrganError> {
    match basis.clause(clause_id) {
        None => Err(OrganError::contract_error(format!(
            "条文库缺少本器官的必要条款：{}",
            clause_id
        ))),
        Some(c) => Ok(c),
    }
}

fn industry_clause(version: &str, industry_id: &str) -> String {
    format!("fee:{}:industry:{}", version, industry_id)
}
fn variant_clause(version: &str, industry_id: &str, variant_id: &str) -> String {
    format!("fee:{}:variant:{}:{}", version, industry_id, variant_id)
}
fn basis_clause(version: &str, kind: &str) -> String {
    format!("fee:{}:basis:{}", version, kind)
}
fn progress_clause(version: &str, threshold_id: &str) -> String {
    format!("fee:{}:progress:{}", version, threshold_id)
}
fn spending_clause(version: &str, entry_id: &str) -> String {
    format!("fee:{}:spending:{}", version, entry_id)
}

fn rules_finding(ctx: &Context, basis: &Basis) -> Result<Finding, OrganError> {
    let refs = &ctx.manifest.refs;
    let mut counts: Vec<String> = Vec::new();
    for r in refs {
        let ruleset = ctx.ruleset(r);
        let n = ruleset
            .get("industries")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        counts.push(format!("{}（{}：行业 {}）", r.doc_no, r.version, n));
    }
    let message = format!(
        "规则包：{}；复核周期 {} / 下次复核 {}",
        counts.join("；"),
        or_default_truthy(
            Some(&JsonValue::str(ctx.manifest.review_interval.clone())),
            "未登记"
        ),
        or_default_truthy(
            Some(&JsonValue::str(ctx.manifest.next_review.clone())),
            "未登记"
        )
    );
    let anchor = anchor_fee(basis, CLAUSE_RULES)?;
    let rulesets = JsonValue::Array(refs.iter().map(|r| r.as_json()).collect());
    Ok(
        Finding::new(RULE_RULES, PASS, message, Some(anchor)).evidence_entries(vec![
            ("rulesets".to_string(), rulesets),
            (
                "review_interval".to_string(),
                JsonValue::str(ctx.manifest.review_interval.clone()),
            ),
            (
                "next_review".to_string(),
                JsonValue::str(ctx.manifest.next_review.clone()),
            ),
        ]),
    )
}

fn gate_finding(scope: &str, gate: &GateResult, basis: &Basis) -> Result<Finding, OrganError> {
    let blockers = &gate.blockers;
    let mut detail = blockers
        .iter()
        .take(5)
        .map(|b| format!("{} [{}] {}", b.path, b.status, b.clause))
        .collect::<Vec<_>>()
        .join("；");
    if blockers.len() > 5 {
        detail.push_str(&format!("；…共 {} 条", blockers.len()));
    }
    let message = format!(
        "门控拦截（作用域 {}）：{} 条未核对条目不得进入计算路径——{}",
        scope,
        blockers.len(),
        detail
    );
    let anchor = anchor_fee(basis, CLAUSE_GATE)?;
    Ok(Finding::new(
        format!("{}:{}", RULE_GATE, scope),
        FAIL,
        message,
        Some(anchor),
    )
    .evidence_entries(pairs_of(&gate.as_json())))
}

fn calc_findings(
    report: &CalcReport,
    version: &str,
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    let mut findings = Vec::new();
    if let Some(decision) = &report.basis {
        if decision.kind != "none" {
            let clause_id = if let Some(cv) = &decision.chosen_variant {
                if !cv.is_empty() {
                    variant_clause(version, &report.case.industry_id, cv)
                } else {
                    basis_clause(version, &decision.kind)
                }
            } else {
                basis_clause(version, &decision.kind)
            };
            let notes_text = if decision.notes.is_empty() {
                "已按规则包判定".to_string()
            } else {
                decision.notes.join("；")
            };
            let message = format!(
                "依据选择（{}，{}）：{}",
                decision.kind,
                if decision.clause.is_empty() {
                    String::new()
                } else {
                    decision.clause.clone()
                },
                notes_text
            );
            let anchor = anchor_fee(basis, &clause_id)?;
            findings.push(
                Finding::new(
                    format!("{}:{}", RULE_BASIS, decision.kind),
                    PASS,
                    message,
                    Some(anchor),
                )
                .evidence_entries(pairs_of(&decision.as_json())),
            );
        }
    }
    let result = report.result.as_ref().expect("result");
    let variant_id = match &report.case.variant_id {
        Some(v) if !v.is_empty() => Some(v.clone()),
        _ => report.basis.as_ref().and_then(|d| d.chosen_variant.clone()),
    };
    let clause_id = match &variant_id {
        Some(v) if !v.is_empty() => variant_clause(version, &report.case.industry_id, v),
        _ => industry_clause(version, &report.case.industry_id),
    };
    let anchor = anchor_fee(basis, &clause_id)?;
    let message = format!(
        "应计提 {} 元（{}）：{}；条款 {}",
        result.amount.to_py_str(),
        result.industry_name,
        result.formula,
        result.clause
    );
    findings.push(
        Finding::new(RULE_ACCRUAL, PASS, message, Some(anchor))
            .evidence_entries(pairs_of(&result.as_json())),
    );
    Ok(findings)
}

fn spending_findings(
    outcome: &SpendOutcome,
    version: &str,
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    match outcome {
        SpendOutcome::Blocked(gate) => Ok(vec![gate_finding("check", gate, basis)?]),
        SpendOutcome::Report(report) => {
            let mut findings = Vec::new();
            for f in &report.findings {
                let (verdict, anchor): (&str, Option<&Clause>) = if f.state == STATE_NONCOMPLIANT {
                    (
                        FAIL,
                        Some(anchor_fee(basis, &spending_clause(version, &f.entry_id))?),
                    )
                } else if f.state == STATE_NOT_ASSESSED {
                    (NOT_APPLICABLE, None)
                } else {
                    (
                        PASS,
                        Some(anchor_fee(basis, &spending_clause(version, &f.entry_id))?),
                    )
                };
                let clause_text = if f.clause.is_empty() {
                    "无".to_string()
                } else {
                    f.clause.clone()
                };
                let message = format!(
                    "支出 {}（{}）：{}；条款 {}；{}",
                    f.item_key, f.subject, f.state, clause_text, f.reason
                );
                findings.push(
                    Finding::new(
                        format!("{}:{}", RULE_SPENDING, f.item_key),
                        verdict,
                        message,
                        anchor,
                    )
                    .evidence_entries(pairs_of(&f.as_json())),
                );
            }
            Ok(findings)
        }
    }
}

fn progress_findings(
    outcome: &ProgressOutcome,
    version: &str,
    basis: &Basis,
) -> Result<Finding, OrganError> {
    match outcome {
        ProgressOutcome::Blocked(gate) => gate_finding("progress", gate, basis),
        ProgressOutcome::Report(report) => {
            let clause_id = progress_clause(version, "default");
            let anchor = anchor_fee(basis, &clause_id)?;
            if !report.applicable {
                return Ok(Finding::new(
                    RULE_PROGRESS,
                    NOT_APPLICABLE,
                    "使用进度不适用（应计提金额为 0）",
                    Some(anchor),
                )
                .evidence_entries(pairs_of(&report.as_json())));
            }
            let message = if report.disclosure_required {
                format!(
                    "使用进度 {} 低于门槛 {}：须按规定披露并于下一年度 4 月底前提交书面说明（非阻断）",
                    report.ratio.to_py_str(),
                    report.threshold.to_py_str()
                )
            } else {
                let points = if report.points.is_empty() {
                    "—".to_string()
                } else {
                    report.points.join("；")
                };
                format!(
                    "使用进度 {} 达到门槛 {}：无需额外披露（{}）",
                    report.ratio.to_py_str(),
                    report.threshold.to_py_str(),
                    points
                )
            };
            Ok(Finding::new(RULE_PROGRESS, PASS, message, Some(anchor))
                .evidence_entries(pairs_of(&report.as_json())))
        }
    }
}

fn diff_finding(report: &DiffReport, basis: &Basis) -> Result<Finding, OrganError> {
    let mut counts = report.counts();
    counts.sort_by(|a, b| a.0.cmp(&b.0));
    let counts_text = if counts.is_empty() {
        "无".to_string()
    } else {
        counts
            .iter()
            .map(|(k, n)| format!("{}={}", k, n))
            .collect::<Vec<_>>()
            .join("、")
    };
    let message = format!(
        "{} → {} 差异 {} 条（{}）；已比对行业 {} 个",
        report.old_doc_no,
        report.new_doc_no,
        report.items.len(),
        counts_text,
        report.compared_industries.len()
    );
    let anchor = anchor_fee(basis, CLAUSE_DIFF)?;
    Ok(Finding::new(RULE_DIFF, PASS, message, Some(anchor))
        .evidence_entries(pairs_of(&report.as_json())))
}

fn evidence_get<'a>(finding: &'a Finding, key: &str) -> Option<&'a JsonValue> {
    finding
        .evidence
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

fn summary_finding(findings: &[Finding], basis: &Basis) -> Result<Finding, OrganError> {
    let fails: Vec<&Finding> = findings.iter().filter(|f| f.verdict == FAIL).collect();
    let mut accrual: Option<String> = None;
    for f in findings {
        if f.rule_id == RULE_ACCRUAL {
            accrual = evidence_get(f, "amount").map(py_str);
        }
    }
    let mut parts: Vec<String> = vec![match &accrual {
        Some(a) if !a.is_empty() => format!("应计提 {} 元", a),
        _ => "计提未产出".to_string(),
    }];
    let spending_findings: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.rule_id.starts_with(&format!("{}:", RULE_SPENDING)))
        .collect();
    if !spending_findings.is_empty() {
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for f in &spending_findings {
            let state = evidence_get(f, "state")
                .map(py_str)
                .unwrap_or_else(|| "None".to_string());
            *counts.entry(state).or_insert(0) += 1;
        }
        let joined = counts
            .iter()
            .map(|(k, n)| format!("{}={}", k, n))
            .collect::<Vec<_>>()
            .join("、");
        parts.push(format!("支出 {}", joined));
    }
    let progress: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.rule_id == RULE_PROGRESS)
        .collect();
    if !progress.is_empty() {
        let evidence = &progress[0].evidence;
        let get = |k: &str| -> Option<&JsonValue> {
            evidence.iter().find(|(key, _)| key == k).map(|(_, v)| v)
        };
        if matches!(get("applicable"), Some(JsonValue::Bool(false))) {
            parts.push("使用进度不适用".to_string());
        } else if truthy_opt(get("disclosure_required")) {
            parts.push(format!(
                "使用进度 {} 低于门槛 {}（须披露）",
                str_or_none(get("ratio")),
                str_or_none(get("threshold"))
            ));
        } else {
            parts.push(format!("使用进度 {}（达门槛）", str_or_none(get("ratio"))));
        }
    }
    let message = parts.join("；");
    let anchor = anchor_fee(basis, CLAUSE_SUMMARY)?;
    if !fails.is_empty() {
        let ids: Vec<String> = fails.iter().take(5).map(|f| f.rule_id.clone()).collect();
        let msg = format!(
            "检出阻断 {} 条：{}（{}）",
            fails.len(),
            ids.join("、"),
            message
        );
        Ok(
            Finding::new(RULE_SUMMARY, FAIL, msg, Some(anchor)).evidence_entries(vec![
                ("blocking".to_string(), JsonValue::Int(fails.len() as i64)),
                ("total".to_string(), JsonValue::Int(findings.len() as i64)),
            ]),
        )
    } else {
        Ok(Finding::new(
            RULE_SUMMARY,
            PASS,
            format!("无阻断；{}", message),
            Some(anchor),
        )
        .evidence_entries(vec![
            ("blocking".to_string(), JsonValue::Int(0)),
            ("total".to_string(), JsonValue::Int(findings.len() as i64)),
        ]))
    }
}

fn str_or_none(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(JsonValue::Null) => "None".to_string(),
        Some(x) => py_str(x),
    }
}

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(verr("输入必须是 JSON 对象"));
    }
    let unknown: Vec<String> = sorted_keys(subject)
        .into_iter()
        .filter(|k| !ALLOWED_KEYS.contains(&k.as_str()))
        .collect();
    if !unknown.is_empty() {
        return Err(verr(format!("输入含未知字段：{}", unknown.join(", "))));
    }
    let case_id_ok = match subject.get("case_id") {
        Some(v) if v.truthy() => !py_strip(&py_str(v)).is_empty(),
        _ => false,
    };
    if !case_id_ok {
        return Err(verr("输入缺少 case_id（一次判定运行的稳定标识）"));
    }
    if subject
        .get("profile")
        .map_or(true, |v| v.as_object().is_none())
    {
        return Err(verr("输入缺少 profile（企业档案对象）"));
    }
    match subject.get("ledger") {
        None | Some(JsonValue::Null) => {}
        Some(JsonValue::Array(_)) => {}
        Some(_) => return Err(verr("ledger 必须是数组")),
    }
    match subject.get("progress") {
        None | Some(JsonValue::Null) => {}
        Some(v) if v.as_object().is_some() => {}
        Some(_) => return Err(verr("progress 必须是对象 {used, accrued?, threshold_id?}")),
    }
    match subject.get("compare") {
        None | Some(JsonValue::Null) => {}
        Some(JsonValue::Bool(_)) => {}
        Some(v) if v.as_object().is_some() => {}
        Some(_) => return Err(verr("compare 必须是布尔值或 {from_year, to_year}")),
    }
    Ok(())
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据基准日 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    validate_subject(subject)?;
    let ctx = Context::load().map_err(|e| verr(format!("规则包不可用：{}", e)))?;
    let profile = subject.get("profile").unwrap();
    let case = build_case(profile).map_err(|e| verr(format!("企业档案不可用：{}", e)))?;
    let calc = compute_calc(&ctx, &case).map_err(|e| verr(format!("计提不可用：{}", e)))?;
    let mut findings: Vec<Finding> = vec![rules_finding(&ctx, basis)?];
    let version = calc
        .coordinate
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !calc.gate.ok {
        findings.push(gate_finding("calc", &calc.gate, basis)?);
        findings.push(summary_finding(&findings, basis)?);
        return to_records(findings);
    }
    if !calc.inputs_required.is_empty() {
        let clause = calc
            .basis
            .as_ref()
            .map(|b| b.clause.clone())
            .unwrap_or_else(String::new);
        return Err(verr(format!(
            "档案缺少依据选择所需属性，无法判定：{}（条款 {}）",
            calc.inputs_required.join(", "),
            clause
        )));
    }
    findings.extend(calc_findings(&calc, &version, basis)?);

    let ledger_opt = subject.get("ledger").filter(|v| !v.is_null());
    if let Some(ledger) = ledger_opt {
        let items = build_ledger(ledger).map_err(|e| verr(format!("支出核查不可用：{}", e)))?;
        let outcome = check_spending(&ctx, &case, &items)
            .map_err(|e| verr(format!("支出核查不可用：{}", e)))?;
        findings.extend(spending_findings(&outcome, &version, basis)?);
    }

    let progress_opt = subject.get("progress").filter(|v| !v.is_null());
    if let Some(progress_spec) = progress_opt {
        let used_v = progress_spec.get("used");
        let used_missing = match used_v {
            None | Some(JsonValue::Null) => true,
            Some(JsonValue::Str(s)) => s.is_empty(),
            _ => false,
        };
        if used_missing {
            return Err(verr("progress.used 必填"));
        }
        let accrued_v = progress_spec.get("accrued");
        let accrued_missing = match accrued_v {
            None | Some(JsonValue::Null) => true,
            Some(JsonValue::Str(s)) => s.is_empty(),
            _ => false,
        };
        let parse_and_run = || -> Result<ProgressOutcome, String> {
            let used = dec_of(used_v.unwrap())?;
            let accrued = if accrued_missing {
                calc.result.as_ref().expect("result").amount.clone()
            } else {
                dec_of(accrued_v.unwrap())?
            };
            let threshold_id = match progress_spec.get("threshold_id").filter(|v| v.truthy()) {
                Some(v) => py_str(v),
                None => "default".to_string(),
            };
            progress_for(&ctx, &case, accrued, used, &threshold_id)
        };
        let outcome = parse_and_run().map_err(|e| verr(format!("使用进度判定不可用：{}", e)))?;
        findings.push(progress_findings(&outcome, &version, basis)?);
    }

    if let Some(compare) = subject.get("compare").filter(|v| v.truthy()) {
        let (from_year, to_year) = if compare.as_object().is_some() {
            let fy_v = compare.get("from_year").filter(|v| v.truthy());
            let ty_v = compare.get("to_year").filter(|v| v.truthy());
            let fy = match fy_v {
                Some(v) => py_int_opt(Some(v)).ok_or_else(|| {
                    verr(format!(
                        "invalid literal for int() with base 10: {}",
                        py_repr_str(&py_str(v))
                    ))
                })?,
                None => 2020,
            };
            let ty = match ty_v {
                Some(v) => py_int_opt(Some(v)).ok_or_else(|| {
                    verr(format!(
                        "invalid literal for int() with base 10: {}",
                        py_repr_str(&py_str(v))
                    ))
                })?,
                None => 2024,
            };
            (fy, ty)
        } else {
            (2020, 2024)
        };
        let diff_report = diff_for(&ctx, from_year, to_year)
            .map_err(|e| verr(format!("双版本对照不可用：{}", e)))?;
        if let Some(report) = diff_report {
            findings.push(diff_finding(&report, basis)?);
        }
    }

    findings.push(summary_finding(&findings, basis)?);
    to_records(findings)
}
