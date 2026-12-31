//! Organ `food-label` — 1:1 port of legacy `src/clauseproof/packs/food-label/`.
//! JSON-driven dual-ruleset engine (11 check types + numeric recomputation).

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::py_round;
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use regex::Regex;
use std::collections::BTreeSet;

const PARAMS_VERSION: &str = "2026-10-04";
const LEVEL_PASS: &str = "合规";
const LEVEL_FAIL: &str = "不合规";
const LEVEL_MANUAL: &str = "待人工确认";
const CANONICAL_DATE_PATTERN: &str = r"\d{4}年\d{2}月\d{2}日";
const AVAILABLE_RULESETS: &[&str] = &["gb7718-2011", "gb7718-2025"];
const CLAUSE_DUAL_RULESETS: &str = "contract:dual-rulesets";
const CLAUSE_THREE_LEVELS: &str = "contract:three-levels";
const CLAUSE_STATS: &str = "contract:stats";
const CLAUSE_NRV: &str = "numeric:nrv";
const CLAUSE_ENERGY: &str = "numeric:energy";
const CLAUSE_CLAIM_THRESHOLD: &str = "numeric:claim-threshold";
const CLAUSE_DATE_LOGIC: &str = "numeric:date-logic";
const CLAUSE_NUTRITION_ROWS: &str = "numeric:nutrition-rows";
const CLAUSE_ALLERGEN: &str = "numeric:allergen";

fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn num(v: &JsonValue) -> Option<f64> {
    v.as_f64()
}
fn truthy(v: Option<&JsonValue>) -> bool {
    v.map(|x| x.truthy()).unwrap_or(false)
}
fn py_bool(b: bool) -> JsonValue {
    JsonValue::Bool(b)
}

fn clause_of(ruleset: &JsonValue, rule_id: &str) -> &'static str {
    let ct = ruleset
        .get("rules")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|r| get_s(r, "id") == rule_id))
        .map(|r| get_s(r, "check_type"))
        .unwrap_or("");
    match ct {
        "nrv_recalc" => CLAUSE_NRV,
        "energy_consistency" => CLAUSE_ENERGY,
        "claim_threshold" => CLAUSE_CLAIM_THRESHOLD,
        "date_logic" => CLAUSE_DATE_LOGIC,
        "nutrition_rows" => CLAUSE_NUTRITION_ROWS,
        "allergen_notice" => CLAUSE_ALLERGEN,
        _ => CLAUSE_THREE_LEVELS,
    }
}

fn card_text(card: &JsonValue) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(fields) = card.get("fields").and_then(|v| v.as_object()) {
        for (_, f) in fields {
            if f.as_object().is_some() {
                parts.push(s(f.get("value").unwrap_or(&JsonValue::Null)));
                if let Some(ev) = f.get("evidence") {
                    if ev.as_object().is_some() {
                        parts.push(s(ev.get("quote").unwrap_or(&JsonValue::Null)));
                    }
                }
            }
        }
    }
    for key in ["ingredients", "claims"] {
        if let Some(arr) = card.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                parts.push(s(item));
            }
        }
    }
    if let Some(arr) = card.get("nutrition_table").and_then(|v| v.as_array()) {
        for row in arr {
            parts.push(s(row));
        }
    }
    parts.join("\n")
}

fn gate_matches(only_if: Option<&JsonValue>, card: &JsonValue) -> bool {
    let Some(oi) = only_if else { return true };
    if !oi.truthy() {
        return true;
    }
    let keywords: Vec<String> = match oi {
        JsonValue::Str(k) => vec![k.clone()],
        JsonValue::Array(arr) => arr.iter().map(s).collect(),
        other => vec![s(other)],
    };
    let text = card_text(card);
    keywords.iter().any(|k| text.contains(k.as_str()))
}

fn field<'a>(card: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    card.get("fields")?.get(key)
}

fn finding(
    rule: &JsonValue,
    ruleset_id: &str,
    level: &str,
    message: String,
    evidence: Option<&JsonValue>,
    advice: Option<String>,
) -> JsonValue {
    JsonValue::obj(vec![
        ("rule_id", JsonValue::str(get_s(rule, "id"))),
        ("level", JsonValue::str(level)),
        ("message", JsonValue::str(message)),
        ("ruleset_id", JsonValue::str(ruleset_id)),
        (
            "basis",
            rule.get("basis")
                .cloned()
                .unwrap_or_else(|| JsonValue::Object(vec![])),
        ),
        ("evidence", evidence.cloned().unwrap_or(JsonValue::Null)),
        (
            "advice",
            JsonValue::str(advice.unwrap_or_else(|| get_s(rule, "advice").to_string())),
        ),
        ("flagged_pending_basis", JsonValue::Bool(false)),
    ])
}

fn manual_present_unparsed(
    card: &JsonValue,
    rule: &JsonValue,
    ruleset_id: &str,
) -> Option<JsonValue> {
    let param = get_s(rule, "param");
    if card
        .get("unresolved_detail")
        .and_then(|v| v.get(param))
        .and_then(|v| v.as_str())
        != Some("present_unparsed")
    {
        return None;
    }
    Some(finding(rule, ruleset_id, LEVEL_MANUAL,
        format!("『{}』的标示行存在但未能解析出结构化值，转待人工确认（可启用 LLM 兜底自动抽取后重查）。", get_s(rule, "name")),
        None, Some(get_s(rule, "advice").to_string())))
}

fn month_days(year: i64, month: i64) -> i64 {
    const MD: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if month == 2 && ((year % 4 == 0 && year % 100 != 0) || year % 400 == 0) {
        29
    } else {
        MD[(month - 1) as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Date {
    year: i64,
    month: i64,
    day: i64,
}
impl Date {
    fn from_iso(text: &str) -> Option<Date> {
        let parts: Vec<&str> = text.split('-').collect();
        if parts.len() != 3
            || !parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        let y: i64 = parts[0].parse().ok()?;
        let m: i64 = parts[1].parse().ok()?;
        let d: i64 = parts[2].parse().ok()?;
        if !(1..=12).contains(&m) || d < 1 || d > month_days(y, m) {
            return None;
        }
        Some(Date {
            year: y,
            month: m,
            day: d,
        })
    }
    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    fn plus_days(mut self, days: i64) -> Date {
        for _ in 0..days {
            if self.day < month_days(self.year, self.month) {
                self.day += 1;
            } else if self.month < 12 {
                self.month += 1;
                self.day = 1;
            } else {
                self.year += 1;
                self.month = 1;
                self.day = 1;
            }
        }
        self
    }
    fn plus_months(self, months: i64) -> Date {
        let total = self.month - 1 + months;
        let year = self.year + total.div_euclid(12);
        let month = total.rem_euclid(12) + 1;
        Date {
            year,
            month,
            day: self.day.min(month_days(year, month)),
        }
    }
}

fn recompute_nrv_percent(
    reference: &JsonValue,
    name: &str,
    amount: f64,
    unit: &str,
) -> Option<i64> {
    let entry = reference.get("nrv")?.get(name)?;
    if get_s(entry, "unit") != unit {
        return None;
    }
    let base = num(entry.get("value")?)?;
    Some(py_round(amount / base * 100.0, 0) as i64)
}

fn check_nrv_rows(reference: &JsonValue, card: &JsonValue) -> Vec<JsonValue> {
    let mut out = Vec::new();
    let Some(rows) = card.get("nutrition_table").and_then(|v| v.as_array()) else {
        return out;
    };
    for row in rows {
        let shown = row.get("nrv_percent");
        if shown.is_none() || truthy(row.get("per_serving")) {
            continue;
        }
        let Some(amount) = num(row.get("amount").unwrap_or(&JsonValue::Null)) else {
            continue;
        };
        if amount < 0.0 {
            continue;
        }
        let Some(recomputed) =
            recompute_nrv_percent(reference, get_s(row, "name"), amount, get_s(row, "unit"))
        else {
            continue;
        };
        let diff = num(shown.unwrap()).unwrap_or(0.0) - recomputed as f64;
        if diff.abs() > 1.0 {
            out.push(JsonValue::obj(vec![
                ("name", JsonValue::str(get_s(row, "name"))),
                ("shown", shown.cloned().unwrap_or(JsonValue::Null)),
                ("recomputed", JsonValue::Int(recomputed)),
                ("diff", JsonValue::Float(diff)),
                (
                    "evidence",
                    row.get("evidence").cloned().unwrap_or(JsonValue::Null),
                ),
            ]));
        }
    }
    out
}

fn recompute_energy(reference: &JsonValue, p: f64, f: f64, c: f64) -> i64 {
    let fac = reference
        .get("energy_factors_kj_per_g")
        .expect("energy factors");
    let fp = num(fac.get("蛋白质").unwrap()).unwrap_or(17.0);
    let ff = num(fac.get("脂肪").unwrap()).unwrap_or(37.0);
    let fc = num(fac.get("碳水化合物").unwrap()).unwrap_or(17.0);
    py_round(fp * p + ff * f + fc * c, 0) as i64
}

fn row_by_name<'a>(card: &'a JsonValue, name: &str) -> Option<&'a JsonValue> {
    card.get("nutrition_table")?
        .as_array()?
        .iter()
        .find(|r| get_s(r, "name") == name)
}

fn check_energy_consistency(reference: &JsonValue, card: &JsonValue) -> Option<JsonValue> {
    let names = ["能量", "蛋白质", "脂肪", "碳水化合物"];
    let rows: Vec<&JsonValue> = names
        .iter()
        .map(|n| row_by_name(card, n))
        .collect::<Option<Vec<_>>>()?;
    if rows.iter().any(|r| truthy(r.get("per_serving"))) {
        return None;
    }
    if get_s(rows[0], "unit") != "kJ" || rows[1..].iter().any(|r| get_s(r, "unit") != "g") {
        return None;
    }
    let amounts: Vec<f64> = rows
        .iter()
        .map(|r| num(r.get("amount").unwrap_or(&JsonValue::Null)))
        .collect::<Option<Vec<_>>>()?;
    if amounts.iter().any(|a| *a < 0.0) {
        return None;
    }
    let recomputed = recompute_energy(reference, amounts[1], amounts[2], amounts[3]);
    let verdict = if recomputed as f64 > 1.2 * amounts[0] + 1.0 {
        "violation"
    } else {
        "ok"
    };
    Some(JsonValue::obj(vec![
        ("verdict", JsonValue::str(verdict)),
        (
            "shown_energy_kj",
            rows[0].get("amount").cloned().unwrap_or(JsonValue::Null),
        ),
        ("recomputed_energy_kj", JsonValue::Int(recomputed)),
        ("allowed_ratio", JsonValue::Float(1.2)),
        (
            "evidence",
            rows[0].get("evidence").cloned().unwrap_or(JsonValue::Null),
        ),
    ]))
}

fn claim_threshold_checks(reference: &JsonValue, card: &JsonValue) -> Vec<JsonValue> {
    let mut out = Vec::new();
    let Some(claims) = card.get("claims").and_then(|v| v.as_array()) else {
        return out;
    };
    let thresholds = reference
        .get("claim_thresholds")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    for claim in claims {
        let claim_s = s(claim);
        for th in thresholds {
            let contains = get_s(th, "claim_contains");
            if !claim_s.contains(contains) {
                continue;
            }
            let row = row_by_name(card, get_s(th, "nutrient"));
            let mut verdict = "no_row";
            let mut amount = JsonValue::Null;
            let mut evidence = JsonValue::Null;
            if let Some(r) = row {
                evidence = r.get("evidence").cloned().unwrap_or(JsonValue::Null);
                if truthy(r.get("per_serving")) {
                    verdict = "per_serving";
                } else if let Some(a) = num(r.get("amount").unwrap_or(&JsonValue::Null)) {
                    if a >= 0.0 {
                        amount = r.get("amount").cloned().unwrap_or(JsonValue::Null);
                        verdict = if a <= num(th.get("max_per_100").unwrap()).unwrap_or(0.0) {
                            "pass"
                        } else {
                            "fail"
                        };
                    }
                }
            }
            out.push(JsonValue::obj(vec![
                ("claim", JsonValue::str(claim_s.clone())),
                ("claim_contains", JsonValue::str(contains)),
                (
                    "nutrient",
                    th.get("nutrient").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "max_per_100",
                    th.get("max_per_100").cloned().unwrap_or(JsonValue::Null),
                ),
                ("unit", th.get("unit").cloned().unwrap_or(JsonValue::Null)),
                ("amount", amount),
                ("verdict", JsonValue::str(verdict)),
                ("evidence", evidence),
            ]));
        }
    }
    out
}

fn compute_expected_expiry(
    production_iso: &str,
    shelf_value: &JsonValue,
    shelf_unit: &str,
) -> Option<Date> {
    let prod = Date::from_iso(production_iso)?;
    let n = num(shelf_value)
        .map(|v| v as i64)
        .or_else(|| shelf_value.as_i64())?;
    match shelf_unit {
        "个月" => Some(prod.plus_months(n)),
        "天" => Some(prod.plus_days(n)),
        _ => None,
    }
}

fn check_handler(
    card: &JsonValue,
    rule: &JsonValue,
    ruleset_id: &str,
    reference: &JsonValue,
) -> Option<Vec<JsonValue>> {
    let ct = get_s(rule, "check_type");
    let param = get_s(rule, "param");
    let params = rule
        .get("params")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let name = get_s(rule, "name");
    match ct {
        "mandatory_field" => {
            let (present, ev) = if param == "nutrition_table" {
                (truthy(card.get("nutrition_table")), None)
            } else {
                let fld = field(card, param);
                (fld.is_some(), fld.and_then(|f| f.get("evidence")))
            };
            if present {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    format!("已标示（{}）。", name),
                    ev,
                    None,
                )])
            } else if let Some(m) = manual_present_unparsed(card, rule, ruleset_id) {
                Some(vec![m])
            } else {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_FAIL,
                    format!("未检出『{}』对应的标示内容（参数 {}）。", name, param),
                    None,
                    None,
                )])
            }
        }
        "conditional" => {
            let fld = field(card, param);
            if let Some(f) = fld {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    format!("已标示（{}）。", name),
                    f.get("evidence"),
                    None,
                )]);
            }
            if let Some(m) = manual_present_unparsed(card, rule, ruleset_id) {
                return Some(vec![m]);
            }
            let text = card_text(card);
            if let Some(kws) = params.get("manual_if_any").and_then(|v| v.as_array()) {
                for kw in kws {
                    let k = s(kw);
                    if text.contains(&k) {
                        return Some(vec![finding(
                            rule,
                            ruleset_id,
                            LEVEL_MANUAL,
                            format!(
                                "未标示『{}』，且标签含『{}』：豁免与否需人工判定。{}",
                                name,
                                k,
                                get_s(&params, "manual_note")
                            ),
                            None,
                            None,
                        )]);
                    }
                }
            }
            let exempt = params
                .get("exempt_if_any")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.iter().map(s).find(|k| text.contains(k)));
            if let Some(kw) = exempt {
                if truthy(params.get("require_production_date"))
                    && field(card, "production_date").is_none()
                {
                    // fall through
                } else {
                    return Some(vec![finding(
                        rule,
                        ruleset_id,
                        LEVEL_PASS,
                        format!(
                            "未标示『{}』，但标签含『{}』，属标准豁免标示情形。",
                            name, kw
                        ),
                        None,
                        None,
                    )]);
                }
            }
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_FAIL,
                format!(
                    "未检出『{}』对应的标示内容（参数 {}），且不属于可豁免情形。",
                    name, param
                ),
                None,
                None,
            )])
        }
        "format" => {
            let fld = field(card, param)?;
            let ev = fld.get("evidence")?;
            let pattern = get_s(&params, "pattern");
            let pattern = if pattern.is_empty() {
                CANONICAL_DATE_PATTERN
            } else {
                pattern
            };
            let expect_desc = get_s(&params, "expect_desc");
            let expect_desc = if expect_desc.is_empty() {
                "YYYY年MM月DD日"
            } else {
                expect_desc
            };
            let quote = get_s(ev, "quote");
            let re = Regex::new(pattern).expect("frozen format pattern");
            if re
                .find(quote)
                .map(|m| m.start() == 0 && m.end() == quote.len())
                .unwrap_or(false)
            {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    format!("标示格式规范：『{}』。", quote),
                    Some(ev),
                    None,
                )])
            } else {
                let note = get_s(&params, "format_note");
                let note = if note.is_empty() {
                    "应按年月日顺序、月日两位标示"
                } else {
                    note
                };
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_FAIL,
                    format!(
                        "标示格式不规范：『{}』不符合{}形式（{}）。",
                        quote, expect_desc, note
                    ),
                    Some(ev),
                    None,
                )])
            }
        }
        "nrv_recalc" => {
            let rows = card.get("nutrition_table")?.as_array()?;
            if rows.is_empty() {
                return None;
            }
            let mut f: Vec<JsonValue> = Vec::new();
            for row in rows {
                if truthy(row.get("per_serving"))
                    && row.get("nrv_percent").is_some_and(|v| !v.is_null())
                {
                    f.push(finding(
                        rule,
                        ruleset_id,
                        LEVEL_MANUAL,
                        format!(
                            "营养行『{}』按每份标示，NRV% 无法按每100g(mL)复算，转待人工确认。",
                            get_s(row, "name")
                        ),
                        row.get("evidence"),
                        None,
                    ));
                }
            }
            for m in check_nrv_rows(reference, card) {
                f.push(finding(rule, ruleset_id, LEVEL_FAIL,
                    format!("营养行『{}』NRV% 标示 {}%%，按含量复算应为 {}%%（偏差 {:+.0} 个百分点，超修约容差 ±1）。",
                        get_s(&m, "name"), s(m.get("shown").unwrap()), s(m.get("recomputed").unwrap()), num(m.get("diff").unwrap()).unwrap_or(0.0)),
                    m.get("evidence"), None));
            }
            if !f.is_empty() {
                return Some(f);
            }
            let checked = rows
                .iter()
                .filter(|r| r.get("nrv_percent").is_some_and(|v| !v.is_null()))
                .count();
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                format!("营养成分表 {} 行 NRV% 复算一致（修约间隔 1）。", checked),
                None,
                None,
            )])
        }
        "energy_consistency" => {
            let rows = card.get("nutrition_table")?.as_array()?;
            if rows.is_empty() {
                return None;
            }
            let names = ["能量", "蛋白质", "脂肪", "碳水化合物"];
            let found: Vec<Option<&JsonValue>> = names
                .iter()
                .map(|n| rows.iter().find(|r| get_s(r, "name") == *n))
                .collect();
            if found.iter().any(|r| r.is_none()) {
                return None;
            }
            if found.iter().any(|r| truthy(r.unwrap().get("per_serving"))) {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_MANUAL,
                    "营养成分表按每份标示，能量折算一致性无法按每100g(mL)复算，转待人工确认。"
                        .into(),
                    None,
                    None,
                )]);
            }
            let Some(res) = check_energy_consistency(reference, card) else {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_MANUAL,
                    "能量或供能成分含量单位/数值形态无法复算，转待人工确认。".into(),
                    found[0].unwrap().get("evidence"),
                    None,
                )]);
            };
            if get_s(&res, "verdict") == "violation" {
                Some(vec![finding(rule, ruleset_id, LEVEL_FAIL,
                    format!("能量标示 {} kJ，按蛋白质/脂肪/碳水化合物含量折算应为 {} kJ，超出允许误差（实际值 ≤120% 标示值，表2）。",
                        s(res.get("shown_energy_kj").unwrap()), s(res.get("recomputed_energy_kj").unwrap())),
                    found[0].unwrap().get("evidence"), None)])
            } else {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    format!(
                        "能量标示值与折算值一致（折算 {} kJ，系数 17/37/17，2025 §2.3）。",
                        s(res.get("recomputed_energy_kj").unwrap())
                    ),
                    None,
                    None,
                )])
            }
        }
        "ingredient_order" => {
            let fld = field(card, "ingredients")?;
            let items: Vec<String> = card
                .get("ingredients")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(s).collect())
                .unwrap_or_default();
            let pairs = params
                .get("ordered_pairs")
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            for pair in pairs {
                let pair = pair.as_array()?;
                if pair.len() < 2 {
                    continue;
                }
                let before = s(&pair[0]);
                let after = s(&pair[1]);
                if let (Some(ib), Some(ia)) = (
                    items.iter().position(|x| *x == before),
                    items.iter().position(|x| *x == after),
                ) {
                    if ib > ia {
                        return Some(vec![finding(rule, ruleset_id, LEVEL_FAIL,
                            format!("配料『{}』标示在『{}』之前：两者均属加入量 >2% 的主配料（品类配方先验），不符合加入量递减顺序要求。", after, before),
                            fld.get("evidence"), None)]);
                    }
                }
            }
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                "配料表未检出可判定的递减序错误（先验对全部有序或不适用）。".into(),
                fld.get("evidence"),
                None,
            )])
        }
        "claim_threshold" => {
            let claims = card
                .get("claims")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            if claims == 0 {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    "未检出营养声称，无需阈值核验。".into(),
                    None,
                    None,
                )]);
            }
            let checks = claim_threshold_checks(reference, card);
            let mut out = Vec::new();
            for c in &checks {
                let ev = if truthy(c.get("evidence")) {
                    c.get("evidence")
                } else {
                    None
                };
                match get_s(c, "verdict") {
                    "fail" => out.push(finding(rule, ruleset_id, LEVEL_FAIL,
                        format!("声称『{}』不成立：{}含量 {}{}/100g(mL)，超过该声称阈值 ≤{}{}/100g(mL)（表C.1，已核对）。",
                            s(c.get("claim").unwrap()), s(c.get("nutrient").unwrap()), s(c.get("amount").unwrap()), s(c.get("unit").unwrap()), s(c.get("max_per_100").unwrap()), s(c.get("unit").unwrap())),
                        ev, None)),
                    "no_row" | "per_serving" => out.push(finding(rule, ruleset_id, LEVEL_MANUAL,
                        format!("声称『{}』的 {}含量无法从营养成分表复算（{}），转待人工确认。",
                            s(c.get("claim").unwrap()), s(c.get("nutrient").unwrap()),
                            if get_s(c, "verdict") == "no_row" { "缺该行" } else { "按份标示" }),
                        ev, None)),
                    _ => {}
                }
            }
            if !out.is_empty() {
                return Some(out);
            }
            let hit_set: BTreeSet<String> = checks
                .iter()
                .map(|c| s(c.get("claim_contains").unwrap()))
                .collect();
            let hit = hit_set.into_iter().collect::<Vec<_>>().join("、");
            let hit = if hit.is_empty() {
                "无".to_string()
            } else {
                hit
            };
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                format!("声称阈值核验通过（命中阈值项：{}）。", hit),
                None,
                None,
            )])
        }
        "claim_whitelist" => {
            let claims = card.get("claims").and_then(|v| v.as_array())?;
            if claims.is_empty() {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    "未检出声称用语，无需核验。".into(),
                    None,
                    None,
                )]);
            }
            let forbidden = params
                .get("forbidden_terms")
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            let kind = get_s(&params, "term_kind");
            let kind = if kind.is_empty() { "禁用语" } else { kind };
            let mut hits: Vec<String> = Vec::new();
            for claim in claims {
                let cs = s(claim);
                let matched: Vec<String> = forbidden
                    .iter()
                    .map(s)
                    .filter(|t| cs.contains(t.as_str()))
                    .collect();
                if !matched.is_empty() {
                    hits.push(format!("『{}』（命中{}）", cs, matched.join("、")));
                }
            }
            if !hits.is_empty() {
                let fld = field(card, "claims");
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_FAIL,
                    format!("检出{}声称：{}。", kind, hits.join("；")),
                    fld.and_then(|f| f.get("evidence")),
                    None,
                )]);
            }
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                format!(
                    "声称用语核验通过（{} 条声称未命中{}）。",
                    claims.len(),
                    kind
                ),
                None,
                None,
            )])
        }
        "date_logic" => {
            let prod = field(card, "production_date")?;
            let shelf = field(card, "shelf_life")?;
            let expiry = field(card, "expiry_date")?;
            let sv = shelf.get("value");
            let shelf_val = sv.and_then(|v| v.get("value"));
            let shelf_unit = get_s(sv.unwrap_or(&JsonValue::Null), "unit");
            if shelf_val.is_none() || shelf_unit.is_empty() {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_MANUAL,
                    "保质期标示无法解析出『数值+单位』，到期日自洽性转待人工确认。".into(),
                    None,
                    None,
                )]);
            }
            let Some(expected) = compute_expected_expiry(
                &s(prod.get("value").unwrap_or(&JsonValue::Null)),
                shelf_val.unwrap(),
                shelf_unit,
            ) else {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_MANUAL,
                    format!(
                        "保质期单位『{}』暂不支持自动推算，转待人工确认。",
                        shelf_unit
                    ),
                    None,
                    None,
                )]);
            };
            let Some(shown) = Date::from_iso(&s(expiry.get("value").unwrap_or(&JsonValue::Null)))
            else {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_MANUAL,
                    "保质期到期日无法解析为日期，自洽性转待人工确认。".into(),
                    None,
                    None,
                )]);
            };
            let pv = s(prod.get("value").unwrap_or(&JsonValue::Null));
            if shown == expected {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    format!(
                        "到期日自洽：生产日期 {} + 保质期 {}{} = {}。",
                        pv,
                        s(shelf_val.unwrap()),
                        shelf_unit,
                        expected.iso()
                    ),
                    expiry.get("evidence"),
                    None,
                )])
            } else {
                Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_FAIL,
                    format!(
                        "日期逻辑矛盾：标示到期日 {}，按生产日期 {} + 保质期 {}{} 推算应为 {}。",
                        shown.iso(),
                        pv,
                        s(shelf_val.unwrap()),
                        shelf_unit,
                        expected.iso()
                    ),
                    expiry.get("evidence"),
                    None,
                )])
            }
        }
        "nutrition_rows" => {
            let rows = card.get("nutrition_table")?.as_array()?;
            if rows.is_empty() {
                return None;
            }
            let required = params
                .get("required_rows")
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            let present: BTreeSet<String> = rows
                .iter()
                .map(|r| s(r.get("name").unwrap_or(&JsonValue::Null)))
                .collect();
            let mut out = Vec::new();
            for name in required {
                let n = s(name);
                if !present.contains(&n) {
                    let clause = rule
                        .get("basis")
                        .and_then(|b| b.get("clause"))
                        .map(s)
                        .unwrap_or_default();
                    out.push(finding(
                        rule,
                        ruleset_id,
                        LEVEL_FAIL,
                        format!(
                            "营养成分表缺『{}』行：该营养素属强制标示内容（{}）。",
                            n, clause
                        ),
                        None,
                        None,
                    ));
                }
            }
            if !out.is_empty() {
                return Some(out);
            }
            let names: Vec<String> = required.iter().map(s).collect();
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                format!(
                    "强制营养行完整（{} 项：{}）。",
                    required.len(),
                    names.join("、")
                ),
                None,
                None,
            )])
        }
        "allergen_notice" => {
            let fld = field(card, "allergen_notice");
            if let Some(f) = fld {
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_PASS,
                    "已标示致敏物质提示信息（§4.12 / 附录D）。".into(),
                    f.get("evidence"),
                    None,
                )]);
            }
            let keywords = params
                .get("allergen_keywords")
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            let ingredients = card
                .get("ingredients")
                .and_then(|v| v.as_array())
                .unwrap_or(&[]);
            let mut hits: Vec<String> = Vec::new();
            for kw in keywords {
                let k = s(kw);
                if ingredients.iter().any(|ing| s(ing).contains(&k)) {
                    hits.push(k);
                }
            }
            hits.sort();
            hits.dedup();
            if !hits.is_empty() {
                let ing_fld = field(card, "ingredients");
                return Some(vec![finding(
                    rule,
                    ruleset_id,
                    LEVEL_FAIL,
                    format!(
                        "配料含致敏物质（{}，§4.12.1 八类），但未检出致敏物质提示信息。",
                        hits.join("、")
                    ),
                    ing_fld.and_then(|f| f.get("evidence")),
                    None,
                )]);
            }
            Some(vec![finding(
                rule,
                ruleset_id,
                LEVEL_PASS,
                "配料未检出八类致敏物质关键词，提示信息非强制。".into(),
                None,
                None,
            )])
        }
        _ => Some(vec![finding(
            rule,
            ruleset_id,
            LEVEL_MANUAL,
            format!("check_type『{}』尚未实现，转待人工确认。", ct),
            None,
            Some("该检查类型不在已迁移的 11 种之内。".into()),
        )]),
    }
}

fn run_ruleset(card: &JsonValue, ruleset: &JsonValue, reference: &JsonValue) -> JsonValue {
    let ruleset_id = get_s(ruleset, "ruleset_id");
    let mut findings: Vec<JsonValue> = Vec::new();
    let mut stats = [
        ("checked", 0i64),
        ("skipped", 0),
        ("not_run", 0),
        ("pass", 0),
        ("fail", 0),
        ("manual", 0),
    ];
    let mut inc = |name: &str| {
        if let Some((_, v)) = stats.iter_mut().find(|(k, _)| *k == name) {
            *v += 1;
        }
    };
    for rule in ruleset
        .get("rules")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if !gate_matches(rule.get("only_if"), card) {
            inc("skipped");
            continue;
        }
        let produced = check_handler(card, rule, ruleset_id, reference);
        let Some(produced) = produced else {
            inc("not_run");
            continue;
        };
        if produced.is_empty() {
            inc("not_run");
            continue;
        }
        let pending = rule
            .get("basis")
            .and_then(|b| b.get("status"))
            .and_then(|v| v.as_str())
            != Some("已核对");
        for mut f in produced {
            f.set("flagged_pending_basis", py_bool(pending));
            let level = get_s(&f, "level");
            inc(match level {
                LEVEL_PASS => "pass",
                LEVEL_FAIL => "fail",
                _ => "manual",
            });
            findings.push(f);
        }
        inc("checked");
    }
    JsonValue::obj(vec![
        ("ruleset_id", JsonValue::str(ruleset_id)),
        ("findings", JsonValue::Array(findings)),
        (
            "stats",
            JsonValue::obj_owned(
                stats
                    .iter()
                    .map(|(k, v)| (k.to_string(), JsonValue::Int(*v)))
                    .collect(),
            ),
        ),
    ])
}

fn dual_diff(results: &JsonValue, baseline_id: &str, target_id: &str) -> JsonValue {
    let fails = |rid: &str| -> BTreeSet<String> {
        results
            .get(rid)
            .and_then(|r| r.get("findings"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|f| get_s(f, "level") == LEVEL_FAIL)
                    .map(|f| s(f.get("rule_id").unwrap()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let base = fails(baseline_id);
    let target = fails(target_id);
    let new_fails: Vec<JsonValue> = target
        .difference(&base)
        .map(|s| JsonValue::str(s.clone()))
        .collect();
    let resolved_fails: Vec<JsonValue> = base
        .difference(&target)
        .map(|s| JsonValue::str(s.clone()))
        .collect();
    JsonValue::obj(vec![
        ("baseline", JsonValue::str(baseline_id)),
        ("target", JsonValue::str(target_id)),
        ("new_fails", JsonValue::Array(new_fails)),
        ("resolved_fails", JsonValue::Array(resolved_fails)),
    ])
}

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    let Some(card) = subject.get("card") else {
        return Err(OrganError::value_error("缺少 card（标签参数卡）"));
    };
    if card.as_object().is_none() {
        return Err(OrganError::value_error("缺少 card（标签参数卡）"));
    }
    if let Some(fields) = card.get("fields") {
        if fields.as_object().is_none() {
            return Err(OrganError::value_error("card.fields 必须是对象"));
        }
        for (name, entry) in fields.as_object().unwrap() {
            if entry.as_object().is_none() {
                return Err(OrganError::value_error(format!(
                    "card.fields[{}] 必须是对象",
                    JsonValue::str(name.clone()).py_repr()
                )));
            }
            if entry.get("value").is_none() {
                return Err(OrganError::value_error(format!(
                    "card.fields[{}] 缺少 value",
                    JsonValue::str(name.clone()).py_repr()
                )));
            }
        }
    }
    if let Some(table) = card.get("nutrition_table") {
        if table.as_array().is_none() {
            return Err(OrganError::value_error("card.nutrition_table 必须是数组"));
        }
        for row in table.as_array().unwrap() {
            if row.as_object().is_none() || row.get("name").is_none() {
                return Err(OrganError::value_error(
                    "card.nutrition_table 行必须是含 name 的对象",
                ));
            }
        }
    }
    for key in ["ingredients", "claims", "unresolved"] {
        if let Some(v) = card.get(key) {
            if v.as_array().is_none() {
                return Err(OrganError::value_error(format!("card.{} 必须是数组", key)));
            }
        }
    }
    if let Some(ids) = subject.get("rulesets") {
        let Some(arr) = ids.as_array() else {
            return Err(OrganError::value_error(
                "rulesets 必须是非空数组（2011 / 2025）",
            ));
        };
        if arr.is_empty() {
            return Err(OrganError::value_error(
                "rulesets 必须是非空数组（2011 / 2025）",
            ));
        }
        for rid in arr {
            let r = s(rid);
            if !AVAILABLE_RULESETS.contains(&r.as_str()) {
                return Err(OrganError::value_error(format!(
                    "未知规则集 id：{}",
                    JsonValue::str(r).py_repr()
                )));
            }
        }
    }
    Ok(())
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != PARAMS_VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包快照 {} 核对，条文库实为 {}",
            PARAMS_VERSION,
            basis.version()
        )));
    }
    validate_subject(subject)?;
    let mut card = subject.get("card").unwrap().clone();
    if let Some(t) = subject.get("text") {
        card.set("text", t.clone());
    }
    let ids: Vec<String> = subject
        .get("rulesets")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(s).collect())
        .unwrap_or_else(|| AVAILABLE_RULESETS.iter().map(|s| s.to_string()).collect());
    let reference = data::json_static("food-label", "nutrient-reference.json");
    let mut results: Vec<(String, JsonValue)> = Vec::new();
    for rid in &ids {
        let rs = data::json_static("food-label", &format!("{}.json", rid));
        results.push((rid.clone(), run_ruleset(&card, rs, reference)));
    }
    let results_obj = JsonValue::obj_owned(results.clone());
    let diff = dual_diff(&results_obj, &ids[0], ids.last().unwrap());
    let mut findings: Vec<Finding> = Vec::new();
    for (rid, payload) in &results {
        for f in payload
            .get("findings")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let lid = get_s(f, "level");
            let verdict = match lid {
                LEVEL_PASS => PASS,
                LEVEL_FAIL => FAIL,
                _ => NOT_APPLICABLE,
            };
            let b = f
                .get("basis")
                .cloned()
                .unwrap_or_else(|| JsonValue::Object(vec![]));
            let mut msg = format!("{} [{}] {}", lid, rid, s(f.get("message").unwrap()));
            if truthy(f.get("flagged_pending_basis")) {
                msg.push_str("（依据待核对）");
            }
            let anchor = basis.anchor(clause_of(
                data::json_static("food-label", &format!("{}.json", rid)),
                get_s(f, "rule_id"),
            ))?;
            let ev = vec![
                ("ruleset_id".to_string(), JsonValue::str(rid.clone())),
                (
                    "rule_id".to_string(),
                    f.get("rule_id").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "level".to_string(),
                    f.get("level").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "standard".to_string(),
                    b.get("standard").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "clause".to_string(),
                    b.get("clause").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "quote_ref".to_string(),
                    b.get("quote_ref").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "basis_status".to_string(),
                    b.get("status").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "flagged_pending_basis".to_string(),
                    py_bool(truthy(f.get("flagged_pending_basis"))),
                ),
                (
                    "advice".to_string(),
                    f.get("advice").cloned().unwrap_or(JsonValue::Null),
                ),
            ];
            findings.push(
                Finding::new(
                    format!("label.finding:{}:{}", rid, get_s(f, "rule_id")),
                    verdict,
                    msg,
                    Some(anchor),
                )
                .evidence_entries(ev),
            );
        }
    }
    let nf = s(diff.get("new_fails").unwrap());
    let rf = s(diff.get("resolved_fails").unwrap());
    let new_list = diff
        .get("new_fails")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(s).collect::<Vec<_>>().join("、"))
        .unwrap_or_default();
    let res_list = diff
        .get("resolved_fails")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(s).collect::<Vec<_>>().join("、"))
        .unwrap_or_default();
    let _ = (nf, rf);
    findings.push(
        Finding::new(
            "label.dual_diff",
            PASS,
            format!(
                "双标尺对照：{} → {}；新增不合规 {} 项（{}）；消除不合规 {} 项（{}）",
                s(diff.get("baseline").unwrap()),
                s(diff.get("target").unwrap()),
                diff.get("new_fails")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0),
                if new_list.is_empty() {
                    "无".into()
                } else {
                    new_list
                },
                diff.get("resolved_fails")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0),
                if res_list.is_empty() {
                    "无".into()
                } else {
                    res_list
                }
            ),
            Some(basis.anchor(CLAUSE_DUAL_RULESETS)?),
        )
        .evidence(
            "baseline",
            diff.get("baseline").cloned().unwrap_or(JsonValue::Null),
        )
        .evidence(
            "target",
            diff.get("target").cloned().unwrap_or(JsonValue::Null),
        )
        .evidence(
            "new_fails",
            diff.get("new_fails").cloned().unwrap_or(JsonValue::Null),
        )
        .evidence(
            "resolved_fails",
            diff.get("resolved_fails")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
    );
    let stats_view: Vec<(String, JsonValue)> = results
        .iter()
        .map(|(rid, p)| {
            (
                rid.clone(),
                p.get("stats").cloned().unwrap_or(JsonValue::Null),
            )
        })
        .collect();
    let total_fails: i64 = stats_view
        .iter()
        .filter_map(|(_, s)| s.get("fail").and_then(|v| v.as_i64()))
        .sum();
    let total_manual: i64 = stats_view
        .iter()
        .filter_map(|(_, s)| s.get("manual").and_then(|v| v.as_i64()))
        .sum();
    let detail = stats_view
        .iter()
        .map(|(rid, st)| {
            format!(
                "{} checked={} skipped={} not_run={}",
                rid,
                st.get("checked").and_then(|v| v.as_i64()).unwrap_or(0),
                st.get("skipped").and_then(|v| v.as_i64()).unwrap_or(0),
                st.get("not_run").and_then(|v| v.as_i64()).unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join("；");
    findings.push(
        Finding::new(
            "label.result",
            PASS,
            format!(
                "双标尺审查完成：不合规 {} 条 / 待人工确认 {} 条；{}",
                total_fails, total_manual, detail
            ),
            Some(basis.anchor(CLAUSE_STATS)?),
        )
        .evidence("stats", JsonValue::obj_owned(stats_view))
        .evidence("fail", JsonValue::Int(total_fails))
        .evidence("manual", JsonValue::Int(total_manual)),
    );
    to_records(findings)
}
