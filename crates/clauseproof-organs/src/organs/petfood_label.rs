//! Organ `petfood-label` — 1:1 port of legacy `src/clauseproof/packs/petfood-label/`.
//! Decimal-exact five-state judgment over embedded frozen ruleset JSON.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;

const RULESET_VERSION: &str = "2026.1";
const LABEL_FIELDS: &[&str] = &[
    "product_name",
    "category",
    "life_stage",
    "ingredients",
    "additives",
    "net_content",
    "producer",
    "product_dates",
];
const DIMENSIONS: &[&str] = &["label", "nutrition", "claim"];
const DIMENSION_LABEL: &[(&str, &str)] = &[
    ("label", "标签标示"),
    ("nutrition", "理化指标"),
    ("claim", "宣称支撑"),
];

/// Minimal CPython `decimal.Decimal` replica for the operations used here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dec {
    mant: i128,
    exp: i32,
}

impl Dec {
    fn parse(s: &str) -> Option<Dec> {
        let s = s.trim();
        let (neg, s) = match s.as_bytes().first() {
            Some(b'-') => (true, &s[1..]),
            Some(b'+') => (false, &s[1..]),
            _ => (false, s),
        };
        let (mant, exp) = match s.split_once(['e', 'E']) {
            Some((body, e)) => (body, e.parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (int_part, frac_part) = match mant.split_once('.') {
            Some((a, b)) => (a, b),
            None => (mant, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            return None;
        }
        if !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let digits = format!("{}{}", int_part, frac_part);
        let mut m: i128 = digits.parse().ok()?;
        if neg {
            m = -m;
        }
        Some(Dec {
            mant: m,
            exp: exp - frac_part.len() as i32,
        })
    }
    fn zero() -> Dec {
        Dec { mant: 0, exp: 0 }
    }
    fn hundred() -> Dec {
        Dec { mant: 100, exp: 0 }
    }
    fn cmp_dec(&self, o: &Dec) -> Ordering {
        let e = self.exp.min(o.exp);
        let a = self
            .mant
            .checked_mul(10i128.pow((self.exp - e) as u32))
            .unwrap_or(self.mant);
        let b = o
            .mant
            .checked_mul(10i128.pow((o.exp - e) as u32))
            .unwrap_or(o.mant);
        a.cmp(&b)
    }
    fn sub(&self, o: &Dec) -> Dec {
        let e = self.exp.min(o.exp);
        let a = self.mant * 10i128.pow((self.exp - e) as u32);
        let b = o.mant * 10i128.pow((o.exp - e) as u32);
        Dec {
            mant: a - b,
            exp: e,
        }
    }
    fn div(&self, o: &Dec) -> Dec {
        if o.mant == 0 || self.mant == 0 {
            return Dec::zero();
        }
        // Python Decimal default context: 28 significant digits, ROUND_HALF_EVEN.
        let precision = 28i32;
        let mut shift =
            precision - digits_count(self.mant.abs()) as i32 + digits_count(o.mant.abs()) as i32;
        loop {
            if shift < 0 {
                shift = 0;
                break;
            }
            let Some(num) = self.mant.checked_mul(10i128.pow(shift as u32)) else {
                shift -= 1;
                continue;
            };
            let d = digits_count(num.abs() / o.mant.abs());
            if d < precision as usize {
                shift += 1;
            } else if d > precision as usize {
                shift -= 1;
            } else {
                break;
            }
        }
        let num = self.mant * 10i128.pow(shift as u32);
        let den = o.mant;
        let neg = (num < 0) ^ (den < 0);
        let an = num.abs();
        let bn = den.abs();
        let mut q = an / bn;
        let rem = an % bn;
        if rem * 2 > bn || (rem * 2 == bn && q % 2 != 0) {
            q += 1;
        }
        let mut exp = self.exp - o.exp - shift;
        if digits_count(q) > precision as usize {
            q /= 10;
            exp += 1;
        }
        while q % 10 == 0 && q != 0 {
            q /= 10;
            exp += 1;
        }
        let mut m = q;
        if neg {
            m = -m;
        }
        Dec { mant: m, exp }
    }
    fn fmt_py(&self) -> String {
        let neg = self.mant < 0;
        let digits = self.mant.abs().to_string();
        let exp = self.exp;
        let adjusted = digits.len() as i32 - 1 + exp;
        let out = if exp <= 0 && adjusted >= -6 {
            if exp == 0 {
                digits.clone()
            } else {
                let point = digits.len() as i32 + exp;
                if point <= 0 {
                    format!("0.{}{}", "0".repeat((-point) as usize), digits)
                } else {
                    format!(
                        "{}.{}",
                        &digits[..point as usize],
                        &digits[point as usize..]
                    )
                }
            }
        } else {
            let e_sign = if exp >= 0 { '+' } else { '-' };
            if digits.len() == 1 {
                format!("{}E{}{}", digits, e_sign, exp.abs())
            } else {
                format!("{}.{}E{}{}", &digits[..1], &digits[1..], e_sign, exp.abs())
            }
        };
        if neg {
            format!("-{}", out)
        } else {
            out
        }
    }
}
fn digits_count(n: i128) -> usize {
    n.abs().to_string().len()
}

#[derive(Clone)]
struct Rule {
    rule_id: String,
    dimension: String,
    kind: String,
    target: String,
    effect: String,
    op: Option<String>,
    value: Option<String>,
    unit: Option<String>,
    basis: String,
    applies_if_cat: Vec<String>,
    applies_if_stage: Vec<String>,
    required_support: Vec<String>,
    status: String,
    clause_id: String,
}

fn rules() -> &'static Vec<Rule> {
    static RULES: std::sync::OnceLock<Vec<Rule>> = std::sync::OnceLock::new();
    RULES.get_or_init(|| {
        let mut out = Vec::new();
        for dim in DIMENSIONS {
            let doc = data::json_static("petfood-label", &format!("ruleset-{}.json", dim));
            for r in doc
                .get("rules")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let get = |k: &str| -> String {
                    r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
                };
                let opt = |k: &str| -> Option<String> {
                    r.get(k).and_then(|v| v.as_str()).map(|s| s.to_string())
                };
                let str_arr = |k: &str| -> Vec<String> {
                    r.get(k)
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().map(py_str).collect())
                        .unwrap_or_default()
                };
                let (cat, stage) = match r.get("applies_if") {
                    Some(m) => (str_arr_in(m, "category"), str_arr_in(m, "life_stage")),
                    None => (Vec::new(), Vec::new()),
                };
                let anchor = r.get("anchor");
                let clause_id = match *dim {
                    "claim" | "label" => {
                        let clause_cn = anchor
                            .and_then(|a| a.get("clause"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let clauses = data::json_static("petfood-label", "clauses.json");
                        clauses
                            .get("clauses")
                            .and_then(|v| v.as_array())
                            .and_then(|arr| {
                                arr.iter().find(|c| {
                                    c.get("path")
                                        .and_then(|p| p.as_str())
                                        .map(|p| p.ends_with(&format!("/{}", clause_cn)))
                                        .unwrap_or(false)
                                })
                            })
                            .and_then(|c| c.get("clause_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string()
                    }
                    _ => {
                        let doc_id = anchor
                            .and_then(|a| a.get("doc_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let row = anchor
                            .and_then(|a| a.get("table_row"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0);
                        if doc_id.contains("31217") {
                            format!("gbt312172014:t1:r{}", row)
                        } else {
                            format!("gbt312162014:t1:r{}", row)
                        }
                    }
                };
                out.push(Rule {
                    rule_id: get("rule_id"),
                    dimension: get("dimension"),
                    kind: get("kind"),
                    target: get("target"),
                    effect: get("effect"),
                    op: opt("op"),
                    value: opt("value"),
                    unit: opt("unit"),
                    basis: get("basis"),
                    applies_if_cat: cat,
                    applies_if_stage: stage,
                    required_support: str_arr("required_support"),
                    status: get("status"),
                    clause_id,
                });
            }
        }
        out
    })
}
fn str_arr_in(m: &JsonValue, k: &str) -> Vec<String> {
    m.get(k)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(py_str).collect())
        .unwrap_or_default()
}

struct Card {
    category: Option<String>,
    life_stage: Option<String>,
    fields: Vec<(String, String)>,
    guaranteed: Vec<(String, Dec, Option<String>)>,
    claims: Vec<String>,
}
impl Card {
    fn provided(&self, name: &str) -> bool {
        match name {
            "category" => self
                .category
                .as_ref()
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            "life_stage" => self
                .life_stage
                .as_ref()
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            _ => self.fields.iter().any(|(k, v)| k == name && !v.is_empty()),
        }
    }
    fn field(&self, name: &str) -> Option<String> {
        match name {
            "category" => self.category.clone(),
            "life_stage" => self.life_stage.clone(),
            _ => self
                .fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone()),
        }
    }
    fn guaranteed_value(&self, name: &str) -> Option<Dec> {
        self.guaranteed
            .iter()
            .find(|(k, _, _)| k == name)
            .map(|(_, d, _)| *d)
    }
}

fn card_from_subject(data: &JsonValue) -> Result<Card, OrganError> {
    if data.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "标签档案必须是 JSON 对象，得到 {}",
            data.type_name()
        )));
    }
    let opt_str = |k: &str, msg: &str| -> Result<Option<String>, OrganError> {
        match data.get(k) {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::Str(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
            _ => Err(OrganError::value_error(msg)),
        }
    };
    let category = opt_str("category", "category 必须是非空字符串或 null")?;
    let life_stage = opt_str("life_stage", "life_stage 必须是非空字符串或 null")?;
    let mut fields = Vec::new();
    if let Some(rf) = data.get("fields") {
        if rf.is_null() {
        } else {
            let Some(obj) = rf.as_object() else {
                return Err(OrganError::value_error("fields 必须是对象（字段名 → 值）"));
            };
            for (k, v) in obj {
                if !LABEL_FIELDS.contains(&k.as_str()) {
                    return Err(OrganError::value_error(format!(
                        "fields 含未知字段：{}（合法：{}）",
                        py_repr_str(k),
                        LABEL_FIELDS.join("、")
                    )));
                }
                let Some(s) = v.as_str() else {
                    return Err(OrganError::value_error(format!(
                        "fields[{}] 必须是非空字符串",
                        k
                    )));
                };
                if s.trim().is_empty() {
                    return Err(OrganError::value_error(format!(
                        "fields[{}] 必须是非空字符串",
                        k
                    )));
                }
                fields.push((k.clone(), s.to_string()));
            }
        }
    }
    let mut guaranteed = Vec::new();
    if let Some(rg) = data.get("guaranteed") {
        if rg.is_null() {
        } else {
            let Some(obj) = rg.as_object() else {
                return Err(OrganError::value_error(
                    "guaranteed 必须是对象（指标 → {value, unit}）",
                ));
            };
            for (k, entry) in obj {
                let (val, unit) = if entry.as_object().is_some() {
                    (
                        entry.get("value").cloned().unwrap_or(JsonValue::Null),
                        entry.get("unit").cloned().unwrap_or(JsonValue::Null),
                    )
                } else {
                    (entry.clone(), JsonValue::Null)
                };
                if matches!(val, JsonValue::Bool(_))
                    || !matches!(
                        val,
                        JsonValue::Int(_)
                            | JsonValue::BigInt(_)
                            | JsonValue::Float(_)
                            | JsonValue::Str(_)
                    )
                {
                    return Err(OrganError::value_error(format!(
                        "guaranteed[{}].value 必须是数值或数值字符串",
                        k
                    )));
                }
                let vs = py_str(&val);
                let Some(d) = Dec::parse(&vs) else {
                    return Err(OrganError::value_error(format!(
                        "guaranteed[{}].value 无法解析为数值：{}",
                        k,
                        val.py_repr()
                    )));
                };
                let unit_s = match unit {
                    JsonValue::Null => None,
                    JsonValue::Str(s) => Some(s),
                    _ => {
                        return Err(OrganError::value_error(format!(
                            "guaranteed[{}].unit 必须是字符串",
                            k
                        )))
                    }
                };
                guaranteed.push((k.clone(), d, unit_s));
            }
        }
    }
    let mut claims = Vec::new();
    if let Some(rc) = data.get("claims") {
        if !rc.is_null() {
            let Some(arr) = rc.as_array() else {
                return Err(OrganError::value_error("claims 必须是非空字符串数组"));
            };
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(OrganError::value_error("claims 必须是非空字符串数组"));
                };
                if s.trim().is_empty() {
                    return Err(OrganError::value_error("claims 必须是非空字符串数组"));
                }
                claims.push(s.to_string());
            }
        }
    }
    Ok(Card {
        category,
        life_stage,
        fields,
        guaranteed,
        claims,
    })
}

struct RawFinding {
    rule: Rule,
    verdict: &'static str,
    note: String,
    observed: String,
    expected: String,
}

fn to_dry_matter(observed: Dec, card: &Card) -> Option<Dec> {
    let m = card.guaranteed_value("水分")?;
    if m.cmp_dec(&Dec::zero()) != Ordering::Greater || m.cmp_dec(&Dec::hundred()) != Ordering::Less
    {
        return None;
    }
    let denom = Dec::hundred().sub(&m).div(&Dec::hundred());
    Some(observed.div(&denom))
}

fn compare(op: &str, a: Dec, b: Dec) -> bool {
    match op {
        ">=" => a.cmp_dec(&b) != Ordering::Less,
        "<=" => a.cmp_dec(&b) != Ordering::Greater,
        ">" => a.cmp_dec(&b) == Ordering::Greater,
        "<" => a.cmp_dec(&b) == Ordering::Less,
        "==" => a.cmp_dec(&b) == Ordering::Equal,
        _ => false,
    }
}

fn judge_rule(rule: &Rule, card: &Card) -> RawFinding {
    match rule.kind.as_str() {
        "presence" => {
            if !LABEL_FIELDS.contains(&rule.target.as_str())
                && rule.target != "category"
                && rule.target != "life_stage"
            {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "unknown",
                    note: format!(
                        "规则目标不在标签档案字段集内：{}",
                        py_repr_str(&rule.target)
                    ),
                    observed: "-".into(),
                    expected: "已标示".into(),
                };
            }
            if card.provided(&rule.target) {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "compliant",
                    note: String::new(),
                    observed: card.field(&rule.target).unwrap_or_default(),
                    expected: "已标示".into(),
                };
            }
            if rule.effect == "conditional" {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "unknown",
                    note: "not_found".into(),
                    observed: "未提供(not_found)".into(),
                    expected: "条件触发，需人工确认".into(),
                };
            }
            RawFinding {
                rule: rule.clone(),
                verdict: "noncompliant",
                note: "not_found".into(),
                observed: "未提供(not_found)".into(),
                expected: "应当标示".into(),
            }
        }
        "threshold" => {
            let observed = card.guaranteed_value(&rule.target);
            let mut expected = format!(
                "{} {}",
                rule.op.as_deref().unwrap_or(""),
                rule.value.as_deref().unwrap_or("")
            );
            if let Some(u) = &rule.unit {
                expected = format!("{} {}", expected, u);
            }
            let Some(ob) = observed else {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "not_provided",
                    note: "not_found".into(),
                    observed: "未提供".into(),
                    expected,
                };
            };
            let mut compare_value = ob;
            let mut note = String::new();
            if rule.basis == "dry_matter" {
                let Some(conv) = to_dry_matter(ob, card) else {
                    return RawFinding {
                        rule: rule.clone(),
                        verdict: "unknown",
                        note: "basis_undetermined".into(),
                        observed: ob.fmt_py(),
                        expected,
                    };
                };
                compare_value = conv;
                let moisture = card.guaranteed_value("水分").unwrap();
                note = format!(
                    "标示值 {} 换算为干基 {}（水分 {}%）",
                    ob.fmt_py(),
                    conv.fmt_py(),
                    moisture.fmt_py()
                );
            }
            let limit = Dec::parse(rule.value.as_deref().unwrap_or("")).unwrap_or(Dec::zero());
            let ok = compare(rule.op.as_deref().unwrap_or(""), compare_value, limit);
            RawFinding {
                rule: rule.clone(),
                verdict: if ok { "compliant" } else { "noncompliant" },
                note,
                observed: ob.fmt_py(),
                expected,
            }
        }
        "claim_support" => {
            if !card.claims.contains(&rule.target) {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "skipped",
                    note: String::new(),
                    observed: "未宣称".into(),
                    expected: "未宣称时不适用".into(),
                };
            }
            let missing: Vec<&str> = rule
                .required_support
                .iter()
                .map(|s| s.as_str())
                .filter(|n| !card.provided(n))
                .collect();
            let expected = "需齐备：".to_string() + &rule.required_support.join("、");
            if !missing.is_empty() {
                return RawFinding {
                    rule: rule.clone(),
                    verdict: "noncompliant",
                    note: "缺少：".to_string() + &missing.join("、"),
                    observed: "已宣称但支撑信息不齐备".into(),
                    expected,
                };
            }
            RawFinding {
                rule: rule.clone(),
                verdict: "compliant",
                note: String::new(),
                observed: "已宣称且支撑信息齐备".into(),
                expected,
            }
        }
        _ => unreachable!("frozen kind"),
    }
}

fn applies_to(rule: &Rule, card: &Card) -> bool {
    if !rule.applies_if_cat.is_empty() {
        let Some(c) = &card.category else {
            return false;
        };
        if !rule.applies_if_cat.contains(c) {
            return false;
        }
    }
    if !rule.applies_if_stage.is_empty() {
        let Some(s) = &card.life_stage else {
            return false;
        };
        if !rule.applies_if_stage.contains(s) {
            return false;
        }
    }
    true
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    let card = card_from_subject(subject)?;
    if basis.version() != RULESET_VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包 {} 核对，条文库实为 {}",
            RULESET_VERSION,
            basis.version()
        )));
    }
    let all = rules();
    let mut findings = Vec::new();
    let mut assessed = [false; 3];
    for dim in DIMENSIONS {
        for rule in all
            .iter()
            .filter(|r| r.status == "verified" && r.dimension == *dim && applies_to(r, &card))
        {
            let di = DIMENSIONS.iter().position(|d| d == dim).unwrap();
            assessed[di] = true;
            let raw = judge_rule(rule, &card);
            let anchor = basis.anchor(&rule.clause_id)?;
            let verdict = match raw.verdict {
                "compliant" => PASS,
                "noncompliant" => FAIL,
                _ => NOT_APPLICABLE,
            };
            let message = if raw.verdict == "compliant" || raw.verdict == "noncompliant" {
                if raw.note.is_empty() {
                    if raw.verdict == "compliant" {
                        "符合要求".into()
                    } else {
                        "不符合要求".into()
                    }
                } else {
                    raw.note
                }
            } else {
                format!(
                    "未判定（{}）：观测={}；要求={}",
                    raw.verdict, raw.observed, raw.expected
                )
            };
            let mut ev: Vec<(String, JsonValue)> = vec![
                ("dimension".into(), JsonValue::str(rule.dimension.clone())),
                ("kind".into(), JsonValue::str(rule.kind.clone())),
                ("target".into(), JsonValue::str(rule.target.clone())),
                ("effect".into(), JsonValue::str(rule.effect.clone())),
                ("source_verdict".into(), JsonValue::str(raw.verdict)),
                ("observed".into(), JsonValue::str(raw.observed)),
                ("expected".into(), JsonValue::str(raw.expected)),
            ];
            if rule.kind == "threshold" {
                ev.push(("basis".into(), JsonValue::str(rule.basis.clone())));
                ev.push((
                    "op".into(),
                    rule.op
                        .clone()
                        .map(JsonValue::str)
                        .unwrap_or(JsonValue::Null),
                ));
                ev.push((
                    "limit".into(),
                    rule.value
                        .clone()
                        .map(JsonValue::str)
                        .unwrap_or(JsonValue::Null),
                ));
            }
            findings.push(
                Finding::new(rule.rule_id.clone(), verdict, message, Some(anchor))
                    .evidence_entries(ev),
            );
        }
    }
    for (i, dim) in DIMENSIONS.iter().enumerate() {
        if !assessed[i] {
            let label = DIMENSION_LABEL
                .iter()
                .find(|(k, _)| k == dim)
                .map(|(_, v)| *v)
                .unwrap_or(dim);
            findings.push(
                Finding::new(
                    format!("dimension.{}", dim),
                    NOT_APPLICABLE,
                    format!(
                        "{}维度未评估：本档案没有一条适用的生效规则（不输出合规）",
                        label
                    ),
                    None,
                )
                .evidence("dimension", JsonValue::str(*dim))
                .evidence("assessed", JsonValue::Bool(false)),
            );
        }
    }
    let pending: Vec<String> = all
        .iter()
        .filter(|r| r.status != "verified")
        .map(|r| r.rule_id.clone())
        .collect();
    if !pending.is_empty() {
        findings.push(
            Finding::new(
                "ruleset.pending",
                NOT_APPLICABLE,
                format!(
                    "{} 条待核对（status=pending）条目未进入判定路径：{}",
                    pending.len(),
                    pending.join("、")
                ),
                None,
            )
            .evidence("pending_rules", JsonValue::Int(pending.len() as i64))
            .evidence(
                "rule_ids",
                JsonValue::Array(pending.iter().map(|s| JsonValue::str(s.clone())).collect()),
            ),
        );
    }
    to_records(findings)
}
