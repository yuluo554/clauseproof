//! Organ \`income-tax\` — 1:1 port of legacy \`src/clauseproof/packs/income-tax/\`.

use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pydec::PyDec;
use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

const SLUG: &str = "income-tax";
const PARAMS_VERSION: &str = "2026-10-07";
const CLAUSE_GATE: &str = "contract:status-gate";
const CLAUSE_SOCIAL: &str = "contract:social-input";
const CLAUSE_MONTHS: &str = "contract:months-padding";
const CLAUSE_LEDGER: &str = "contract:ledger";

const RULE_GATE: &str = "tax.gate";
const RULE_MONTHS_PADDED: &str = "tax.months.padded";
const RULE_SOCIAL: &str = "tax.social";
const RULE_CLAIM: &str = "tax.claim";
const RULE_MONTH: &str = "tax.month";
const RULE_SETTLEMENT: &str = "tax.settlement";
const RULE_BONUS: &str = "tax.bonus";
const RULE_BONUS_POLICY: &str = "tax.bonus.policy";
const RULE_BONUS_COMPARE: &str = "tax.bonus.compare";
const RULE_BONUS_TRAP: &str = "tax.bonus.trap";
const RULE_RESULT: &str = "tax.result";

const MONTHS_PER_YEAR: i64 = 12;
const STATUS_VERIFIED: &str = "已核对";
const STATUS_PENDING: &str = "待核对";
const TOP_FIELDS: [&str; 8] = [
    "year",
    "months",
    "uniform_month",
    "month_count",
    "social",
    "special_additional_claims",
    "bonus_income",
    "settlement",
];
const MONTH_FIELDS: [&str; 5] = [
    "gross",
    "tax_free",
    "special_deduction",
    "special_additional_deduction",
    "other_deduction",
];
const SETTLEMENT_FIELDS: [&str; 5] = [
    "annual_gross",
    "annual_special_deduction",
    "annual_special_additional_deduction",
    "annual_other_deduction",
    "withheld_total",
];
const CLAIM_FIELDS: [&str; 11] = [
    "item",
    "children",
    "share_ratio",
    "kind",
    "months",
    "tier",
    "only_child",
    "monthly_amount",
    "other_shared_amounts",
    "self_paid_total",
    "note",
];
const CLAIM_DECIMAL_FIELDS: [&str; 4] = [
    "children",
    "share_ratio",
    "monthly_amount",
    "self_paid_total",
];
const REQUIRED_TOP_KEYS: [&str; 9] = [
    "schema_version",
    "year",
    "review",
    "notes",
    "sources",
    "withholding",
    "rate_tables",
    "bonus",
    "special_deductions",
];
const REVIEW_FIELDS: [&str; 5] = [
    "reviewed_at",
    "next_review",
    "basis_year",
    "carry_forward_years",
    "scope_note",
];
const RATE_TABLE_FIELDS: [&str; 2] = ["comprehensive_annual", "monthly_converted"];

const KNOWN_ITEMS: [&str; 7] = [
    "child_education",
    "infant_care",
    "continue_education",
    "serious_illness",
    "housing_loan",
    "housing_rent",
    "support_elderly",
];
const EDUCATION_KINDS: [&str; 2] = ["academic", "vocational"];
const STAGE_BOTH: &str = "withholding_and_settlement";
const STAGE_SETTLEMENT_ONLY: &str = "settlement_only";
const SCHEME_SEPARATE: &str = "separate";
const SCHEME_COMBINED: &str = "combined";
const TRAP_NOTE: &str =
    "区间内多发奖金 → 税后到手反而少于区间左端点处（税率表机制客观呈现，非避税建议）";

// ------------------------------------------------------------------ helpers

fn serr(msg: impl Into<String>) -> OrganError {
    OrganError::contract("RulesetSchemaError", msg)
}

fn verr(msg: impl Into<String>) -> OrganError {
    OrganError::value_error(msg)
}

fn quote(s: &str) -> String {
    py_repr_str(s)
}

fn list_repr(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| py_repr_str(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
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

fn obj_pairs(v: &JsonValue) -> Vec<(String, JsonValue)> {
    match v {
        JsonValue::Object(p) => p.clone(),
        _ => Vec::new(),
    }
}

fn to_dec_raw(value: &JsonValue, where_: &str) -> Result<PyDec, String> {
    match value {
        JsonValue::Bool(_) => Err(format!("{}: 布尔值不能作为金额/税率", where_)),
        JsonValue::Int(i) => Ok(PyDec::from_i64(*i)),
        JsonValue::BigInt(s) => {
            PyDec::parse(s).ok_or_else(|| format!("{}: 非法数值 {}", where_, quote(s)))
        }
        JsonValue::Float(f) => {
            let text = py_float_repr(*f);
            PyDec::parse(&text).ok_or_else(|| format!("{}: 非法数值 {}", where_, text))
        }
        JsonValue::Str(s) => {
            PyDec::parse(s.trim()).ok_or_else(|| format!("{}: 非法数值 {}", where_, quote(s)))
        }
        other => Err(format!("{}: 非法数值类型 {}", where_, other.type_name())),
    }
}

fn to_dec_schema(value: &JsonValue, where_: &str) -> Result<PyDec, OrganError> {
    to_dec_raw(value, where_).map_err(serr)
}

fn to_dec_input(value: &JsonValue, where_: &str) -> Result<PyDec, OrganError> {
    to_dec_raw(value, where_).map_err(verr)
}

fn fmt_fixed(d: &PyDec, places: i32) -> String {
    match d.quantize_exp(-places, false) {
        Some(q) => q.to_fixed(),
        None => d.to_fixed(),
    }
}

fn fmt2(d: &PyDec) -> String {
    fmt_fixed(d, 2)
}

fn fmt0(d: &PyDec) -> String {
    fmt_fixed(d, 0)
}

fn money(v: &PyDec) -> PyDec {
    v.quantize_exp(-2, true).unwrap_or_else(|| v.clone())
}

fn amount_str(v: Option<&PyDec>) -> String {
    match v {
        None => "-".to_string(),
        Some(d) => fmt2(d),
    }
}

fn rate_str(v: Option<&PyDec>) -> String {
    match v {
        None => "-".to_string(),
        Some(d) => format!("{}%", fmt2(&d.mul(&PyDec::from_i64(100)))),
    }
}

fn dec_s(v: &PyDec) -> String {
    v.to_py_str()
}

fn dec_opt_s(v: Option<&PyDec>) -> String {
    match v {
        None => String::new(),
        Some(d) => d.to_py_str(),
    }
}

fn abs_dec(d: &PyDec) -> PyDec {
    if d.cmp_val(&PyDec::zero()) == Ordering::Less {
        d.neg()
    } else {
        d.clone()
    }
}

fn sum_dec<'a, I: Iterator<Item = &'a PyDec>>(iter: I) -> PyDec {
    let mut total = PyDec::zero();
    for d in iter {
        total = total.add(d);
    }
    total
}

fn join_nonempty(parts: &[String], sep: &str) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(sep)
}

fn jdec(d: &PyDec) -> JsonValue {
    JsonValue::str(d.to_py_str())
}

fn jdec_opt(v: Option<&PyDec>) -> JsonValue {
    match v {
        Some(d) => JsonValue::str(d.to_py_str()),
        None => JsonValue::str(String::new()),
    }
}

fn jint_opt(v: Option<usize>) -> JsonValue {
    match v {
        Some(i) => JsonValue::Int(i as i64),
        None => JsonValue::Null,
    }
}

// ------------------------------------------------------------------ ISO date (strict)

fn valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b[..4].iter().all(|c| c.is_ascii_digit())
        || !b[5..7].iter().all(|c| c.is_ascii_digit())
        || !b[8..].iter().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    let y: i32 = s[..4].parse().unwrap();
    let m: u32 = s[5..7].parse().unwrap();
    let d: u32 = s[8..].parse().unwrap();
    if y < 1 || !(1..=12).contains(&m) || d < 1 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max_d = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if leap {
                29
            } else {
                28
            }
        }
    };
    d <= max_d
}

fn parse_iso_date(value: Option<&JsonValue>, where_: &str) -> Result<String, OrganError> {
    match value {
        Some(JsonValue::Str(s)) => {
            if valid_iso_date(s) {
                Ok(s.clone())
            } else {
                Err(serr(format!(
                    "{}: 日期格式非法 {}（要求 YYYY-MM-DD）",
                    where_,
                    quote(s)
                )))
            }
        }
        _ => Err(serr(format!("{}: 必须为 YYYY-MM-DD 字符串", where_))),
    }
}

// ------------------------------------------------------------------ rules

#[derive(Clone)]
struct Bracket {
    #[allow(dead_code)]
    lower: PyDec,
    upper: Option<PyDec>,
    rate: PyDec,
    quick_deduction: PyDec,
}

struct Ruleset {
    year: i64,
    data: &'static JsonValue,
    comprehensive_brackets: Vec<Bracket>,
    monthly_brackets: Vec<Bracket>,
}

impl Ruleset {
    fn monthly_standard_deduction(&self) -> Result<PyDec, OrganError> {
        let node = self
            .data
            .get("withholding")
            .and_then(|w| w.get("monthly_standard_deduction"))
            .ok_or_else(|| serr("withholding 缺少 monthly_standard_deduction"))?;
        let v = node.get("value").unwrap_or(&JsonValue::Null);
        to_dec_schema(v, "withholding.monthly_standard_deduction.value")
    }
}

fn normalize_status(node: &JsonValue) -> Result<String, OrganError> {
    match node.get("status") {
        None => Ok(STATUS_PENDING.to_string()),
        Some(v) => match v.as_str() {
            Some(s) if s == STATUS_VERIFIED || s == STATUS_PENDING => Ok(s.to_string()),
            _ => Err(serr(format!(
                "非法 status {}（允许：('已核对', '待核对')）",
                v.py_repr()
            ))),
        },
    }
}

fn iter_value_nodes<'a>(obj: &'a JsonValue, path: &str, out: &mut Vec<(String, &'a JsonValue)>) {
    if obj.as_object().is_some() {
        if obj.get("value").is_some() {
            out.push((path.to_string(), obj));
            return;
        }
        for (key, child) in obj.as_object().unwrap() {
            let cp = if path.is_empty() {
                key.clone()
            } else {
                format!("{}.{}", path, key)
            };
            iter_value_nodes(child, &cp, out);
        }
    } else if let Some(items) = obj.as_array() {
        for (index, child) in items.iter().enumerate() {
            iter_value_nodes(child, &format!("{}[{}]", path, index), out);
        }
    }
}

fn validate_review(raw: &JsonValue) -> Result<(), OrganError> {
    let review = raw.get("review").ok_or_else(|| serr("review 必须为对象"))?;
    if review.as_object().is_none() {
        return Err(serr("review 必须为对象"));
    }
    for name in REVIEW_FIELDS {
        if review.get(name).is_none() {
            return Err(serr(format!("review 缺少字段 {}", name)));
        }
    }
    let reviewed_at = parse_iso_date(review.get("reviewed_at"), "review.reviewed_at")?;
    let next_review = parse_iso_date(review.get("next_review"), "review.next_review")?;
    if next_review <= reviewed_at {
        return Err(serr(format!(
            "review.next_review ({}) 必须晚于 review.reviewed_at ({})",
            review.get("next_review").unwrap().py_repr(),
            review.get("reviewed_at").unwrap().py_repr()
        )));
    }
    match review.get("basis_year") {
        Some(JsonValue::Int(_)) => {}
        _ => return Err(serr("review.basis_year 必须为整数")),
    }
    match review.get("carry_forward_years") {
        Some(JsonValue::Array(items)) if items.iter().all(|v| matches!(v, JsonValue::Int(_))) => {}
        _ => return Err(serr("review.carry_forward_years 必须为整数列表")),
    }
    match review.get("scope_note") {
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => {}
        _ => return Err(serr("review.scope_note 必须为非空字符串")),
    }
    Ok(())
}

fn validate_value_nodes(raw: &JsonValue) -> Result<(), OrganError> {
    let mut nodes = Vec::new();
    iter_value_nodes(raw, "", &mut nodes);
    let mut problems: Vec<String> = Vec::new();
    for (path, node) in nodes {
        let val_ok = matches!(
            node.get("value"),
            Some(JsonValue::Int(_))
                | Some(JsonValue::BigInt(_))
                | Some(JsonValue::Float(_))
                | Some(JsonValue::Str(_))
        );
        if !val_ok {
            problems.push(format!("{}: value 缺失或类型非法", path));
            continue;
        }
        if !matches!(node.get("ref"), Some(JsonValue::Object(_))) {
            problems.push(format!("{}: 数值条目必须挂 ref（文号+条款）", path));
        }
        if let Err(e) = normalize_status(node) {
            problems.push(format!("{}: {}", path, e.message));
        }
    }
    if !problems.is_empty() {
        return Err(serr(format!("数值条目校验失败：\n{}", problems.join("\n"))));
    }
    Ok(())
}

fn parse_rate_table(rows: Option<&JsonValue>, table: &str) -> Result<Vec<Bracket>, OrganError> {
    let Some(JsonValue::Array(list)) = rows else {
        return Err(serr(format!("rate_tables.{}: 必须为 7 级", table)));
    };
    if list.len() != 7 {
        return Err(serr(format!("rate_tables.{}: 必须为 7 级", table)));
    }
    let mut brackets: Vec<Bracket> = Vec::new();
    let mut prev_upper: Option<PyDec> = Some(PyDec::zero());
    let last_index = list.len() - 1;
    for (i, row) in list.iter().enumerate() {
        let where_ = format!("rate_tables.{}[{}]", table, i);
        if row.as_object().is_none() {
            return Err(serr(format!("{}: 必须为对象", where_)));
        }
        for key in ["lower", "upper", "rate", "quick_deduction", "ref"] {
            if !row.contains_key(key) {
                return Err(serr(format!("{}: 缺少 {}", where_, key)));
            }
        }
        let lower = to_dec_schema(row.get("lower").unwrap(), &format!("{}.lower", where_))?;
        let upper = match row.get("upper") {
            Some(JsonValue::Null) => None,
            Some(v) => Some(to_dec_schema(v, &format!("{}.upper", where_))?),
            None => return Err(serr(format!("{}: 缺少 upper", where_))),
        };
        let rate = to_dec_schema(row.get("rate").unwrap(), &format!("{}.rate", where_))?;
        let quick = to_dec_schema(
            row.get("quick_deduction").unwrap(),
            &format!("{}.quick_deduction", where_),
        )?;
        let prev_match = match &prev_upper {
            Some(p) => p == &lower,
            None => false,
        };
        if !prev_match {
            let prev_s = match &prev_upper {
                Some(p) => p.to_py_str(),
                None => "None".to_string(),
            };
            return Err(serr(format!(
                "{}: lower {} 与上一级 upper {} 不相接",
                where_,
                lower.to_py_str(),
                prev_s
            )));
        }
        if let Some(u) = &upper {
            if u.cmp_val(&lower) != Ordering::Greater {
                return Err(serr(format!(
                    "{}: upper {} 必须大于 lower {}",
                    where_,
                    u.to_py_str(),
                    lower.to_py_str()
                )));
            }
        }
        let zero = PyDec::zero();
        let one = PyDec::from_i64(1);
        if !(rate.cmp_val(&zero) == Ordering::Greater && rate.cmp_val(&one) == Ordering::Less) {
            return Err(serr(format!(
                "{}: 税率 {} 必须在 (0,1) 区间",
                where_,
                rate.to_py_str()
            )));
        }
        if quick.cmp_val(&zero) == Ordering::Less {
            return Err(serr(format!("{}: 速算扣除数不能为负", where_)));
        }
        brackets.push(Bracket {
            lower,
            upper: upper.clone(),
            rate,
            quick_deduction: quick,
        });
        prev_upper = upper;
        let upper_none = prev_upper.is_none();
        if upper_none && i != last_index {
            return Err(serr(format!("{}: 上不封顶级次只能是最后一级", where_)));
        }
    }
    if brackets.last().map_or(true, |b| b.upper.is_some()) {
        return Err(serr(format!(
            "rate_tables.{}: 末级必须上不封顶（upper=null）",
            table
        )));
    }
    Ok(brackets)
}

fn validate_ruleset(raw: &JsonValue, expected_year: Option<i64>) -> Result<(), OrganError> {
    if raw.as_object().is_none() {
        return Err(serr("规则包顶层必须是 JSON 对象"));
    }
    for key in REQUIRED_TOP_KEYS {
        if !raw.contains_key(key) {
            return Err(serr(format!("缺少顶层字段 {}", key)));
        }
    }
    if !matches!(raw.get("schema_version"), Some(JsonValue::Int(1))) {
        return Err(serr("schema_version 必须为 1"));
    }
    let year = match raw.get("year") {
        Some(JsonValue::Int(y)) => *y,
        _ => return Err(serr("year 必须为整数")),
    };
    if let Some(exp) = expected_year {
        if year != exp {
            return Err(serr(format!(
                "文件内 year={} 与请求年度 {} 不一致",
                year, exp
            )));
        }
    }
    validate_review(raw)?;
    let sources = raw.get("sources");
    match sources {
        Some(JsonValue::Array(items)) if !items.is_empty() => {
            for (i, src) in items.iter().enumerate() {
                if src.as_object().is_none() || !src.contains_key("id") || !src.contains_key("doc")
                {
                    return Err(serr(format!("sources[{}]: 必须含 id 与 doc", i)));
                }
                match src.get("status").and_then(|v| v.as_str()) {
                    Some(s) if s == STATUS_VERIFIED || s == STATUS_PENDING => {}
                    _ => return Err(serr(format!("sources[{}]: status 非法", i))),
                }
                if !src.contains_key("reviewed_at") {
                    return Err(serr(format!(
                        "sources[{}]: 缺少 reviewed_at（核对日期）",
                        i
                    )));
                }
                parse_iso_date(
                    src.get("reviewed_at"),
                    &format!("sources[{}].reviewed_at", i),
                )?;
            }
        }
        _ => return Err(serr("sources 必须为非空数组")),
    }
    let rate_tables = raw.get("rate_tables");
    if rate_tables.map_or(true, |v| v.as_object().is_none()) {
        return Err(serr("rate_tables 必须为对象"));
    }
    let rt = rate_tables.unwrap();
    for table in RATE_TABLE_FIELDS {
        if !rt.contains_key(table) {
            return Err(serr(format!("rate_tables 缺少 {}", table)));
        }
    }
    let withholding = raw.get("withholding");
    if withholding.map_or(true, |v| {
        v.as_object().is_none() || !v.contains_key("monthly_standard_deduction")
    }) {
        return Err(serr("withholding 缺少 monthly_standard_deduction"));
    }
    let sd = raw.get("special_deductions");
    if sd.map_or(true, |v| v.as_object().is_none()) {
        return Err(serr("special_deductions 必须为对象"));
    }
    if sd
        .unwrap()
        .get("housing_loan_vs_rent")
        .and_then(|v| v.as_str())
        != Some("mutually_exclusive")
    {
        return Err(serr(
            "special_deductions.housing_loan_vs_rent 必须显式为 mutually_exclusive（房贷利息与住房租金互斥，规则不许省略）"
        ));
    }
    validate_value_nodes(raw)?;
    Ok(())
}

fn build_ruleset(
    raw: &'static JsonValue,
    expected_year: Option<i64>,
) -> Result<Ruleset, OrganError> {
    validate_ruleset(raw, expected_year)?;
    let year = raw.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
    let rt = raw.get("rate_tables").unwrap();
    let comprehensive = parse_rate_table(rt.get("comprehensive_annual"), "comprehensive_annual")?;
    let monthly = parse_rate_table(rt.get("monthly_converted"), "monthly_converted")?;
    Ok(Ruleset {
        year,
        data: raw,
        comprehensive_brackets: comprehensive,
        monthly_brackets: monthly,
    })
}

struct StatusReport {
    pending: i64,
    pending_paths: Vec<String>,
}

fn status_report(ruleset: &Ruleset) -> Result<StatusReport, OrganError> {
    let mut pending_paths: Vec<String> = Vec::new();
    let count =
        |path: String, node: &JsonValue, pending: &mut Vec<String>| -> Result<(), OrganError> {
            if normalize_status(node)? == STATUS_VERIFIED {
                Ok(())
            } else {
                pending.push(path);
                Ok(())
            }
        };
    let mut nodes = Vec::new();
    iter_value_nodes(ruleset.data, "", &mut nodes);
    for (path, node) in nodes {
        count(path, node, &mut pending_paths)?;
    }
    for table in RATE_TABLE_FIELDS {
        if let Some(rows) = ruleset
            .data
            .get("rate_tables")
            .and_then(|rt| rt.get(table))
            .and_then(|v| v.as_array())
        {
            for (i, row) in rows.iter().enumerate() {
                count(
                    format!("rate_tables.{}[{}]", table, i),
                    row,
                    &mut pending_paths,
                )?;
            }
        }
    }
    pending_paths.sort();
    Ok(StatusReport {
        pending: pending_paths.len() as i64,
        pending_paths,
    })
}

fn manifest() -> &'static JsonValue {
    data::json_static(SLUG, "manifest.json")
}

fn raw_packs() -> BTreeMap<i64, &'static JsonValue> {
    let mut m = BTreeMap::new();
    if let Some(items) = manifest().get("packs").and_then(|v| v.as_array()) {
        for entry in items {
            let year = entry.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
            let file = entry.get("file").and_then(|v| v.as_str()).unwrap_or("");
            m.insert(year, data::json_static(SLUG, file));
        }
    }
    m
}

fn ruleset_for(year: i64) -> Result<Ruleset, OrganError> {
    let packs = raw_packs();
    match packs.get(&year) {
        None => {
            let avail: Vec<i64> = packs.keys().cloned().collect();
            let text = if avail.is_empty() {
                "无".to_string()
            } else {
                format!(
                    "[{}]",
                    avail
                        .iter()
                        .map(|y| y.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            Err(verr(format!(
                "年度 {} 没有规则包（可用年度：{}）",
                year, text
            )))
        }
        Some(raw) => build_ruleset(raw, Some(year)),
    }
}

fn ref_clause_id(ref_node: Option<&JsonValue>) -> Result<String, OrganError> {
    let Some(r) = ref_node.filter(|v| v.as_object().is_some()) else {
        return Err(serr("ref 节点缺 source/clause（规则包自相矛盾）"));
    };
    let source = r.get("source").filter(|v| v.truthy());
    let clause = r.get("clause").filter(|v| v.truthy());
    match (source, clause) {
        (Some(s), Some(c)) => Ok(format!("{}:{}", py_str(s), py_str(c))),
        _ => Err(serr("ref 节点缺 source/clause（规则包自相矛盾）")),
    }
}

// ------------------------------------------------------------------ social

struct SocialItem {
    label: String,
    rate: PyDec,
    base: PyDec,
    personal_amount: PyDec,
}

struct SocialReport {
    base_input: PyDec,
    base_lower: PyDec,
    base_upper: PyDec,
    clamped_base: PyDec,
    clamp_note: String,
    items: Vec<SocialItem>,
    total: PyDec,
}

impl SocialReport {
    fn source_note(&self) -> String {
        format!(
            "含社保公积金个人部分 {} 元/月（社保联动计算）",
            fmt2(&self.total)
        )
    }
}

fn compute_social_insurance(
    base_input: PyDec,
    rates: &[(String, PyDec)],
    base_lower: PyDec,
    base_upper: PyDec,
) -> Result<SocialReport, OrganError> {
    if base_lower.cmp_val(&base_upper) == Ordering::Greater {
        return Err(verr(format!(
            "缴费基数下限 {} 不能高于上限 {}",
            base_lower.to_py_str(),
            base_upper.to_py_str()
        )));
    }
    if base_input.cmp_val(&PyDec::zero()) == Ordering::Less {
        return Err(verr(format!(
            "缴费基数不能为负：{}",
            base_input.to_py_str()
        )));
    }
    if rates.is_empty() {
        return Err(verr(
            "社保公积金费率不能为空（至少一项，如 养老/医疗/失业/公积金）",
        ));
    }
    let lower_clamped = if base_input.cmp_val(&base_lower) == Ordering::Less {
        base_lower.clone()
    } else {
        base_input.clone()
    };
    let clamped_base = if lower_clamped.cmp_val(&base_upper) == Ordering::Greater {
        base_upper.clone()
    } else {
        lower_clamped
    };
    let clamp_note = if clamped_base != base_input {
        format!(
            "缴费基数 {} 超出用户输入区间 [{}, {}]，已夹取为 {}",
            fmt2(&base_input),
            fmt2(&base_lower),
            fmt2(&base_upper),
            fmt2(&clamped_base)
        )
    } else {
        String::new()
    };
    let mut items: Vec<SocialItem> = Vec::new();
    for (label, rate) in rates {
        if rate.cmp_val(&PyDec::zero()) == Ordering::Less {
            return Err(verr(format!(
                "费率不能为负：{}={}",
                label,
                rate.to_py_str()
            )));
        }
        items.push(SocialItem {
            label: label.clone(),
            rate: rate.clone(),
            base: clamped_base.clone(),
            personal_amount: money(&clamped_base.mul(rate)),
        });
    }
    let total = money(&sum_dec(items.iter().map(|i| &i.personal_amount)));
    Ok(SocialReport {
        base_input,
        base_lower,
        base_upper,
        clamped_base,
        clamp_note,
        items,
        total,
    })
}

// ------------------------------------------------------------------ monthly

#[derive(Clone)]
struct MonthInput {
    gross: PyDec,
    tax_free: PyDec,
    special_deduction: PyDec,
    special_additional_deduction: PyDec,
    other_deduction: PyDec,
    note: String,
}

impl MonthInput {
    fn zero_with_note(note: &str) -> MonthInput {
        MonthInput {
            gross: PyDec::zero(),
            tax_free: PyDec::zero(),
            special_deduction: PyDec::zero(),
            special_additional_deduction: PyDec::zero(),
            other_deduction: PyDec::zero(),
            note: note.to_string(),
        }
    }
}

struct MonthResult {
    month_no: i64,
    inp: MonthInput,
    cumulative_income: PyDec,
    cumulative_tax_free: PyDec,
    cumulative_standard_deduction: PyDec,
    cumulative_special_deduction: PyDec,
    cumulative_special_additional_deduction: PyDec,
    cumulative_other_deduction: PyDec,
    cumulative_taxable: PyDec,
    bracket_index: Option<usize>,
    rate: Option<PyDec>,
    quick_deduction: Option<PyDec>,
    cumulative_tax: PyDec,
    withheld_before: PyDec,
    withholding: PyDec,
    note: String,
}

struct MonthlyReport {
    months: Vec<MonthResult>,
    withheld_total: PyDec,
    standard_deduction_ref: JsonValue,
}

fn find_bracket<'a>(
    brackets: &'a [Bracket],
    taxable: &PyDec,
) -> Result<(usize, &'a Bracket), OrganError> {
    if taxable.cmp_val(&PyDec::zero()) != Ordering::Greater {
        return Err(verr(format!(
            "查表要求应纳税所得额为正数，得到 {}",
            taxable.to_py_str()
        )));
    }
    for (i, b) in brackets.iter().enumerate() {
        let hit = match &b.upper {
            None => true,
            Some(u) => taxable.cmp_val(u) != Ordering::Greater,
        };
        if hit {
            return Ok((i, b));
        }
    }
    Err(verr(format!(
        "累计应纳税所得额 {} 不在任何税率级次内（规则包税率表非法）",
        taxable.to_py_str()
    )))
}

fn compute_monthly_withholding(
    ruleset: &Ruleset,
    monthly_inputs: &[MonthInput],
) -> Result<MonthlyReport, OrganError> {
    if monthly_inputs.is_empty() {
        return Err(verr("至少需要一个月度输入"));
    }
    if monthly_inputs.len() as i64 > MONTHS_PER_YEAR {
        return Err(verr(format!(
            "月度输入最多 {} 个月，收到 {} 个",
            MONTHS_PER_YEAR,
            monthly_inputs.len()
        )));
    }
    let standard_deduction_ref = ruleset
        .data
        .get("withholding")
        .and_then(|w| w.get("monthly_standard_deduction"))
        .and_then(|d| d.get("ref"))
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let monthly_standard = ruleset.monthly_standard_deduction()?;
    let brackets = &ruleset.comprehensive_brackets;

    let mut results: Vec<MonthResult> = Vec::new();
    let zero = PyDec::zero();
    let mut cumulative_income = zero.clone();
    let mut cumulative_tax_free = zero.clone();
    let mut cumulative_special = zero.clone();
    let mut cumulative_additional = zero.clone();
    let mut cumulative_other = zero.clone();
    let mut withheld_before = zero.clone();

    for (idx, mi) in monthly_inputs.iter().enumerate() {
        let month_no = (idx + 1) as i64;
        cumulative_income = cumulative_income.add(&mi.gross);
        cumulative_tax_free = cumulative_tax_free.add(&mi.tax_free);
        cumulative_special = cumulative_special.add(&mi.special_deduction);
        cumulative_additional = cumulative_additional.add(&mi.special_additional_deduction);
        cumulative_other = cumulative_other.add(&mi.other_deduction);
        let cumulative_standard = monthly_standard.mul(&PyDec::from_i64(month_no));
        let cumulative_taxable = cumulative_income
            .sub(&cumulative_tax_free)
            .sub(&cumulative_standard)
            .sub(&cumulative_special)
            .sub(&cumulative_additional)
            .sub(&cumulative_other);

        let mut bracket_index: Option<usize> = None;
        let mut rate: Option<PyDec> = None;
        let mut quick: Option<PyDec> = None;
        let mut cumulative_tax = zero.clone();
        if cumulative_taxable.cmp_val(&zero) == Ordering::Greater {
            let (bi, b) = find_bracket(brackets, &cumulative_taxable)?;
            bracket_index = Some(bi);
            rate = Some(b.rate.clone());
            quick = Some(b.quick_deduction.clone());
            cumulative_tax = money(&cumulative_taxable.mul(&b.rate).sub(&b.quick_deduction));
        }
        let withheld_before_this_month = withheld_before.clone();
        let mut withholding = cumulative_tax.sub(&withheld_before);
        let mut note = mi.note.clone();
        if withholding.cmp_val(&zero) == Ordering::Less {
            note = join_nonempty(
                &[
                    note,
                    "本期应预扣为负，按 0 处理（暂不退税，余额留年度汇算）".to_string(),
                ],
                "；",
            );
            withholding = zero.clone();
        }
        withheld_before = withheld_before.add(&withholding);
        results.push(MonthResult {
            month_no,
            inp: mi.clone(),
            cumulative_income: cumulative_income.clone(),
            cumulative_tax_free: cumulative_tax_free.clone(),
            cumulative_standard_deduction: cumulative_standard,
            cumulative_special_deduction: cumulative_special.clone(),
            cumulative_special_additional_deduction: cumulative_additional.clone(),
            cumulative_other_deduction: cumulative_other.clone(),
            cumulative_taxable,
            bracket_index,
            rate,
            quick_deduction: quick,
            cumulative_tax,
            withheld_before: withheld_before_this_month,
            withholding,
            note,
        });
    }
    Ok(MonthlyReport {
        months: results,
        withheld_total: withheld_before,
        standard_deduction_ref,
    })
}

// ------------------------------------------------------------------ settlement

struct SettlementInput {
    annual_gross: PyDec,
    annual_special_deduction: PyDec,
    annual_special_additional_deduction: PyDec,
    annual_other_deduction: PyDec,
    withheld_total: PyDec,
}

struct SettlementReport {
    annual_standard_deduction: PyDec,
    cumulative_taxable_income: PyDec,
    bracket_index: Option<usize>,
    rate: Option<PyDec>,
    quick_deduction: Option<PyDec>,
    annual_tax: PyDec,
    withheld_total: PyDec,
    refund_or_owe: PyDec,
    standard_deduction_ref: JsonValue,
    note: String,
}

fn compute_annual_settlement(
    ruleset: &Ruleset,
    inputs: &SettlementInput,
) -> Result<SettlementReport, OrganError> {
    let zero = PyDec::zero();
    if inputs.withheld_total.cmp_val(&zero) == Ordering::Less {
        return Err(verr(format!(
            "已预扣预缴合计不能为负：{}",
            inputs.withheld_total.to_py_str()
        )));
    }
    let standard_deduction_ref = ruleset
        .data
        .get("withholding")
        .and_then(|w| w.get("monthly_standard_deduction"))
        .and_then(|d| d.get("ref"))
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let annual_standard = money(
        &ruleset
            .monthly_standard_deduction()?
            .mul(&PyDec::from_i64(MONTHS_PER_YEAR)),
    );
    let taxable = inputs
        .annual_gross
        .sub(&annual_standard)
        .sub(&inputs.annual_special_deduction)
        .sub(&inputs.annual_special_additional_deduction)
        .sub(&inputs.annual_other_deduction);
    let mut bracket_index = None;
    let mut rate = None;
    let mut quick = None;
    let mut annual_tax = zero.clone();
    let mut note = String::new();
    if taxable.cmp_val(&zero) == Ordering::Greater {
        let (bi, b) = find_bracket(&ruleset.comprehensive_brackets, &taxable)?;
        bracket_index = Some(bi);
        rate = Some(b.rate.clone());
        quick = Some(b.quick_deduction.clone());
        annual_tax = money(&taxable.mul(&b.rate).sub(&b.quick_deduction));
    } else {
        note = "应纳税所得额 ≤ 0，年度应纳税额为 0（已预扣部分汇算退还）".to_string();
    }
    let refund_or_owe = money(&inputs.withheld_total.sub(&annual_tax));
    Ok(SettlementReport {
        annual_standard_deduction: annual_standard,
        cumulative_taxable_income: taxable,
        bracket_index,
        rate,
        quick_deduction: quick,
        annual_tax,
        withheld_total: inputs.withheld_total.clone(),
        refund_or_owe,
        standard_deduction_ref,
        note,
    })
}

// ------------------------------------------------------------------ bonus

struct BonusSeparateTaxResult {
    bonus_amount: PyDec,
    divisor: PyDec,
    quotient: PyDec,
    bracket_index: usize,
    rate: PyDec,
    quick_deduction: PyDec,
    tax: PyDec,
    after_tax: PyDec,
    policy_valid: bool,
    policy_note: String,
}

fn compute_bonus_separate_tax(
    ruleset: &Ruleset,
    bonus_amount: &PyDec,
) -> Result<BonusSeparateTaxResult, OrganError> {
    let zero = PyDec::zero();
    if bonus_amount.cmp_val(&zero) != Ordering::Greater {
        return Err(verr(format!(
            "年终奖金额应为正数：{}",
            bonus_amount.to_py_str()
        )));
    }
    let divisor_node = ruleset
        .data
        .get("bonus")
        .and_then(|b| b.get("monthly_divisor"))
        .ok_or_else(|| serr("bonus.monthly_divisor 缺失"))?;
    let divisor = to_dec_schema(
        divisor_node.get("value").unwrap_or(&JsonValue::Null),
        "bonus.monthly_divisor.value",
    )?;
    let quotient_raw = bonus_amount
        .div(&divisor)
        .ok_or_else(|| serr("bonus.monthly_divisor 为 0"))?;
    let quotient = quotient_raw
        .quantize_exp(-2, true)
        .ok_or_else(|| serr("quantize"))?;
    let (bi, b) = find_bracket(&ruleset.monthly_brackets, &quotient)?;
    let tax = money(&bonus_amount.mul(&b.rate).sub(&b.quick_deduction));
    let policy = ruleset
        .data
        .get("bonus")
        .and_then(|b| b.get("separate_tax_policy"))
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let valid_until = get_str_default(&policy, "valid_until", "");
    let mut policy_valid = true;
    let mut policy_note = String::new();
    if !valid_until.is_empty() {
        let until_year: Option<i64> = valid_until
            .split('-')
            .next()
            .and_then(|s| s.parse::<i64>().ok());
        match until_year {
            Some(y) if ruleset.year > y => {
                policy_valid = false;
                let src = policy
                    .get("ref")
                    .and_then(|r| r.get("source"))
                    .map(py_str)
                    .unwrap_or_default();
                policy_note = format!("单独计税政策已到期（{}，至 {}）", src, valid_until);
            }
            _ => {
                policy_note = format!("单独计税政策有效期内（至 {}）", valid_until);
            }
        }
    }
    let after_tax = bonus_amount.sub(&tax);
    Ok(BonusSeparateTaxResult {
        bonus_amount: bonus_amount.clone(),
        divisor,
        quotient,
        bracket_index: bi,
        rate: b.rate.clone(),
        quick_deduction: b.quick_deduction.clone(),
        tax,
        after_tax,
        policy_valid,
        policy_note,
    })
}

struct BonusSchemeResult {
    #[allow(dead_code)]
    scheme_id: String,
    label: String,
    available: bool,
    annual_total_tax: PyDec,
    taxable_income: Option<PyDec>,
    bracket_index: Option<usize>,
    rate: Option<PyDec>,
    note: String,
}

struct BonusComparisonReport {
    scheme_separate: BonusSchemeResult,
    scheme_combined: BonusSchemeResult,
    recommended: String,
    tax_difference: PyDec,
    tie: bool,
    note: String,
}

fn compare_bonus_schemes(
    ruleset: &Ruleset,
    bonus_amount: &PyDec,
    salary_settlement: &SettlementReport,
) -> Result<BonusComparisonReport, OrganError> {
    let zero = PyDec::zero();
    if bonus_amount.cmp_val(&zero) != Ordering::Greater {
        return Err(verr(format!(
            "年终奖金额应为正数：{}",
            bonus_amount.to_py_str()
        )));
    }
    let separate = compute_bonus_separate_tax(ruleset, bonus_amount)?;
    let separate_total = money(&salary_settlement.annual_tax.add(&separate.tax));
    let mut separate_note = separate.policy_note.clone();
    if !separate.policy_valid {
        separate_note.push_str("；方案 A 在该纳税年度不可选，推荐并入综合所得");
    }
    let combined_taxable = salary_settlement
        .cumulative_taxable_income
        .add(bonus_amount);
    let mut combined_bracket_index = None;
    let mut combined_rate = None;
    let combined_total;
    if combined_taxable.cmp_val(&zero) == Ordering::Greater {
        let (bi, b) = find_bracket(&ruleset.comprehensive_brackets, &combined_taxable)?;
        combined_bracket_index = Some(bi);
        combined_rate = Some(b.rate.clone());
        combined_total = money(&combined_taxable.mul(&b.rate).sub(&b.quick_deduction));
    } else {
        combined_total = money(&zero);
    }
    let tax_difference = money(&separate_total.sub(&combined_total));
    let quant = PyDec::parse("0.01").unwrap();
    let tie = abs_dec(&tax_difference).cmp_val(&quant) != Ordering::Greater;
    let recommended = if !separate.policy_valid {
        SCHEME_COMBINED.to_string()
    } else if tie {
        "tie".to_string()
    } else if tax_difference.cmp_val(&zero) == Ordering::Less {
        SCHEME_SEPARATE.to_string()
    } else {
        SCHEME_COMBINED.to_string()
    };
    let scheme_separate = BonusSchemeResult {
        scheme_id: SCHEME_SEPARATE.to_string(),
        label: "方案A 单独计税".to_string(),
        available: separate.policy_valid,
        annual_total_tax: separate_total,
        taxable_income: None,
        bracket_index: Some(separate.bracket_index),
        rate: Some(separate.rate.clone()),
        note: separate_note,
    };
    let scheme_combined = BonusSchemeResult {
        scheme_id: SCHEME_COMBINED.to_string(),
        label: "方案B 并入综合所得".to_string(),
        available: true,
        annual_total_tax: combined_total,
        taxable_income: Some(combined_taxable),
        bracket_index: combined_bracket_index,
        rate: combined_rate,
        note: "奖金并入全年应纳税所得额重跑综合所得税率表（可择优）".to_string(),
    };
    Ok(BonusComparisonReport {
        scheme_separate,
        scheme_combined,
        recommended,
        tax_difference,
        tie,
        note:
            "全年总税负口径（已预缴为现金流不参与比较）；salary_settlement 须为不含奖金的汇算结果"
                .to_string(),
    })
}

#[derive(Clone)]
struct BonusTrapInterval {
    lower: PyDec,
    upper: PyDec,
    left_bracket_index: usize,
    right_bracket_index: usize,
    left_rate: PyDec,
    right_rate: PyDec,
}

fn derive_bonus_trap_intervals(ruleset: &Ruleset) -> Result<Vec<BonusTrapInterval>, OrganError> {
    let brackets = &ruleset.monthly_brackets;
    let divisor_node = ruleset
        .data
        .get("bonus")
        .and_then(|b| b.get("monthly_divisor"))
        .ok_or_else(|| serr("bonus.monthly_divisor 缺失"))?;
    let divisor = to_dec_schema(
        divisor_node.get("value").unwrap_or(&JsonValue::Null),
        "bonus.monthly_divisor.value",
    )?;
    let one = PyDec::from_i64(1);
    let mut intervals: Vec<BonusTrapInterval> = Vec::new();
    for i in 0..brackets.len().saturating_sub(1) {
        let left = &brackets[i];
        let right = &brackets[i + 1];
        let Some(left_upper) = &left.upper else {
            continue;
        };
        let boundary = left_upper.mul(&divisor);
        let one_minus_left = one.sub(&left.rate);
        let one_minus_right = one.sub(&right.rate);
        let numerator = boundary
            .mul(&one_minus_left)
            .add(&left.quick_deduction)
            .sub(&right.quick_deduction);
        let Some(b_star) = numerator.div(&one_minus_right) else {
            continue;
        };
        if b_star.cmp_val(&boundary) != Ordering::Greater {
            continue;
        }
        intervals.push(BonusTrapInterval {
            lower: boundary,
            upper: b_star,
            left_bracket_index: i,
            right_bracket_index: i + 1,
            left_rate: left.rate.clone(),
            right_rate: right.rate.clone(),
        });
    }
    Ok(intervals)
}

fn find_trap_interval(intervals: &[BonusTrapInterval], bonus_amount: &PyDec) -> Option<usize> {
    for (i, iv) in intervals.iter().enumerate() {
        if bonus_amount.cmp_val(&iv.lower) == Ordering::Greater
            && bonus_amount.cmp_val(&iv.upper) == Ordering::Less
        {
            return Some(i);
        }
    }
    None
}

// ------------------------------------------------------------------ deductions

#[derive(Clone)]
struct Claim {
    item: String,
    children: PyDec,
    share_ratio: PyDec,
    kind: String,
    months: i64,
    tier: i64,
    only_child: Option<bool>,
    monthly_amount: PyDec,
    other_shared_amounts: Vec<PyDec>,
    self_paid_total: PyDec,
    note: String,
}

struct Violation {
    item: String,
    reason: String,
    ref_node: Option<JsonValue>,
}

struct ClaimResult {
    item: String,
    kind: String,
    stage: String,
    monthly_amount: PyDec,
    months_claimed: i64,
    annual_amount: PyDec,
    detail: String,
    standard_ref: JsonValue,
    note: String,
}

struct DeductionsReport {
    claims: Vec<ClaimResult>,
    monthly_total: PyDec,
    annual_total: PyDec,
    settlement_only_annual_total: PyDec,
}

fn short_ref(ref_node: Option<&JsonValue>) -> String {
    let Some(r) = ref_node.filter(|v| v.as_object().is_some()) else {
        return match ref_node {
            Some(v) => py_str(v),
            None => "None".to_string(),
        };
    };
    let source_id = get_str_default(r, "source", "");
    let clause = get_str_default(r, "clause", "");
    format!("{}·{}", source_id, clause)
        .trim_matches('·')
        .to_string()
}

fn violation_message(violations: &[Violation]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for v in violations {
        let basis = match &v.ref_node {
            Some(r) if r.truthy() => format!("（依据：{}）", short_ref(Some(r))),
            _ => String::new(),
        };
        lines.push(format!("  - [{}] {}{}", v.item, v.reason, basis));
    }
    format!("共 {} 项违规：\n{}", violations.len(), lines.join("\n"))
}

fn item_label(item: &str) -> String {
    match item {
        "child_education" => "子女教育".to_string(),
        "infant_care" => "3岁以下婴幼儿照护".to_string(),
        "continue_education" => "继续教育".to_string(),
        "serious_illness" => "大病医疗".to_string(),
        "housing_loan" => "住房贷款利息".to_string(),
        "housing_rent" => "住房租金".to_string(),
        "support_elderly" => "赡养老人".to_string(),
        other => other.to_string(),
    }
}

fn claim_check_months(violations: &mut Vec<Violation>, claim: &Claim) -> bool {
    if !(1..=MONTHS_PER_YEAR).contains(&claim.months) {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "申报月数必须在 1-{} 内，收到 {}",
                MONTHS_PER_YEAR, claim.months
            ),
            ref_node: None,
        });
        return false;
    }
    true
}

fn sd_node<'a>(sd: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    sd.get(key)
}

fn ref_of(node: &JsonValue, key: &str) -> Option<JsonValue> {
    node.get(key).and_then(|x| x.get("ref")).cloned()
}

fn value_of_node(node: &JsonValue, where_: &str) -> Result<PyDec, OrganError> {
    let v = node
        .get("value")
        .ok_or_else(|| serr(format!("{}: 缺失 value", where_)))?;
    to_dec_schema(v, where_)
}

fn compute_children_based(
    node: &JsonValue,
    violations: &mut Vec<Violation>,
    claim: &Claim,
) -> Result<Option<(PyDec, JsonValue, String)>, OrganError> {
    let split_ref = node.get("split_mode").and_then(|s| s.get("ref")).cloned();
    if !claim.children.is_integral()
        || claim.children.cmp_val(&PyDec::from_i64(1)) == Ordering::Less
    {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "孩数必须为不小于 1 的整数，收到 {}",
                claim.children.to_py_str()
            ),
            ref_node: None,
        });
        return Ok(None);
    }
    let one = PyDec::from_i64(1);
    let half = PyDec::parse("0.5").unwrap();
    if claim.share_ratio != one && claim.share_ratio != half {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "分摊比例只能为 100%（一方全额）或 50%（双方各半），收到 {}",
                claim.share_ratio.to_py_str()
            ),
            ref_node: split_ref,
        });
        return Ok(None);
    }
    let per_child_node = node
        .get("monthly_per_child")
        .ok_or_else(|| serr("monthly_per_child 缺失"))?;
    let per_child = value_of_node(per_child_node, "monthly_per_child.value")?;
    let monthly = money(&per_child.mul(&claim.children).mul(&claim.share_ratio));
    let children_int = claim.children.to_i64_trunc();
    let pct = claim.share_ratio.mul(&PyDec::from_i64(100));
    let detail = format!(
        "{} 元/孩/月 × {} 孩 × 分摊 {}%",
        fmt2(&per_child),
        PyDec::from_i64(children_int).to_py_str(),
        fmt0(&pct)
    );
    let std_ref = per_child_node
        .get("ref")
        .cloned()
        .unwrap_or(JsonValue::Null);
    Ok(Some((monthly, std_ref, detail)))
}

fn compute_claim(
    ruleset: &Ruleset,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let sd = ruleset
        .data
        .get("special_deductions")
        .ok_or_else(|| serr("special_deductions 缺失"))?;
    match claim.item.as_str() {
        "child_education" => item_children_based(sd, claim, violations, "child_education"),
        "infant_care" => item_children_based(sd, claim, violations, "infant_care"),
        "continue_education" => item_continue_education(sd, claim, violations),
        "serious_illness" => item_serious_illness(sd, claim, violations),
        "housing_loan" => item_housing_loan(sd, claim, violations),
        "housing_rent" => item_housing_rent(sd, claim, violations),
        "support_elderly" => item_support_elderly(sd, claim, violations),
        _ => {
            violations.push(Violation {
                item: claim.item.clone(),
                reason: format!("未知扣除项目（允许：{}）", KNOWN_ITEMS.join(", ")),
                ref_node: None,
            });
            Ok(None)
        }
    }
}

fn item_children_based(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
    key: &str,
) -> Result<Option<ClaimResult>, OrganError> {
    let Some(node) = sd_node(sd, key) else {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!("该纳税年度规则包无此扣除项（{}），不能申报", key),
            ref_node: None,
        });
        return Ok(None);
    };
    let computed = compute_children_based(node, violations, claim)?;
    let Some((monthly, standard_ref, detail)) = computed else {
        return Ok(None);
    };
    if !claim_check_months(violations, claim) {
        return Ok(None);
    }
    let annual = money(&monthly.mul(&PyDec::from_i64(claim.months)));
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: String::new(),
        stage: STAGE_BOTH.to_string(),
        monthly_amount: monthly,
        months_claimed: claim.months,
        annual_amount: annual,
        detail,
        standard_ref,
        note: claim.note.clone(),
    }))
}

fn item_continue_education(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let node = sd_node(sd, "continue_education")
        .ok_or_else(|| serr("special_deductions.continue_education 缺失"))?;
    let academic_monthly = node
        .get("academic_monthly")
        .ok_or_else(|| serr("academic_monthly 缺失"))?;
    if !EDUCATION_KINDS.contains(&claim.kind.as_str()) {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "继续教育必须指明类型 academic（学历）或 vocational（职业资格），收到 {}",
                quote(&claim.kind)
            ),
            ref_node: academic_monthly.get("ref").cloned(),
        });
        return Ok(None);
    }
    if claim.kind == "academic" {
        if !claim_check_months(violations, claim) {
            return Ok(None);
        }
        let max_node = node
            .get("academic_max_months")
            .ok_or_else(|| serr("academic_max_months 缺失"))?;
        let max_months = value_of_node(max_node, "academic_max_months.value")?.to_i64_trunc();
        if claim.months > max_months {
            violations.push(Violation {
                item: claim.item.clone(),
                reason: format!(
                    "学历继续教育同一学位扣除期限不能超过 {} 个月，收到 {} 个月",
                    max_months, claim.months
                ),
                ref_node: max_node.get("ref").cloned(),
            });
            return Ok(None);
        }
        let monthly = money(&value_of_node(academic_monthly, "academic_monthly.value")?);
        return Ok(Some(ClaimResult {
            item: claim.item.clone(),
            kind: claim.kind.clone(),
            stage: STAGE_BOTH.to_string(),
            monthly_amount: monthly.clone(),
            months_claimed: claim.months,
            annual_amount: money(&monthly.mul(&PyDec::from_i64(claim.months))),
            detail: format!(
                "学历（学位）继续教育 {} 元/月 × {} 个月",
                fmt2(&monthly),
                claim.months
            ),
            standard_ref: academic_monthly
                .get("ref")
                .cloned()
                .unwrap_or(JsonValue::Null),
            note: claim.note.clone(),
        }));
    }
    let vocational = node
        .get("vocational_annual")
        .ok_or_else(|| serr("vocational_annual 缺失"))?;
    let annual = money(&value_of_node(vocational, "vocational_annual.value")?);
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: claim.kind.clone(),
        stage: STAGE_SETTLEMENT_ONLY.to_string(),
        monthly_amount: PyDec::zero(),
        months_claimed: 0,
        annual_amount: annual.clone(),
        detail: format!(
            "职业资格继续教育取得证书当年定额 {} 元（计入年度汇算链）",
            fmt2(&annual)
        ),
        standard_ref: vocational.get("ref").cloned().unwrap_or(JsonValue::Null),
        note: join_nonempty(
            &[
                claim.note.clone(),
                "年度定额一次性扣除，汇算链计入".to_string(),
            ],
            "；",
        ),
    }))
}

fn item_serious_illness(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let node = sd_node(sd, "serious_illness")
        .ok_or_else(|| serr("special_deductions.serious_illness 缺失"))?;
    let stage_node = node.get("claimable_stage").filter(|v| v.truthy());
    let stage_v: Option<&JsonValue> = stage_node.and_then(|s| s.get("stage"));
    let stage_ok = match stage_v {
        None => false,
        Some(v) => v.as_str() == Some(STAGE_SETTLEMENT_ONLY),
    };
    if !stage_ok {
        return Err(verr(format!(
            "serious_illness.claimable_stage.stage 非法：{}（应为 {}）",
            match stage_v {
                None => "None".to_string(),
                Some(v) => v.py_repr(),
            },
            STAGE_SETTLEMENT_ONLY
        )));
    }
    let zero = PyDec::zero();
    if claim.self_paid_total.cmp_val(&zero) == Ordering::Less {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "医保目录范围内自付累计不能为负：{}",
                claim.self_paid_total.to_py_str()
            ),
            ref_node: stage_node.and_then(|s| s.get("ref")).cloned(),
        });
        return Ok(None);
    }
    let thr_node = node
        .get("deductible_threshold")
        .ok_or_else(|| serr("deductible_threshold 缺失"))?;
    let cap_node = node
        .get("annual_cap")
        .ok_or_else(|| serr("annual_cap 缺失"))?;
    let threshold = value_of_node(thr_node, "deductible_threshold.value")?;
    let cap = value_of_node(cap_node, "annual_cap.value")?;
    let excess = claim.self_paid_total.sub(&threshold);
    let maxed = if excess.cmp_val(&zero) == Ordering::Less {
        zero.clone()
    } else {
        excess
    };
    let deductible = if maxed.cmp_val(&cap) == Ordering::Greater {
        cap.clone()
    } else {
        maxed
    };
    let annual = money(&deductible);
    let mut note = "仅年度汇算清缴时扣除，预扣环节不可扣（预扣链月额 0）".to_string();
    if claim.self_paid_total.cmp_val(&threshold) != Ordering::Greater {
        note.push_str("；自付累计未超起付线，可扣除额为 0");
    }
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: String::new(),
        stage: STAGE_SETTLEMENT_ONLY.to_string(),
        monthly_amount: PyDec::zero(),
        months_claimed: 0,
        annual_amount: annual.clone(),
        detail: format!(
            "（自付累计 {} − 起付线 {}）取正值后与限额 {} 取低 → {}",
            fmt2(&claim.self_paid_total),
            fmt2(&threshold),
            fmt2(&cap),
            fmt2(&annual)
        ),
        standard_ref: thr_node.get("ref").cloned().unwrap_or(JsonValue::Null),
        note: join_nonempty(&[claim.note.clone(), note], "；"),
    }))
}

fn item_housing_loan(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let node =
        sd_node(sd, "housing_loan").ok_or_else(|| serr("special_deductions.housing_loan 缺失"))?;
    if !claim_check_months(violations, claim) {
        return Ok(None);
    }
    let max_node = node
        .get("max_months")
        .ok_or_else(|| serr("max_months 缺失"))?;
    let max_months = value_of_node(max_node, "max_months.value")?.to_i64_trunc();
    if claim.months > max_months {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "住房贷款利息扣除期限最长不超过 {} 个月，收到 {} 个月",
                max_months, claim.months
            ),
            ref_node: max_node.get("ref").cloned(),
        });
        return Ok(None);
    }
    let monthly_node = node.get("monthly").ok_or_else(|| serr("monthly 缺失"))?;
    let monthly = money(&value_of_node(monthly_node, "monthly.value")?);
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: String::new(),
        stage: STAGE_BOTH.to_string(),
        monthly_amount: monthly.clone(),
        months_claimed: claim.months,
        annual_amount: money(&monthly.mul(&PyDec::from_i64(claim.months))),
        detail: format!(
            "首套住房贷款利息定额 {} 元/月 × {} 个月（夫妻约定由一方全额扣除）",
            fmt2(&monthly),
            claim.months
        ),
        standard_ref: monthly_node.get("ref").cloned().unwrap_or(JsonValue::Null),
        note: claim.note.clone(),
    }))
}

fn item_housing_rent(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let node =
        sd_node(sd, "housing_rent").ok_or_else(|| serr("special_deductions.housing_rent 缺失"))?;
    let tiers = node
        .get("tiers")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    if claim.tier < 0 || claim.tier as usize >= tiers.len() {
        let ref_node = if !tiers.is_empty() {
            tiers[0].get("tier").and_then(|t| t.get("ref")).cloned()
        } else {
            None
        };
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "城市档下标必须在 0-{} 内（对应规则包租金分档），收到 {}",
                tiers.len() as i64 - 1,
                claim.tier
            ),
            ref_node,
        });
        return Ok(None);
    }
    if !claim_check_months(violations, claim) {
        return Ok(None);
    }
    let tier_node = &tiers[claim.tier as usize];
    let monthly_node = tier_node
        .get("monthly")
        .ok_or_else(|| serr("tiers[].monthly 缺失"))?;
    let monthly = money(&value_of_node(monthly_node, "tier.monthly.value")?);
    let tier_desc = match tier_node.get("tier") {
        Some(t) => get_str_default(t, "desc", ""),
        None => String::new(),
    };
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: String::new(),
        stage: STAGE_BOTH.to_string(),
        monthly_amount: monthly.clone(),
        months_claimed: claim.months,
        annual_amount: money(&monthly.mul(&PyDec::from_i64(claim.months))),
        detail: format!(
            "主要工作城市租金分档（{}）{} 元/月 × {} 个月",
            tier_desc,
            fmt2(&monthly),
            claim.months
        ),
        standard_ref: monthly_node.get("ref").cloned().unwrap_or(JsonValue::Null),
        note: join_nonempty(
            &[claim.note.clone(), format!("城市档：{}", tier_desc)],
            "；",
        ),
    }))
}

fn item_support_elderly(
    sd: &JsonValue,
    claim: &Claim,
    violations: &mut Vec<Violation>,
) -> Result<Option<ClaimResult>, OrganError> {
    let node = sd_node(sd, "support_elderly")
        .ok_or_else(|| serr("special_deductions.support_elderly 缺失"))?;
    let mode_ref = node.get("shared_mode").and_then(|s| s.get("ref")).cloned();
    let Some(only_child) = claim.only_child else {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: "必须指明是否独生子女（only_child）".to_string(),
            ref_node: mode_ref,
        });
        return Ok(None);
    };
    if !claim_check_months(violations, claim) {
        return Ok(None);
    }
    let zero = PyDec::zero();
    if only_child {
        if !claim.other_shared_amounts.is_empty() {
            violations.push(Violation {
                item: claim.item.clone(),
                reason: "独生子女定额扣除不存在共赡养人分摊，不应提供 other_shared_amounts"
                    .to_string(),
                ref_node: mode_ref,
            });
            return Ok(None);
        }
        let node_only = node
            .get("only_child_monthly")
            .ok_or_else(|| serr("only_child_monthly 缺失"))?;
        let monthly = money(&value_of_node(node_only, "only_child_monthly.value")?);
        return Ok(Some(ClaimResult {
            item: claim.item.clone(),
            kind: String::new(),
            stage: STAGE_BOTH.to_string(),
            monthly_amount: monthly.clone(),
            months_claimed: claim.months,
            annual_amount: money(&monthly.mul(&PyDec::from_i64(claim.months))),
            detail: format!(
                "独生子女定额 {} 元/月 × {} 个月",
                fmt2(&monthly),
                claim.months
            ),
            standard_ref: node_only.get("ref").cloned().unwrap_or(JsonValue::Null),
            note: claim.note.clone(),
        }));
    }
    let per_node = node
        .get("shared_per_child_cap")
        .ok_or_else(|| serr("shared_per_child_cap 缺失"))?;
    let total_node = node
        .get("shared_total_cap")
        .ok_or_else(|| serr("shared_total_cap 缺失"))?;
    let per_child_cap = value_of_node(per_node, "shared_per_child_cap.value")?;
    let total_cap = value_of_node(total_node, "shared_total_cap.value")?;
    if claim.monthly_amount.cmp_val(&zero) == Ordering::Less {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!("本人月分摊额不能为负：{}", claim.monthly_amount.to_py_str()),
            ref_node: mode_ref,
        });
        return Ok(None);
    }
    if claim.monthly_amount.cmp_val(&per_child_cap) == Ordering::Greater {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "非独生子女本人月分摊额 {} 超过每人上限 {}",
                claim.monthly_amount.to_py_str(),
                per_child_cap.to_py_str()
            ),
            ref_node: per_node.get("ref").cloned(),
        });
        return Ok(None);
    }
    if claim
        .other_shared_amounts
        .iter()
        .any(|a| a.cmp_val(&zero) == Ordering::Less)
    {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: "其他共赡养人分摊额不能为负".to_string(),
            ref_node: mode_ref,
        });
        return Ok(None);
    }
    let shared_total = claim
        .monthly_amount
        .add(&sum_dec(claim.other_shared_amounts.iter()));
    if shared_total.cmp_val(&total_cap) == Ordering::Greater {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "全体赡养人月分摊合计 {} 超过扣除总额度 {}",
                shared_total.to_py_str(),
                total_cap.to_py_str()
            ),
            ref_node: total_node.get("ref").cloned(),
        });
        return Ok(None);
    }
    if shared_total.cmp_val(&zero) != Ordering::Greater {
        violations.push(Violation {
            item: claim.item.clone(),
            reason: format!(
                "全体赡养人月分摊合计必须为正数，收到 {}",
                shared_total.to_py_str()
            ),
            ref_node: mode_ref,
        });
        return Ok(None);
    }
    let monthly = money(&claim.monthly_amount);
    let others_text = if claim.other_shared_amounts.is_empty() {
        String::new()
    } else {
        format!(
            "+ 其他共赡养人 {}",
            claim
                .other_shared_amounts
                .iter()
                .map(fmt2)
                .collect::<Vec<_>>()
                .join(" + ")
        )
    };
    Ok(Some(ClaimResult {
        item: claim.item.clone(),
        kind: String::new(),
        stage: STAGE_BOTH.to_string(),
        monthly_amount: monthly.clone(),
        months_claimed: claim.months,
        annual_amount: money(&monthly.mul(&PyDec::from_i64(claim.months))),
        detail: format!(
            "非独生子女分摊：本人 {} 元/月{}（合计上限 {}、每人上限 {}）× {} 个月",
            fmt2(&monthly),
            others_text,
            fmt2(&total_cap),
            fmt2(&per_child_cap),
            claim.months
        ),
        standard_ref: per_node.get("ref").cloned().unwrap_or(JsonValue::Null),
        note: claim.note.clone(),
    }))
}

fn duplicate_claim_keys(claims: &[Claim]) -> Vec<(String, String)> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut dup: Vec<(String, String)> = Vec::new();
    for claim in claims {
        let key = (claim.item.clone(), claim.kind.clone());
        if seen.contains(&key) && !dup.contains(&key) {
            dup.push(key.clone());
        }
        seen.push(key);
    }
    dup
}

fn evaluate_claims(ruleset: &Ruleset, claims: &[Claim]) -> Result<DeductionsReport, OrganError> {
    let claim_list: Vec<Claim> = claims.to_vec();
    let mut violations: Vec<Violation> = Vec::new();
    for claim in &claim_list {
        if !KNOWN_ITEMS.contains(&claim.item.as_str()) {
            violations.push(Violation {
                item: claim.item.clone(),
                reason: format!("未知扣除项目（允许：{}）", KNOWN_ITEMS.join(", ")),
                ref_node: None,
            });
        }
    }
    for (item, kind) in duplicate_claim_keys(&claim_list) {
        let label = if !kind.is_empty() {
            format!("{}/{}", item, kind)
        } else {
            item.clone()
        };
        violations.push(Violation {
            item,
            reason: format!("同一扣除项目重复申报：{}", label),
            ref_node: None,
        });
    }
    let items: BTreeSet<&str> = claim_list.iter().map(|c| c.item.as_str()).collect();
    if items.contains("housing_loan") && items.contains("housing_rent") {
        let sd = ruleset
            .data
            .get("special_deductions")
            .ok_or_else(|| serr("special_deductions 缺失"))?;
        let rent_node = sd
            .get("housing_rent")
            .ok_or_else(|| serr("special_deductions.housing_rent 缺失"))?;
        let mutex_flag = sd.get("housing_loan_vs_rent");
        let ok = mutex_flag.and_then(|v| v.as_str()) == Some("mutually_exclusive");
        if !ok {
            return Err(verr(format!(
                "special_deductions.housing_loan_vs_rent 非法：{}（应为 mutually_exclusive）",
                match mutex_flag {
                    None => "None".to_string(),
                    Some(v) => v.py_repr(),
                }
            )));
        }
        violations.push(Violation {
            item: "housing_loan+housing_rent".to_string(),
            reason: "住房贷款利息与住房租金不得同时申报（一个纳税年度内不能同时分别享受）"
                .to_string(),
            ref_node: rent_node
                .get("mutually_exclusive_with")
                .and_then(|m| m.get("ref"))
                .cloned(),
        });
    }
    let mut results: Vec<ClaimResult> = Vec::new();
    if violations.is_empty() {
        for claim in &claim_list {
            if let Some(result) = compute_claim(ruleset, claim, &mut violations)? {
                results.push(result);
            }
        }
    }
    if !violations.is_empty() {
        return Err(verr(violation_message(&violations)));
    }
    let monthly_total = money(&sum_dec(results.iter().map(|r| &r.monthly_amount)));
    let settlement_only_annual = sum_dec(
        results
            .iter()
            .filter(|r| r.stage == STAGE_SETTLEMENT_ONLY)
            .map(|r| &r.annual_amount),
    );
    let both_annual = sum_dec(
        results
            .iter()
            .filter(|r| r.stage == STAGE_BOTH)
            .map(|r| &r.annual_amount),
    );
    let annual_total = money(&both_annual.add(&settlement_only_annual));
    Ok(DeductionsReport {
        claims: results,
        monthly_total,
        annual_total,
        settlement_only_annual_total: money(&settlement_only_annual),
    })
}

// ------------------------------------------------------------------ pipeline

struct CalcRequest {
    months: Vec<MonthInput>,
    social_params: Option<SocialParams>,
    claims: Vec<Claim>,
    bonus_income: Option<PyDec>,
    settlement_overrides: Vec<(String, PyDec)>,
}

struct CalcResult {
    #[allow(dead_code)]
    year: i64,
    social_report: Option<SocialReport>,
    deductions_report: Option<DeductionsReport>,
    monthly_report: MonthlyReport,
    settlement_report: SettlementReport,
    bonus_report: Option<BonusSeparateTaxResult>,
    bonus_comparison: Option<BonusComparisonReport>,
    trap_intervals: Option<Vec<BonusTrapInterval>>,
    active_trap: Option<usize>,
}

fn compute_full_calc(ruleset: &Ruleset, request: &CalcRequest) -> Result<CalcResult, OrganError> {
    if request.months.is_empty() {
        return Err(verr("至少需要一个月度输入"));
    }
    let mut social_report: Option<SocialReport> = None;
    let mut months = request.months.clone();
    if let Some((base_input, rates, base_lower, base_upper)) = &request.social_params {
        let sr = compute_social_insurance(
            base_input.clone(),
            rates,
            base_lower.clone(),
            base_upper.clone(),
        )?;
        let note_extra = sr.source_note();
        months = months
            .into_iter()
            .map(|mut mi| {
                mi.special_deduction = mi.special_deduction.add(&sr.total);
                mi.note = join_nonempty(&[mi.note, note_extra.clone()], "；");
                mi
            })
            .collect();
        social_report = Some(sr);
    }
    let mut deductions_report: Option<DeductionsReport> = None;
    if !request.claims.is_empty() {
        let dr = evaluate_claims(ruleset, &request.claims)?;
        let mut affected: BTreeSet<usize> = BTreeSet::new();
        for cr in &dr.claims {
            if cr.monthly_amount.cmp_val(&PyDec::zero()) != Ordering::Greater {
                continue;
            }
            let limit = (cr.months_claimed.max(0) as usize).min(months.len());
            for (m, mi) in months.iter_mut().enumerate().take(limit) {
                mi.special_additional_deduction =
                    mi.special_additional_deduction.add(&cr.monthly_amount);
                affected.insert(m);
            }
        }
        for m in affected {
            let note = months[m].note.clone();
            months[m].note = join_nonempty(
                &[note, "含专项附加扣除申报计入（明细见申报清单）".to_string()],
                "；",
            );
        }
        deductions_report = Some(dr);
    }
    let monthly_report = compute_monthly_withholding(ruleset, &months)?;
    let mut agg: BTreeMap<String, PyDec> = BTreeMap::new();
    agg.insert(
        "annual_gross".to_string(),
        sum_dec(months.iter().map(|m| &m.gross)),
    );
    agg.insert(
        "annual_special_deduction".to_string(),
        sum_dec(months.iter().map(|m| &m.special_deduction)),
    );
    let mut additional = sum_dec(months.iter().map(|m| &m.special_additional_deduction));
    agg.insert(
        "annual_other_deduction".to_string(),
        sum_dec(months.iter().map(|m| &m.other_deduction)),
    );
    agg.insert(
        "withheld_total".to_string(),
        monthly_report.withheld_total.clone(),
    );
    if let Some(dr) = &deductions_report {
        additional = additional.add(&dr.settlement_only_annual_total);
    }
    agg.insert(
        "annual_special_additional_deduction".to_string(),
        additional,
    );
    for (k, v) in &request.settlement_overrides {
        agg.insert(k.clone(), v.clone());
    }
    let settlement_input = SettlementInput {
        annual_gross: agg.get("annual_gross").cloned().unwrap_or_else(PyDec::zero),
        annual_special_deduction: agg
            .get("annual_special_deduction")
            .cloned()
            .unwrap_or_else(PyDec::zero),
        annual_special_additional_deduction: agg
            .get("annual_special_additional_deduction")
            .cloned()
            .unwrap_or_else(PyDec::zero),
        annual_other_deduction: agg
            .get("annual_other_deduction")
            .cloned()
            .unwrap_or_else(PyDec::zero),
        withheld_total: agg
            .get("withheld_total")
            .cloned()
            .unwrap_or_else(PyDec::zero),
    };
    let settlement_report = compute_annual_settlement(ruleset, &settlement_input)?;
    let mut bonus_report = None;
    let mut bonus_comparison = None;
    let mut trap_intervals = None;
    let mut active_trap = None;
    if let Some(bonus_income) = &request.bonus_income {
        bonus_report = Some(compute_bonus_separate_tax(ruleset, bonus_income)?);
        bonus_comparison = Some(compare_bonus_schemes(
            ruleset,
            bonus_income,
            &settlement_report,
        )?);
        let intervals = derive_bonus_trap_intervals(ruleset)?;
        active_trap = find_trap_interval(&intervals, bonus_income);
        trap_intervals = Some(intervals);
    }
    Ok(CalcResult {
        year: ruleset.year,
        social_report,
        deductions_report,
        monthly_report,
        settlement_report,
        bonus_report,
        bonus_comparison,
        trap_intervals,
        active_trap,
    })
}

// ------------------------------------------------------------------ subject parsing

fn check_unknown_keys(node: &JsonValue, allowed: &[&str], where_: &str) -> Result<(), OrganError> {
    let mut unknown: Vec<String> = node
        .as_object()
        .map(|p| p.iter().map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    unknown.retain(|k| !allowed.contains(&k.as_str()));
    unknown.sort();
    if !unknown.is_empty() {
        let mut allowed_sorted: Vec<String> = allowed.iter().map(|s| s.to_string()).collect();
        allowed_sorted.sort();
        return Err(verr(format!(
            "{}: 不认识的字段 {}（允许：{}）",
            where_,
            list_repr(&unknown),
            list_repr(&allowed_sorted)
        )));
    }
    Ok(())
}

fn parse_decimal_field(node: &JsonValue, key: &str, where_: &str) -> Result<PyDec, OrganError> {
    match node.get(key) {
        None => Err(verr(format!("{}: 缺少必填字段 {}", where_, key))),
        Some(v) => to_dec_input(v, &format!("{}.{}", where_, key)),
    }
}

fn parse_optional_decimal(
    node: &JsonValue,
    key: &str,
    where_: &str,
) -> Result<Option<PyDec>, OrganError> {
    if !node.contains_key(key) {
        return Ok(None);
    }
    let v = node.get(key).unwrap();
    Ok(Some(to_dec_input(v, &format!("{}.{}", where_, key))?))
}

fn parse_month_object(node: &JsonValue, where_: &str) -> Result<MonthInput, OrganError> {
    if node.as_object().is_none() {
        return Err(verr(format!("{}: 月度输入必须是对象", where_)));
    }
    check_unknown_keys(node, &MONTH_FIELDS, where_)?;
    let mut out = MonthInput::zero_with_note("");
    for key in MONTH_FIELDS {
        if let Some(v) = parse_optional_decimal(node, key, where_)? {
            match key {
                "gross" => out.gross = v,
                "tax_free" => out.tax_free = v,
                "special_deduction" => out.special_deduction = v,
                "special_additional_deduction" => out.special_additional_deduction = v,
                _ => out.other_deduction = v,
            }
        }
    }
    Ok(out)
}

fn parse_months(raw: &JsonValue) -> Result<(Vec<MonthInput>, i64), OrganError> {
    let has_months = raw.contains_key("months");
    let has_uniform = raw.contains_key("uniform_month") || raw.contains_key("month_count");
    if has_months && has_uniform {
        return Err(verr("输入：months 与 uniform_month/month_count 只能二选一"));
    }
    let mut months: Vec<MonthInput> = Vec::new();
    if has_months {
        let nodes = raw.get("months").unwrap();
        let Some(list) = nodes.as_array() else {
            return Err(verr("输入：months 必须为非空数组"));
        };
        if list.is_empty() {
            return Err(verr("输入：months 必须为非空数组"));
        }
        if list.len() as i64 > MONTHS_PER_YEAR {
            return Err(verr(format!(
                "输入：months 最多 {} 个月，收到 {} 个",
                MONTHS_PER_YEAR,
                list.len()
            )));
        }
        for (i, node) in list.iter().enumerate() {
            months.push(parse_month_object(node, &format!("months[{}]", i))?);
        }
    } else if has_uniform {
        let uniform_src: JsonValue = match raw.get("uniform_month") {
            Some(v) if v.truthy() => v.clone(),
            _ => JsonValue::Object(vec![]),
        };
        let uniform = parse_month_object(&uniform_src, "uniform_month")?;
        let count = match raw.get("month_count") {
            Some(JsonValue::Int(c)) => *c,
            _ => {
                return Err(verr(format!(
                    "输入：month_count 必须为 1-{} 的整数",
                    MONTHS_PER_YEAR
                )))
            }
        };
        if !(1..=MONTHS_PER_YEAR).contains(&count) {
            return Err(verr(format!(
                "输入：month_count 必须为 1-{} 的整数",
                MONTHS_PER_YEAR
            )));
        }
        for _ in 0..count {
            months.push(uniform.clone());
        }
    } else {
        return Err(verr(
            "输入：缺少月度输入（months 列表，或 uniform_month+month_count）",
        ));
    }
    let provided = months.len() as i64;
    while (months.len() as i64) < MONTHS_PER_YEAR {
        months.push(MonthInput::zero_with_note("未提供，按 0 处理"));
    }
    Ok((months, provided))
}

type SocialParams = (PyDec, Vec<(String, PyDec)>, PyDec, PyDec);

fn parse_social(raw: &JsonValue) -> Result<Option<SocialParams>, OrganError> {
    let node = match raw.get("social") {
        None | Some(JsonValue::Null) => return Ok(None),
        Some(v) => v,
    };
    let where_ = "social";
    if node.as_object().is_none() {
        return Err(verr(format!("{}: 必须为对象", where_)));
    }
    check_unknown_keys(
        node,
        &["base_input", "base_lower", "base_upper", "rates"],
        where_,
    )?;
    let base_input = parse_decimal_field(node, "base_input", where_)?;
    let base_lower = parse_optional_decimal(node, "base_lower", where_)?;
    let base_upper = parse_optional_decimal(node, "base_upper", where_)?;
    if base_lower.is_some() != base_upper.is_some() {
        return Err(verr(format!(
            "{}: base_lower 与 base_upper 必须成对提供（夹取区间）",
            where_
        )));
    }
    if base_lower.is_none() {
        return Err(verr(format!(
            "{}: 缺少 base_lower/base_upper（缴费基数上下限，用户输入）",
            where_
        )));
    }
    let rates = node.get("rates");
    let rates_ok = matches!(rates, Some(JsonValue::Object(p)) if !p.is_empty());
    if !rates_ok {
        return Err(verr(format!(
            "{}.rates: 必须为非空对象（{{险种名: 个人费率}}）",
            where_
        )));
    }
    let mut parsed: Vec<(String, PyDec)> = Vec::new();
    for (label, value) in rates.unwrap().as_object().unwrap() {
        let v = to_dec_schema(value, &format!("{}.rates.{}", where_, label))?;
        parsed.push((label.clone(), v));
    }
    Ok(Some((
        base_input,
        parsed,
        base_lower.unwrap(),
        base_upper.unwrap(),
    )))
}

fn parse_settlement(raw: &JsonValue) -> Result<Vec<(String, PyDec)>, OrganError> {
    let node = match raw.get("settlement") {
        None | Some(JsonValue::Null) => return Ok(vec![]),
        Some(v) => v,
    };
    if node.as_object().is_none() {
        return Err(verr("settlement: 必须为对象"));
    }
    check_unknown_keys(node, &SETTLEMENT_FIELDS, "settlement")?;
    let mut overrides: Vec<(String, PyDec)> = Vec::new();
    for key in SETTLEMENT_FIELDS {
        if let Some(v) = parse_optional_decimal(node, key, "settlement")? {
            overrides.push((key.to_string(), v));
        }
    }
    Ok(overrides)
}

fn parse_claims(raw: &JsonValue) -> Result<Vec<Claim>, OrganError> {
    let nodes = match raw.get("special_additional_claims") {
        None | Some(JsonValue::Null) => return Ok(vec![]),
        Some(v) => v,
    };
    let Some(list) = nodes.as_array() else {
        return Err(verr("special_additional_claims: 必须为数组"));
    };
    let mut claims: Vec<Claim> = Vec::new();
    for (i, node) in list.iter().enumerate() {
        let where_ = format!("special_additional_claims[{}]", i);
        if node.as_object().is_none() {
            return Err(verr(format!("{}: 必须为对象", where_)));
        }
        check_unknown_keys(node, &CLAIM_FIELDS, &where_)?;
        let item = match node.get("item") {
            Some(JsonValue::Str(s)) if !s.is_empty() => s.clone(),
            _ => {
                return Err(verr(format!(
                    "{}: 缺少 item（扣除项目键，如 child_education）",
                    where_
                )))
            }
        };
        let mut claim = Claim {
            item,
            children: PyDec::from_i64(1),
            share_ratio: PyDec::from_i64(1),
            kind: String::new(),
            months: MONTHS_PER_YEAR,
            tier: -1,
            only_child: None,
            monthly_amount: PyDec::zero(),
            other_shared_amounts: Vec::new(),
            self_paid_total: PyDec::zero(),
            note: String::new(),
        };
        for key in CLAIM_DECIMAL_FIELDS {
            if let Some(v) = parse_optional_decimal(node, key, &where_)? {
                match key {
                    "children" => claim.children = v,
                    "share_ratio" => claim.share_ratio = v,
                    "monthly_amount" => claim.monthly_amount = v,
                    _ => claim.self_paid_total = v,
                }
            }
        }
        match node.get("kind") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Str(s)) => claim.kind = s.clone(),
            Some(_) => {
                return Err(verr(format!(
                    "{}.kind: 必须为字符串（academic/vocational）",
                    where_
                )))
            }
        }
        match node.get("months") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Int(m)) if (1..=MONTHS_PER_YEAR).contains(m) => claim.months = *m,
            Some(_) => {
                return Err(verr(format!(
                    "{}.months: 必须为 1-{} 的整数",
                    where_, MONTHS_PER_YEAR
                )))
            }
        }
        match node.get("tier") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Int(t)) if *t >= 0 => claim.tier = *t,
            Some(_) => {
                return Err(verr(format!(
                    "{}.tier: 必须为非负整数（住房租金城市档下标）",
                    where_
                )))
            }
        }
        match node.get("only_child") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Bool(b)) => claim.only_child = Some(*b),
            Some(_) => return Err(verr(format!("{}.only_child: 必须为布尔值", where_))),
        }
        match node.get("other_shared_amounts") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Array(items)) => {
                let mut parsed = Vec::new();
                for (j, value) in items.iter().enumerate() {
                    parsed.push(to_dec_schema(
                        value,
                        &format!("{}.other_shared_amounts[{}]", where_, j),
                    )?);
                }
                claim.other_shared_amounts = parsed;
            }
            Some(_) => return Err(verr(format!("{}.other_shared_amounts: 必须为数组", where_))),
        }
        match node.get("note") {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Str(s)) => claim.note = s.clone(),
            Some(_) => return Err(verr(format!("{}.note: 必须为字符串", where_))),
        }
        claims.push(claim);
    }
    Ok(claims)
}

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(verr(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    check_unknown_keys(subject, &TOP_FIELDS, "输入")?;
    match subject.get("year") {
        Some(JsonValue::Int(_)) => {}
        _ => return Err(verr("输入：year 必须为整数（纳税年度）")),
    }
    Ok(())
}

fn parse_subject(subject: &JsonValue) -> Result<(i64, CalcRequest, i64), OrganError> {
    validate_subject(subject)?;
    let year = subject.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
    let (months, provided) = parse_months(subject)?;
    let bonus_income = match subject.get("bonus_income") {
        None | Some(JsonValue::Null) => None,
        Some(_) => Some(parse_decimal_field(subject, "bonus_income", "输入")?),
    };
    let social_params = parse_social(subject)?;
    let claims = parse_claims(subject)?;
    let settlement_overrides = parse_settlement(subject)?;
    Ok((
        year,
        CalcRequest {
            months,
            social_params,
            claims,
            bonus_income,
            settlement_overrides,
        },
        provided,
    ))
}

// ------------------------------------------------------------------ findings

fn anchor_fixed<'a>(basis: &'a Basis, clause_id: &str) -> Result<&'a Clause, OrganError> {
    basis.anchor(clause_id)
}

fn anchor_ref<'a>(
    basis: &'a Basis,
    ref_node: Option<&JsonValue>,
) -> Result<&'a Clause, OrganError> {
    let clause_id = ref_clause_id(ref_node)?;
    basis.anchor(&clause_id)
}

fn gate_findings(ruleset: &Ruleset, basis: &Basis) -> Result<Vec<Finding>, OrganError> {
    let report = status_report(ruleset)?;
    if report.pending == 0 {
        return Ok(vec![]);
    }
    let mut findings = Vec::new();
    for path in &report.pending_paths {
        let anchor = anchor_fixed(basis, CLAUSE_GATE)?;
        let evidence = JsonValue::obj(vec![
            ("year", JsonValue::Int(ruleset.year)),
            ("pending_count", JsonValue::Int(report.pending)),
            (
                "pending_paths",
                JsonValue::Array(
                    report
                        .pending_paths
                        .iter()
                        .map(|p| JsonValue::str(p.clone()))
                        .collect(),
                ),
            ),
        ]);
        findings.push(
            Finding::new(
                format!("{}:{}", RULE_GATE, path),
                FAIL,
                format!(
                    "规则包 {} 年度门控拦截：{} 项待核对（{}）",
                    ruleset.year, report.pending, path
                ),
                Some(anchor),
            )
            .evidence_entries(obj_pairs(&evidence)),
        );
    }
    Ok(findings)
}

fn social_finding(result: &SocialReport, basis: &Basis) -> Result<Finding, OrganError> {
    let items_text: Vec<String> = result
        .items
        .iter()
        .map(|item| format!("{} {}", item.label, amount_str(Some(&item.personal_amount))))
        .collect();
    let mut message = format!(
        "社保公积金个人部分合计 {} 元/月（缴费基数 {}，用户输入区间 [{}, {}]；{}）",
        amount_str(Some(&result.total)),
        amount_str(Some(&result.clamped_base)),
        amount_str(Some(&result.base_lower)),
        amount_str(Some(&result.base_upper)),
        items_text.join("、")
    );
    if !result.clamp_note.is_empty() {
        message.push('；');
        message.push_str(&result.clamp_note);
    }
    let anchor = anchor_fixed(basis, CLAUSE_SOCIAL)?;
    let items: Vec<JsonValue> = result
        .items
        .iter()
        .map(|item| {
            JsonValue::obj(vec![
                ("label", JsonValue::str(item.label.clone())),
                ("rate", jdec(&item.rate)),
                ("base", jdec(&item.base)),
                ("personal_amount", jdec(&item.personal_amount)),
            ])
        })
        .collect();
    let evidence = JsonValue::obj(vec![
        ("base_input", jdec(&result.base_input)),
        ("clamped_base", jdec(&result.clamped_base)),
        ("base_lower", jdec(&result.base_lower)),
        ("base_upper", jdec(&result.base_upper)),
        ("items", JsonValue::Array(items)),
        ("total", jdec(&result.total)),
        ("clamp_note", JsonValue::str(result.clamp_note.clone())),
    ]);
    Ok(Finding::new(RULE_SOCIAL, PASS, message, Some(anchor))
        .evidence_entries(obj_pairs(&evidence)))
}

fn claim_finding(claim: &ClaimResult, basis: &Basis) -> Result<Finding, OrganError> {
    let stage_label = if claim.stage == STAGE_BOTH {
        "预扣+汇算"
    } else {
        "仅汇算"
    };
    let mut message = format!(
        "{}（{}）：{} → 年额 {} 元",
        item_label(&claim.item),
        stage_label,
        claim.detail,
        amount_str(Some(&claim.annual_amount))
    );
    if !claim.note.is_empty() {
        message.push('；');
        message.push_str(&claim.note);
    }
    let rule_id = if claim.kind.is_empty() {
        format!("{}:{}", RULE_CLAIM, claim.item)
    } else {
        format!("{}:{}:{}", RULE_CLAIM, claim.item, claim.kind)
    };
    let anchor = anchor_ref(basis, Some(&claim.standard_ref))?;
    let evidence = JsonValue::obj(vec![
        ("item", JsonValue::str(claim.item.clone())),
        ("kind", JsonValue::str(claim.kind.clone())),
        ("stage", JsonValue::str(claim.stage.clone())),
        ("monthly_amount", jdec(&claim.monthly_amount)),
        ("months_claimed", JsonValue::Int(claim.months_claimed)),
        ("annual_amount", jdec(&claim.annual_amount)),
        ("detail", JsonValue::str(claim.detail.clone())),
        ("standard_ref", claim.standard_ref.clone()),
    ]);
    Ok(Finding::new(rule_id, PASS, message, Some(anchor)).evidence_entries(obj_pairs(&evidence)))
}

fn month_finding(
    month: &MonthResult,
    standard_ref: &JsonValue,
    basis: &Basis,
) -> Result<Finding, OrganError> {
    let mut message = format!(
        "第 {} 月：累计收入 {} − 累计减除 {} − 累计专项 {} − 累计专项附加 {} − 累计其他 {} = 累计应纳税所得额 {}",
        month.month_no,
        amount_str(Some(&month.cumulative_income)),
        amount_str(Some(&month.cumulative_standard_deduction)),
        amount_str(Some(&month.cumulative_special_deduction)),
        amount_str(Some(&month.cumulative_special_additional_deduction)),
        amount_str(Some(&month.cumulative_other_deduction)),
        amount_str(Some(&month.cumulative_taxable)),
    );
    match month.bracket_index {
        None => {
            message.push_str("；累计应纳税所得额 ≤ 0 → 累计应预扣 0.00；本期应预扣 0.00");
        }
        Some(bi) => {
            message.push_str(&format!(
                "；第 {} 级 {}（速算 {}）→ 累计应预扣 {}；本期应预扣 {}",
                bi + 1,
                rate_str(month.rate.as_ref()),
                amount_str(month.quick_deduction.as_ref()),
                amount_str(Some(&month.cumulative_tax)),
                amount_str(Some(&month.withholding)),
            ));
        }
    }
    if !month.note.is_empty() {
        message.push_str(&format!("（注：{}）", month.note));
    }
    let anchor = anchor_ref(basis, Some(standard_ref))?;
    let evidence = JsonValue::obj(vec![
        ("month_no", JsonValue::Int(month.month_no)),
        ("gross", jdec(&month.inp.gross)),
        ("tax_free", jdec(&month.inp.tax_free)),
        ("special_deduction", jdec(&month.inp.special_deduction)),
        (
            "special_additional_deduction",
            jdec(&month.inp.special_additional_deduction),
        ),
        ("other_deduction", jdec(&month.inp.other_deduction)),
        ("cumulative_income", jdec(&month.cumulative_income)),
        ("cumulative_tax_free", jdec(&month.cumulative_tax_free)),
        (
            "cumulative_standard_deduction",
            jdec(&month.cumulative_standard_deduction),
        ),
        (
            "cumulative_special_deduction",
            jdec(&month.cumulative_special_deduction),
        ),
        (
            "cumulative_special_additional_deduction",
            jdec(&month.cumulative_special_additional_deduction),
        ),
        (
            "cumulative_other_deduction",
            jdec(&month.cumulative_other_deduction),
        ),
        ("cumulative_taxable", jdec(&month.cumulative_taxable)),
        ("bracket_index", jint_opt(month.bracket_index)),
        ("rate", jdec_opt(month.rate.as_ref())),
        ("quick_deduction", jdec_opt(month.quick_deduction.as_ref())),
        ("cumulative_tax", jdec(&month.cumulative_tax)),
        ("withheld_before", jdec(&month.withheld_before)),
        ("withholding", jdec(&month.withholding)),
        ("note", JsonValue::str(month.note.clone())),
    ]);
    Ok(Finding::new(
        format!("{}:{:02}", RULE_MONTH, month.month_no),
        PASS,
        message,
        Some(anchor),
    )
    .evidence_entries(obj_pairs(&evidence)))
}

fn settlement_finding(report: &SettlementReport, basis: &Basis) -> Result<Finding, OrganError> {
    let mut message = match report.bracket_index {
        None => format!(
            "年度汇算：应纳税所得额 {} ≤ 0 → 年应纳税额 0.00；已预扣 {} → 应退税额 {}",
            amount_str(Some(&report.cumulative_taxable_income)),
            amount_str(Some(&report.withheld_total)),
            amount_str(Some(&report.refund_or_owe))
        ),
        Some(bi) => format!(
            "年度汇算：减除费用 {}，应纳税所得额 {} → 第 {} 级 {}（速算 {}）→ 年应纳税额 {}；已预扣 {} → 应退税额 {}",
            amount_str(Some(&report.annual_standard_deduction)),
            amount_str(Some(&report.cumulative_taxable_income)),
            bi + 1,
            rate_str(report.rate.as_ref()),
            amount_str(report.quick_deduction.as_ref()),
            amount_str(Some(&report.annual_tax)),
            amount_str(Some(&report.withheld_total)),
            amount_str(Some(&report.refund_or_owe)),
        ),
    };
    if !report.note.is_empty() {
        message.push('；');
        message.push_str(&report.note);
    }
    let anchor = anchor_ref(basis, Some(&report.standard_deduction_ref))?;
    let evidence = JsonValue::obj(vec![
        (
            "annual_standard_deduction",
            jdec(&report.annual_standard_deduction),
        ),
        (
            "cumulative_taxable_income",
            jdec(&report.cumulative_taxable_income),
        ),
        ("bracket_index", jint_opt(report.bracket_index)),
        ("rate", jdec_opt(report.rate.as_ref())),
        ("quick_deduction", jdec_opt(report.quick_deduction.as_ref())),
        ("annual_tax", jdec(&report.annual_tax)),
        ("withheld_total", jdec(&report.withheld_total)),
        ("refund_or_owe", jdec(&report.refund_or_owe)),
        ("note", JsonValue::str(report.note.clone())),
    ]);
    Ok(Finding::new(RULE_SETTLEMENT, PASS, message, Some(anchor))
        .evidence_entries(obj_pairs(&evidence)))
}

fn bonus_findings(
    result: &BonusSeparateTaxResult,
    comparison: &BonusComparisonReport,
    intervals: &[BonusTrapInterval],
    active: Option<&BonusTrapInterval>,
    monthly_ref: &JsonValue,
    policy_ref: &JsonValue,
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    let mut findings: Vec<Finding> = Vec::new();
    let anchor1 = anchor_ref(basis, Some(monthly_ref))?;
    let ev1 = JsonValue::obj(vec![
        ("bonus_amount", jdec(&result.bonus_amount)),
        ("divisor", jdec(&result.divisor)),
        ("quotient", jdec(&result.quotient)),
        ("bracket_index", JsonValue::Int(result.bracket_index as i64)),
        ("rate", jdec(&result.rate)),
        ("quick_deduction", jdec(&result.quick_deduction)),
        ("tax", jdec(&result.tax)),
        ("after_tax", jdec(&result.after_tax)),
        ("policy_valid", JsonValue::Bool(result.policy_valid)),
        ("policy_note", JsonValue::str(result.policy_note.clone())),
    ]);
    findings.push(
        Finding::new(
            RULE_BONUS,
            PASS,
            format!(
                "全年一次性奖金 {} ÷ {} = {}（商数定档，税基全额）→ 第 {} 级 {}（速算 {}）→ 应纳税额 {}；税后 {}",
                amount_str(Some(&result.bonus_amount)),
                dec_s(&result.divisor),
                dec_s(&result.quotient),
                result.bracket_index + 1,
                rate_str(Some(&result.rate)),
                amount_str(Some(&result.quick_deduction)),
                amount_str(Some(&result.tax)),
                amount_str(Some(&result.after_tax)),
            ),
            Some(anchor1),
        )
        .evidence_entries(obj_pairs(&ev1)),
    );
    let anchor2 = anchor_ref(basis, Some(policy_ref))?;
    let policy_msg = format!(
        "{}{}",
        if result.policy_note.is_empty() {
            "单独计税政策有效期未登记"
        } else {
            &result.policy_note
        },
        if result.policy_valid {
            ""
        } else {
            "：该纳税年度方案 A 不可选，只能并入综合所得"
        }
    );
    let ev2 = JsonValue::obj(vec![
        ("policy_valid", JsonValue::Bool(result.policy_valid)),
        ("policy_note", JsonValue::str(result.policy_note.clone())),
    ]);
    findings.push(
        Finding::new(
            RULE_BONUS_POLICY,
            if result.policy_valid {
                PASS
            } else {
                NOT_APPLICABLE
            },
            policy_msg,
            Some(anchor2),
        )
        .evidence_entries(obj_pairs(&ev2)),
    );
    let anchor3 = anchor_ref(basis, Some(policy_ref))?;
    let difference = &comparison.tax_difference;
    let tail = if !comparison.scheme_separate.available {
        "推荐方案 B（方案 A 在该年度不可选）".to_string()
    } else if comparison.tie {
        "差额不超过申报精度 → 两案等同，可任选".to_string()
    } else if comparison.recommended == SCHEME_SEPARATE {
        format!(
            "推荐方案 A：单独计税全年少缴 {}",
            amount_str(Some(&difference.neg()))
        )
    } else {
        format!(
            "推荐方案 B：并入综合所得全年少缴 {}",
            amount_str(Some(difference))
        )
    };
    let sep = &comparison.scheme_separate;
    let comb = &comparison.scheme_combined;
    let ev3 = JsonValue::obj(vec![
        (
            "recommended",
            JsonValue::str(comparison.recommended.clone()),
        ),
        ("tax_difference", jdec(difference)),
        ("tie", JsonValue::Bool(comparison.tie)),
        (
            "scheme_separate",
            JsonValue::obj(vec![
                ("available", JsonValue::Bool(sep.available)),
                ("annual_total_tax", jdec(&sep.annual_total_tax)),
                ("bracket_index", jint_opt(sep.bracket_index)),
                ("rate", jdec_opt(sep.rate.as_ref())),
                ("note", JsonValue::str(sep.note.clone())),
            ]),
        ),
        (
            "scheme_combined",
            JsonValue::obj(vec![
                ("available", JsonValue::Bool(comb.available)),
                ("annual_total_tax", jdec(&comb.annual_total_tax)),
                ("taxable_income", jdec_opt(comb.taxable_income.as_ref())),
                ("bracket_index", jint_opt(comb.bracket_index)),
                ("rate", jdec_opt(comb.rate.as_ref())),
                ("note", JsonValue::str(comb.note.clone())),
            ]),
        ),
        ("note", JsonValue::str(comparison.note.clone())),
    ]);
    findings.push(
        Finding::new(
            RULE_BONUS_COMPARE,
            PASS,
            format!(
                "方案 A 全年总税负 {} / 方案 B {}；差额（A−B）{} → {}",
                amount_str(Some(&sep.annual_total_tax)),
                amount_str(Some(&comb.annual_total_tax)),
                amount_str(Some(difference)),
                tail
            ),
            Some(anchor3),
        )
        .evidence_entries(obj_pairs(&ev3)),
    );
    let anchor4 = anchor_ref(basis, Some(monthly_ref))?;
    let trap_message = match active {
        None => format!(
            "奖金未落入任何临界区间（{} 个区间由按月换算表逐边界推导；「多发一元、到手变少」风险不适用）",
            intervals.len()
        ),
        Some(act) => format!(
            "[!!] 奖金落入临界区间 ({}, {})：区间内税后奖金低于左端锚点处（税率表级距机制客观呈现，非避税建议）",
            amount_str(Some(&act.lower)),
            amount_str(Some(&act.upper))
        ),
    };
    let iv_json: Vec<JsonValue> = intervals
        .iter()
        .map(|iv| {
            JsonValue::obj(vec![
                ("lower", jdec(&iv.lower)),
                ("upper", jdec(&iv.upper)),
                (
                    "left_bracket_index",
                    JsonValue::Int(iv.left_bracket_index as i64),
                ),
                (
                    "right_bracket_index",
                    JsonValue::Int(iv.right_bracket_index as i64),
                ),
            ])
        })
        .collect();
    let active_json = match active {
        None => JsonValue::Null,
        Some(act) => JsonValue::obj(vec![
            ("lower", jdec(&act.lower)),
            ("upper", jdec(&act.upper)),
            ("left_rate", jdec(&act.left_rate)),
            ("right_rate", jdec(&act.right_rate)),
            ("note", JsonValue::str(TRAP_NOTE)),
        ]),
    };
    let ev4 = JsonValue::obj(vec![
        ("in_trap", JsonValue::Bool(active.is_some())),
        ("intervals", JsonValue::Array(iv_json)),
        ("active", active_json),
    ]);
    findings.push(
        Finding::new(RULE_BONUS_TRAP, NOT_APPLICABLE, trap_message, Some(anchor4))
            .evidence_entries(obj_pairs(&ev4)),
    );
    Ok(findings)
}

fn result_finding(
    ruleset: &Ruleset,
    result: &CalcResult,
    basis: &Basis,
) -> Result<Finding, OrganError> {
    let monthly = &result.monthly_report;
    let settlement = &result.settlement_report;
    let claims = &result.deductions_report;
    let bonus = &result.bonus_report;
    let evidence = JsonValue::obj(vec![
        ("year", JsonValue::Int(ruleset.year)),
        ("months", JsonValue::Int(monthly.months.len() as i64)),
        ("withheld_total", jdec(&monthly.withheld_total)),
        (
            "claims",
            JsonValue::Int(claims.as_ref().map_or(0, |c| c.claims.len() as i64)),
        ),
        (
            "claims_monthly_total",
            match claims {
                None => JsonValue::Null,
                Some(c) => jdec(&c.monthly_total),
            },
        ),
        (
            "claims_annual_total",
            match claims {
                None => JsonValue::Null,
                Some(c) => jdec(&c.annual_total),
            },
        ),
        (
            "settlement_only_annual_total",
            match claims {
                None => JsonValue::Null,
                Some(c) => jdec(&c.settlement_only_annual_total),
            },
        ),
        ("refund_or_owe", jdec(&settlement.refund_or_owe)),
        ("annual_tax", jdec(&settlement.annual_tax)),
        (
            "bonus_tax",
            match bonus {
                None => JsonValue::Null,
                Some(b) => jdec(&b.tax),
            },
        ),
        (
            "bonus_recommended",
            match &result.bonus_comparison {
                None => JsonValue::Null,
                Some(c) => JsonValue::str(c.recommended.clone()),
            },
        ),
    ]);
    let mut message = format!(
        "计算完成（{} 纳税年度）：逐月 {} 期，已预扣 {}；汇算应纳税额 {}（应退/应补 {}）",
        ruleset.year,
        monthly.months.len(),
        amount_str(Some(&monthly.withheld_total)),
        amount_str(Some(&settlement.annual_tax)),
        amount_str(Some(&settlement.refund_or_owe))
    );
    if let Some(c) = claims {
        message.push_str(&format!(
            "；申报 {} 项（月合计 {} / 年合计 {}）",
            c.claims.len(),
            amount_str(Some(&c.monthly_total)),
            amount_str(Some(&c.annual_total))
        ));
    }
    if let (Some(b), Some(comp)) = (bonus, &result.bonus_comparison) {
        let pick = if comp.tie {
            "并列".to_string()
        } else if comp.recommended == SCHEME_SEPARATE {
            comp.scheme_separate.label.clone()
        } else {
            comp.scheme_combined.label.clone()
        };
        message.push_str(&format!(
            "；年终奖单独计税 {}，推荐 {}",
            amount_str(Some(&b.tax)),
            pick
        ));
    }
    let anchor = anchor_fixed(basis, CLAUSE_LEDGER)?;
    Ok(Finding::new(RULE_RESULT, PASS, message, Some(anchor))
        .evidence_entries(obj_pairs(&evidence)))
}

fn find_all(
    ruleset: &Ruleset,
    request: &CalcRequest,
    basis: &Basis,
    provided_months: i64,
) -> Result<Vec<Finding>, OrganError> {
    let gate = gate_findings(ruleset, basis)?;
    if !gate.is_empty() {
        let anchor = anchor_fixed(basis, CLAUSE_GATE)?;
        let blocked = Finding::new(
            RULE_RESULT,
            NOT_APPLICABLE,
            "门控拦截：规则包存在待核对条目，未出账（不得按已核对计算）",
            Some(anchor),
        )
        .evidence_entries(vec![
            ("year".to_string(), JsonValue::Int(ruleset.year)),
            ("reason".to_string(), JsonValue::str("status_gate")),
        ]);
        let mut out = gate;
        out.push(blocked);
        return Ok(out);
    }
    let result = compute_full_calc(ruleset, request)?;
    let mut findings: Vec<Finding> = Vec::new();
    if let Some(sr) = &result.social_report {
        findings.push(social_finding(sr, basis)?);
    }
    if let Some(dr) = &result.deductions_report {
        for claim in &dr.claims {
            findings.push(claim_finding(claim, basis)?);
        }
    }
    let standard_ref = ruleset
        .data
        .get("withholding")
        .and_then(|w| w.get("monthly_standard_deduction"))
        .and_then(|d| d.get("ref"))
        .cloned()
        .unwrap_or(JsonValue::Null);
    for month in &result.monthly_report.months {
        findings.push(month_finding(month, &standard_ref, basis)?);
    }
    findings.push(settlement_finding(&result.settlement_report, basis)?);
    if let Some(bonus) = &result.bonus_report {
        let monthly_ref = ruleset
            .data
            .get("rate_tables")
            .and_then(|rt| rt.get("monthly_converted"))
            .and_then(|t| t.as_array())
            .and_then(|a| a.first())
            .and_then(|row| row.get("ref"))
            .cloned()
            .unwrap_or(JsonValue::Null);
        let policy_ref = ruleset
            .data
            .get("bonus")
            .and_then(|b| b.get("separate_tax_policy"))
            .and_then(|p| p.get("ref"))
            .cloned()
            .unwrap_or(JsonValue::Null);
        let intervals = result.trap_intervals.as_deref().unwrap_or(&[]);
        let active = result.active_trap.map(|i| &intervals[i]);
        findings.extend(bonus_findings(
            bonus,
            result.bonus_comparison.as_ref().unwrap(),
            intervals,
            active,
            &monthly_ref,
            &policy_ref,
            basis,
        )?);
    }
    if provided_months < MONTHS_PER_YEAR {
        let anchor = anchor_fixed(basis, CLAUSE_MONTHS)?;
        let evidence = JsonValue::obj(vec![
            ("provided", JsonValue::Int(provided_months)),
            ("padded_to", JsonValue::Int(MONTHS_PER_YEAR)),
        ]);
        findings.push(
            Finding::new(
                RULE_MONTHS_PADDED,
                NOT_APPLICABLE,
                format!(
                    "第 {}–{} 月未提供，按 0 处理并逐月出账（累计口径下补 0 不改变税额）",
                    provided_months + 1,
                    MONTHS_PER_YEAR
                ),
                Some(anchor),
            )
            .evidence_entries(obj_pairs(&evidence)),
        );
    }
    findings.push(result_finding(ruleset, &result, basis)?);
    Ok(findings)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != PARAMS_VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包快照 {} 核对，条文库实为 {}",
            PARAMS_VERSION,
            basis.version()
        )));
    }
    let (year, request, provided) = parse_subject(subject)?;
    let ruleset = ruleset_for(year)?;
    let findings = find_all(&ruleset, &request, basis, provided)?;
    to_records(findings)
}
