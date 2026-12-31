//! Organ bid-conformity — 1:1 port of legacy src/clauseproof/packs/bid-conformity/.

use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::py_strip;
use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const VERSION: &str = "2026-10-05";
const CLAUSE_TENDER_CLAUSE: &str = "contract:tender-clause";
const CLAUSE_RULE_PACK: &str = "contract:rule-pack";
const RULE_REVIEW: &str = "review.result";
const AMT_EPS: f64 = 0.005;

const STATUS_CONFORM: &str = "符合";
const STATUS_NONCONFORM: &str = "不符合";
const STATUS_MANUAL: &str = "待人工确认";

const CHK_Q_MISSING: &str = "CHK-Q-01";
const CHK_Q_EXPIRED: &str = "CHK-Q-02";
const CHK_Q_LEVEL: &str = "CHK-Q-03";
const CHK_Q_PERF: &str = "CHK-Q-04";
const CHK_Q_PERSONNEL: &str = "CHK-Q-05";
const CHK_SR_MISSING: &str = "CHK-SR-01";
const CHK_SR_DEV: &str = "CHK-SR-02";
const CHK_SR_DECLARED: &str = "CHK-SR-03";
const CHK_AR_WORDS: &str = "CHK-AR-01";
const CHK_AR_SUM: &str = "CHK-AR-02";
const CHK_AR_ITEMS: &str = "CHK-AR-03";
const CHK_BD_AMOUNT: &str = "CHK-BD-01";
const CHK_BD_FORM: &str = "CHK-BD-02";
const CHK_DT_VALIDITY: &str = "CHK-DT-01";
const CHK_DT_ORDER: &str = "CHK-DT-02";
const CHK_RJ_CAP: &str = "CHK-RJ-01";
const CHK_RJ_BOND: &str = "CHK-RJ-02";
const CHK_RJ_VALIDITY: &str = "CHK-RJ-03";
const CHK_RJ_STAR: &str = "CHK-RJ-04";
const CHK_PC_LOW: &str = "CHK-PC-01";

const CITE_87_OPEN: &str = "《政府采购货物和服务招标投标管理办法》第三十九条";
const CITE_87_VALIDITY: &str = "《政府采购货物和服务招标投标管理办法》第二十三条";
const CITE_87_PRICE_FIX: &str = "《政府采购货物和服务招标投标管理办法》第五十九条";
const CITE_87_LOW_PRICE: &str = "《政府采购货物和服务招标投标管理办法》第六十条";
const CITE_87_INVALID: &str = "《政府采购货物和服务招标投标管理办法》第六十三条";
const CITE_IMPL_REJECT: &str = "《招标投标法实施条例》第五十一条";

fn re_law() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^《([^《》]+)》(第[0-9一二三四五六七八九十百]+条)$").unwrap())
}
fn re_clause() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[QSR][0-9]+$").unwrap())
}
fn re_star_value() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"([0-9]+)\s*(个月|日内|天内|小时|分钟|天|日)").unwrap())
}
fn re_year() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(20[0-9]{2})年").unwrap())
}
fn re_at_least() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"至少\s*([0-9]+)\s*个").unwrap())
}
fn re_latin() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z][A-Za-z0-9]*").unwrap())
}
fn re_cap() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"人民币\s*([0-9][0-9,]*)\.([0-9]{2})\s*元").unwrap())
}

// --------------------------------------------------------------------- IR models

#[derive(Clone)]
struct Evidence {
    section: Option<String>,
    quote: Option<String>,
    line: JsonValue,
}

impl Evidence {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("section", opt_json(&self.section)),
            ("quote", opt_json(&self.quote)),
            ("line", self.line.clone()),
        ])
    }
}

fn opt_json(o: &Option<String>) -> JsonValue {
    match o {
        Some(s) => JsonValue::str(s.clone()),
        None => JsonValue::Null,
    }
}

#[derive(Clone)]
struct Qualification {
    item_id: String,
    requirement: String,
    category: String,
    level: Option<String>,
    valid_until: Option<String>,
    evidence: Option<Evidence>,
}

#[derive(Clone)]
struct StarClause {
    item_id: String,
    marker: String,
    text: String,
    evidence: Option<Evidence>,
}

#[derive(Clone)]
struct StarResponse {
    star_id: String,
    quote: Option<String>,
    deviation: Option<String>,
}

#[derive(Clone)]
struct RejectionClause {
    item_id: String,
    text: String,
}

#[derive(Clone)]
struct Bond {
    amount: Option<f64>,
    forms: Vec<String>,
}

#[derive(Clone, Default)]
struct KeyDates {
    submit_deadline: Option<String>,
    open_time: Option<String>,
    validity_days: Option<i64>,
}

#[derive(Clone)]
struct PriceItem {
    amount: Option<f64>,
}

#[derive(Clone)]
struct Prices {
    total_words: Option<String>,
    total_number: Option<f64>,
    items: Vec<PriceItem>,
    items_sum: Option<f64>,
}

#[derive(Clone)]
struct PersonItem {
    cert_name: Option<String>,
}

#[derive(Clone)]
struct PerfItem {
    date: Option<String>,
}

#[derive(Clone)]
struct TenderCard {
    qualifications: Vec<Qualification>,
    star_clauses: Vec<StarClause>,
    bond: Option<Bond>,
    key_dates: KeyDates,
    rejection_clauses: Vec<RejectionClause>,
}

#[derive(Clone)]
struct BidCard {
    qualifications: Vec<Qualification>,
    star_responses: Vec<StarResponse>,
    prices: Option<Prices>,
    bond_response: Option<Bond>,
    key_dates: KeyDates,
    personnel: Vec<PersonItem>,
    performance: Vec<PerfItem>,
}

// --------------------------------------------------------------------- parsing

fn opt_str(v: Option<&JsonValue>) -> Option<String> {
    match v {
        None | Some(JsonValue::Null) => None,
        Some(other) => Some(py_str(other)),
    }
}

fn text_field(v: Option<&JsonValue>) -> String {
    match v {
        None => String::new(),
        Some(x) => py_str(x),
    }
}

fn opt_f64(v: Option<&JsonValue>) -> Option<f64> {
    match v {
        Some(JsonValue::Int(i)) => Some(*i as f64),
        Some(JsonValue::BigInt(s)) => s.parse().ok(),
        Some(JsonValue::Float(f)) => Some(*f),
        _ => None,
    }
}

fn opt_int(v: Option<&JsonValue>) -> Option<i64> {
    match v {
        Some(JsonValue::Int(i)) => Some(*i),
        Some(JsonValue::BigInt(s)) => s.parse().ok(),
        _ => None,
    }
}

fn parse_evidence(v: Option<&JsonValue>) -> Result<Option<Evidence>, OrganError> {
    let Some(v) = v else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("Evidence 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(Some(Evidence {
        section: opt_str(v.get("section")),
        quote: opt_str(v.get("quote")),
        line: v.get("line").cloned().unwrap_or(JsonValue::Null),
    }))
}

fn parse_list<T>(
    v: Option<&JsonValue>,
    build: fn(&JsonValue) -> Result<T, OrganError>,
) -> Result<Vec<T>, OrganError> {
    let Some(v) = v else { return Ok(vec![]) };
    if v.is_null() {
        return Ok(vec![]);
    }
    let Some(arr) = v.as_array() else {
        return Err(OrganError::input(
            "TypeError",
            format!("list 期望数组，得到 {}", v.type_name()),
        ));
    };
    let mut out = vec![];
    for item in arr {
        if item.is_null() {
            continue;
        }
        out.push(build(item)?);
    }
    Ok(out)
}

fn parse_qualification(v: &JsonValue) -> Result<Qualification, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("Qualification 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(Qualification {
        item_id: text_field(v.get("item_id")),
        requirement: text_field(v.get("requirement")),
        category: match v.get("category") {
            None => "other".to_string(),
            Some(x) => py_str(x),
        },
        level: opt_str(v.get("level")),
        valid_until: opt_str(v.get("valid_until")),
        evidence: parse_evidence(v.get("evidence"))?,
    })
}

fn parse_star_clause(v: &JsonValue) -> Result<StarClause, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("StarClause 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(StarClause {
        item_id: text_field(v.get("item_id")),
        marker: match v.get("marker") {
            None => "★".to_string(),
            Some(x) => py_str(x),
        },
        text: text_field(v.get("text")),
        evidence: parse_evidence(v.get("evidence"))?,
    })
}

fn parse_star_response(v: &JsonValue) -> Result<StarResponse, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("StarResponse 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(StarResponse {
        star_id: text_field(v.get("star_id")),
        quote: opt_str(v.get("quote")),
        deviation: opt_str(v.get("deviation")),
    })
}

fn parse_rejection_clause(v: &JsonValue) -> Result<RejectionClause, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("RejectionClause 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(RejectionClause {
        item_id: text_field(v.get("item_id")),
        text: text_field(v.get("text")),
    })
}

fn parse_bond(v: Option<&JsonValue>) -> Result<Option<Bond>, OrganError> {
    let Some(v) = v else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("Bond 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(Some(Bond {
        amount: opt_f64(v.get("amount")),
        forms: v
            .get("forms")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default(),
    }))
}

fn parse_key_dates(v: Option<&JsonValue>) -> Result<KeyDates, OrganError> {
    let Some(v) = v else {
        return Ok(KeyDates::default());
    };
    if v.is_null() {
        return Ok(KeyDates::default());
    }
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("KeyDates 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(KeyDates {
        submit_deadline: opt_str(v.get("submit_deadline")),
        open_time: opt_str(v.get("open_time")),
        validity_days: opt_int(v.get("validity_days")),
    })
}

fn parse_price_item(v: &JsonValue) -> Result<PriceItem, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("PriceItem 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(PriceItem {
        amount: opt_f64(v.get("amount")),
    })
}

fn parse_prices(v: Option<&JsonValue>) -> Result<Option<Prices>, OrganError> {
    let Some(v) = v else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("Prices 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(Some(Prices {
        total_words: opt_str(v.get("total_words")),
        total_number: opt_f64(v.get("total_number")),
        items: parse_list(v.get("items"), parse_price_item)?,
        items_sum: opt_f64(v.get("items_sum")),
    }))
}

fn parse_person_item(v: &JsonValue) -> Result<PersonItem, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("PersonItem 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(PersonItem {
        cert_name: opt_str(v.get("cert_name")),
    })
}

fn parse_perf_item(v: &JsonValue) -> Result<PerfItem, OrganError> {
    if v.as_object().is_none() {
        return Err(OrganError::input(
            "TypeError",
            format!("PerfItem 期望 dict，得到 {}", v.type_name()),
        ));
    }
    Ok(PerfItem {
        date: opt_str(v.get("date")),
    })
}

fn parse_tender(v: &JsonValue) -> Result<TenderCard, OrganError> {
    Ok(TenderCard {
        qualifications: parse_list(v.get("qualifications"), parse_qualification)?,
        star_clauses: parse_list(v.get("star_clauses"), parse_star_clause)?,
        bond: parse_bond(v.get("bond"))?,
        key_dates: parse_key_dates(v.get("key_dates"))?,
        rejection_clauses: parse_list(v.get("rejection_clauses"), parse_rejection_clause)?,
    })
}

fn parse_bid(v: &JsonValue) -> Result<BidCard, OrganError> {
    Ok(BidCard {
        qualifications: parse_list(v.get("qualifications"), parse_qualification)?,
        star_responses: parse_list(v.get("star_responses"), parse_star_response)?,
        prices: parse_prices(v.get("prices"))?,
        bond_response: parse_bond(v.get("bond_response"))?,
        key_dates: parse_key_dates(v.get("key_dates"))?,
        personnel: parse_list(v.get("personnel"), parse_person_item)?,
        performance: parse_list(v.get("performance"), parse_perf_item)?,
    })
}

// --------------------------------------------------------------------- amounts

fn thousands(n: i64) -> String {
    let s = n.to_string();
    let len = s.len();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn render_amount(yuan: f64) -> Result<String, OrganError> {
    let cents = (yuan * 100.0).round_ties_even() as i64;
    if cents < 0 {
        return Err(OrganError::value_error(format!(
            "金额不能为负: {}",
            py_float_repr(yuan)
        )));
    }
    let whole = cents / 100;
    let frac = cents % 100;
    Ok(format!("￥{}.{:02}", thousands(whole), frac))
}

fn words_to_amount(text: &str) -> Result<f64, String> {
    let digit_of = |ch: char| -> Option<i64> {
        "零壹贰叁肆伍陆柒捌玖"
            .chars()
            .position(|c| c == ch)
            .map(|i| i as i64)
    };
    let unit_of = |ch: char| -> Option<i64> {
        match ch {
            '拾' => Some(10),
            '佰' => Some(100),
            '仟' => Some(1000),
            _ => None,
        }
    };
    let group_of = |ch: char| -> Option<i64> {
        match ch {
            '万' => Some(10_000),
            '亿' => Some(100_000_000),
            _ => None,
        }
    };
    let mut group: i64 = 0;
    let mut completed: i64 = 0;
    let mut yuan: Option<i64> = None;
    let mut jiao: f64 = 0.0;
    let mut fen: f64 = 0.0;
    let mut digit: Option<i64> = None;
    for ch in text.chars() {
        if let Some(d) = digit_of(ch) {
            digit = Some(d);
        } else if let Some(u) = unit_of(ch) {
            group += digit.unwrap_or(1) * u;
            digit = None;
        } else if let Some(g) = group_of(ch) {
            group = (group + digit.unwrap_or(0)) * g;
            completed += group;
            group = 0;
            digit = None;
        } else if ch == '元' {
            yuan = Some(completed + group + digit.unwrap_or(0));
            group = 0;
            digit = None;
        } else if ch == '角' {
            jiao = digit.unwrap_or(0) as f64 / 10.0;
            digit = None;
        } else if ch == '分' {
            fen = digit.unwrap_or(0) as f64 / 100.0;
            digit = None;
        } else if ch == '零' {
            digit = None;
        } else if ch == '整' {
            // keep pending digit
        } else {
            return Err(format!(
                "大写金额含规范外字符: {} in {}",
                py_repr_str(&ch.to_string()),
                py_repr_str(text)
            ));
        }
    }
    let yuan_val = match yuan {
        None => completed + group + digit.unwrap_or(0),
        Some(y) => {
            if digit.is_some() || group != 0 {
                return Err(format!("元后残留未挂接数字: {}", py_repr_str(text)));
            }
            y
        }
    };
    Ok(yuan_val as f64 + jiao + fen)
}

// --------------------------------------------------------------------- checker

struct RawFinding {
    check_id: String,
    status: &'static str,
    risk_level: &'static str,
    message: String,
    basis: Vec<String>,
    evidence: Vec<Evidence>,
}

struct Checker {
    tender: TenderCard,
    bid: Option<BidCard>,
    findings: Vec<RawFinding>,
    bond_flag: bool,
    validity_flag: bool,
    star_rejection: bool,
}

fn level_rank(level: &str) -> Option<i32> {
    match level {
        "C" => Some(1),
        "CC" => Some(2),
        "CCC" => Some(3),
        "B" => Some(4),
        "BB" => Some(5),
        "BBB" => Some(6),
        "A" => Some(7),
        "AA" => Some(8),
        "AAA" => Some(9),
        _ => None,
    }
}

fn star_value(text: Option<&str>) -> Option<(i64, String)> {
    let text = text.unwrap_or("");
    let caps: Vec<(i64, String)> = re_star_value()
        .captures_iter(text)
        .map(|c| {
            (
                c.get(1).unwrap().as_str().parse::<i64>().unwrap_or(0),
                c.get(2).unwrap().as_str().to_string(),
            )
        })
        .collect();
    if caps.len() != 1 {
        return None;
    }
    Some(caps.into_iter().next().unwrap())
}

fn star_violated(clause_text: &str, required: i64, actual: i64) -> bool {
    let floor = clause_text.contains("不少于") || clause_text.contains("不低于");
    let ceil = clause_text.contains("不超过")
        || clause_text.contains("不高于")
        || clause_text.contains("日内");
    if floor && !ceil {
        return actual < required;
    }
    if ceil && !floor {
        return actual > required;
    }
    false
}

impl Checker {
    fn new(tender: TenderCard, bid: Option<BidCard>) -> Checker {
        Checker {
            tender,
            bid,
            findings: vec![],
            bond_flag: false,
            validity_flag: false,
            star_rejection: false,
        }
    }

    fn emit(
        &mut self,
        check_id: &str,
        status: &'static str,
        risk_level: &'static str,
        basis: Vec<String>,
        message: String,
        evidence: Vec<Option<Evidence>>,
    ) {
        self.findings.push(RawFinding {
            check_id: check_id.to_string(),
            status,
            risk_level,
            message,
            basis,
            evidence: evidence.into_iter().flatten().collect(),
        });
    }

    fn rejection_clause(&self, keywords: &[&str]) -> Option<RejectionClause> {
        self.tender
            .rejection_clauses
            .iter()
            .find(|row| keywords.iter().any(|kw| row.text.contains(*kw)))
            .cloned()
    }

    fn price_cap(&self) -> Option<f64> {
        let clause = self.rejection_clause(&["最高限价"])?;
        let caps = re_cap().captures(&clause.text)?;
        let g1 = caps.get(1).unwrap().as_str().replace(',', "");
        let g2 = caps.get(2).unwrap().as_str();
        format!("{}.{}", g1, g2).parse::<f64>().ok()
    }

    fn qual_evidence(
        &self,
        tender_row: &Qualification,
        bid_row: Option<&Qualification>,
    ) -> Vec<Option<Evidence>> {
        let mut ev = vec![];
        if let Some(b) = bid_row {
            if b.evidence.is_some() {
                ev.push(b.evidence.clone());
            }
        }
        if tender_row.evidence.is_some() {
            ev.push(tender_row.evidence.clone());
        }
        ev
    }

    // ---------------------------------------------------------------- tender side

    fn check_tender_dates(&mut self) {
        let dates = self.tender.key_dates.clone();
        if let (Some(open), Some(deadline)) = (
            dates.open_time.as_deref().filter(|s| !s.is_empty()),
            dates.submit_deadline.as_deref().filter(|s| !s.is_empty()),
        ) {
            if open < deadline {
                self.emit(
                    CHK_DT_ORDER,
                    STATUS_NONCONFORM,
                    "mid",
                    vec![CITE_87_OPEN.to_string()],
                    format!("开标时间 {} 早于投标文件递交截止时间 {}", open, deadline),
                    vec![],
                );
            }
        }
    }

    // ---------------------------------------------------------------- qualifications

    fn check_qualifications(&mut self) {
        let mut bid_rows: BTreeMap<String, Qualification> = BTreeMap::new();
        if let Some(b) = &self.bid {
            for row in &b.qualifications {
                bid_rows.insert(row.item_id.clone(), row.clone());
            }
        }
        let rows = self.tender.qualifications.clone();
        for tender_row in &rows {
            let bid_row = bid_rows.get(&tender_row.item_id).cloned();
            if tender_row.category == "qualification" || tender_row.category == "finance" {
                let Some(brow) = bid_row else {
                    let ev = self.qual_evidence(tender_row, None);
                    self.emit(
                        CHK_Q_MISSING,
                        STATUS_NONCONFORM,
                        "high",
                        vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                        format!(
                            "资格证明材料缺失：招标文件{}要求「{}」，投标文件未提供对应证明材料",
                            tender_row.item_id, tender_row.requirement
                        ),
                        ev,
                    );
                    continue;
                };
                self.check_qual_validity(tender_row, &brow);
                if tender_row
                    .level
                    .as_deref()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
                {
                    self.check_qual_level(tender_row, &brow);
                }
            } else if tender_row.category == "performance" {
                self.check_performance(tender_row);
            } else if tender_row.category == "personnel" {
                self.check_personnel(tender_row);
            }
        }
    }

    fn check_qual_validity(&mut self, tender_row: &Qualification, bid_row: &Qualification) {
        let Some(bid_valid) = bid_row.valid_until.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let submit = self
            .tender
            .key_dates
            .submit_deadline
            .clone()
            .unwrap_or_default();
        let mut deadline: Option<String> = if submit.is_empty() {
            None
        } else {
            Some(submit.chars().take(10).collect())
        };
        if let Some(tv) = tender_row.valid_until.as_deref().filter(|s| !s.is_empty()) {
            if deadline.is_none() || tv < deadline.as_deref().unwrap_or("") {
                deadline = Some(tv.to_string());
            }
        }
        if let Some(dl) = deadline {
            if bid_valid < dl.as_str() {
                let ev = self.qual_evidence(tender_row, Some(bid_row));
                self.emit(
                    CHK_Q_EXPIRED,
                    STATUS_NONCONFORM,
                    "high",
                    vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                    format!(
                        "{} 证明材料有效期至 {}，早于要求的生效截止 {}",
                        tender_row.item_id, bid_valid, dl
                    ),
                    ev,
                );
            }
        }
    }

    fn check_qual_level(&mut self, tender_row: &Qualification, bid_row: &Qualification) {
        let required = tender_row.level.clone().unwrap_or_default();
        let held_opt = bid_row.level.clone();
        let Some(held) = held_opt else {
            let ev = self.qual_evidence(tender_row, Some(bid_row));
            self.emit(
                CHK_Q_LEVEL,
                STATUS_NONCONFORM,
                "mid",
                vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                format!(
                    "{} 要求资质等级 {}，投标文件未提供等级信息",
                    tender_row.item_id, required
                ),
                ev,
            );
            return;
        };
        let insufficient = match (level_rank(&required), level_rank(&held)) {
            (Some(r), Some(h)) => h < r,
            _ => held != required,
        };
        if insufficient {
            let ev = self.qual_evidence(tender_row, Some(bid_row));
            self.emit(
                CHK_Q_LEVEL,
                STATUS_NONCONFORM,
                "mid",
                vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                format!(
                    "{} 资质等级 {} 低于要求的 {}",
                    tender_row.item_id, held, required
                ),
                ev,
            );
        }
    }

    fn check_performance(&mut self, tender_row: &Qualification) {
        let performance = self
            .bid
            .as_ref()
            .map(|b| b.performance.clone())
            .unwrap_or_default();
        let need: i64 = re_at_least()
            .captures(&tender_row.requirement)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(1);
        if performance.is_empty() {
            self.emit(
                CHK_Q_PERF,
                STATUS_NONCONFORM,
                "high",
                vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                format!(
                    "未提供类似项目业绩（招标文件{}要求：{}）",
                    tender_row.item_id, tender_row.requirement
                ),
                vec![],
            );
            return;
        }
        if let Some(y) = re_year().captures(&tender_row.requirement) {
            let year_str = y.get(1).unwrap().as_str().to_string();
            let since = format!("{}-01-01", year_str);
            let valid = performance
                .iter()
                .filter(|item| item.date.as_deref().unwrap_or("") >= since.as_str())
                .count();
            if (valid as i64) < need {
                self.emit(
                    CHK_Q_PERF,
                    STATUS_NONCONFORM,
                    "high",
                    vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                    format!(
                        "类似业绩签订日期早于 {} 的超出允许数量：{} 要求 {}年以来至少 {} 个，仅 {} 个符合",
                        since, tender_row.item_id, year_str, need, valid
                    ),
                    vec![],
                );
            }
        }
    }

    fn check_personnel(&mut self, tender_row: &Qualification) {
        let people = self
            .bid
            .as_ref()
            .map(|b| b.personnel.clone())
            .unwrap_or_default();
        if people.is_empty() {
            self.emit(
                CHK_Q_PERSONNEL,
                STATUS_NONCONFORM,
                "high",
                vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                format!(
                    "未提供拟投入人员信息（招标文件{}要求：{}）",
                    tender_row.item_id, tender_row.requirement
                ),
                vec![],
            );
            return;
        }
        let tokens: Vec<String> = re_latin()
            .find_iter(&tender_row.requirement)
            .map(|m| m.as_str().to_string())
            .collect();
        for token in tokens {
            let found = people
                .iter()
                .any(|p| p.cert_name.as_deref().unwrap_or("").contains(&token));
            if !found {
                self.emit(
                    CHK_Q_PERSONNEL,
                    STATUS_NONCONFORM,
                    "high",
                    vec![tender_row.item_id.clone(), CITE_87_INVALID.to_string()],
                    format!(
                        "未提供「{}」人员证书（招标文件{}要求：{}）",
                        token, tender_row.item_id, tender_row.requirement
                    ),
                    vec![],
                );
            }
        }
    }

    // ---------------------------------------------------------------- star clauses

    fn check_star_responses(&mut self) {
        let Some(bid) = self.bid.clone() else { return };
        let mut by_id: BTreeMap<String, StarResponse> = BTreeMap::new();
        for row in &bid.star_responses {
            by_id.insert(row.star_id.clone(), row.clone());
        }
        let clauses = self.tender.star_clauses.clone();
        for clause in &clauses {
            let Some(response) = by_id.get(&clause.item_id) else {
                self.star_missing(clause);
                continue;
            };
            let Some(required) = star_value(Some(&clause.text)) else {
                continue;
            };
            let Some(actual) = star_value(response.quote.as_deref()) else {
                continue;
            };
            if required.1 != actual.1 {
                continue;
            }
            if !star_violated(&clause.text, required.0, actual.0) {
                continue;
            }
            let declared = match &response.deviation {
                Some(d) if !d.is_empty() => py_strip(d) != "无偏离",
                _ => false,
            };
            if clause.marker == "★" {
                self.star_rejection = true;
                let detail = if !declared {
                    "，且商务偏差表声明无偏离"
                } else {
                    ""
                };
                self.emit(
                    CHK_SR_DEV,
                    STATUS_NONCONFORM,
                    "high",
                    vec![clause.item_id.clone()],
                    format!(
                        "★条款{}响应值 {}{} 不满足要求值 {}{}{}（{}）",
                        clause.item_id,
                        actual.0,
                        actual.1,
                        required.0,
                        required.1,
                        detail,
                        clause.text
                    ),
                    vec![clause.evidence.clone()],
                );
            } else if declared {
                self.emit(
                    CHK_SR_DECLARED,
                    STATUS_MANUAL,
                    "low",
                    vec![clause.item_id.clone()],
                    format!(
                        "▲条款{}响应值 {}{} 偏离要求值 {}{}，已声明负偏离，是否接受提请人工确认（{}）",
                        clause.item_id, actual.0, actual.1, required.0, required.1, clause.text
                    ),
                    vec![clause.evidence.clone()],
                );
            } else {
                self.emit(
                    CHK_SR_DEV,
                    STATUS_NONCONFORM,
                    "mid",
                    vec![clause.item_id.clone()],
                    format!(
                        "▲条款{}响应值 {}{} 偏离要求值 {}{}，商务偏差表仍声明无偏离（{}）",
                        clause.item_id, actual.0, actual.1, required.0, required.1, clause.text
                    ),
                    vec![clause.evidence.clone()],
                );
            }
        }
    }

    fn star_missing(&mut self, clause: &StarClause) {
        if clause.marker == "★" {
            self.star_rejection = true;
            self.emit(
                CHK_SR_MISSING,
                STATUS_NONCONFORM,
                "high",
                vec![clause.item_id.clone()],
                format!("★条款{}未响应（{}）", clause.item_id, clause.text),
                vec![clause.evidence.clone()],
            );
        } else {
            self.emit(
                CHK_SR_MISSING,
                STATUS_NONCONFORM,
                "mid",
                vec![clause.item_id.clone()],
                format!("▲条款{}未响应（{}）", clause.item_id, clause.text),
                vec![clause.evidence.clone()],
            );
        }
    }

    // ---------------------------------------------------------------- arithmetic

    fn check_arithmetic(&mut self) -> Result<(), OrganError> {
        let Some(prices) = self.bid.as_ref().and_then(|b| b.prices.clone()) else {
            return Ok(());
        };
        if let (Some(words), Some(total_number)) = (
            prices.total_words.as_deref().filter(|s| !s.is_empty()),
            prices.total_number,
        ) {
            if let Ok(wv) = words_to_amount(words) {
                if (wv - total_number).abs() > AMT_EPS {
                    self.emit(
                        CHK_AR_WORDS,
                        STATUS_NONCONFORM,
                        "high",
                        vec![CITE_87_PRICE_FIX.to_string()],
                        format!(
                            "大写金额（{}）与小写金额（{}）不一致",
                            words,
                            render_amount(total_number)?
                        ),
                        vec![],
                    );
                }
            }
        }
        if let (Some(items_sum), Some(total_number)) = (prices.items_sum, prices.total_number) {
            if (items_sum - total_number).abs() > AMT_EPS {
                self.emit(
                    CHK_AR_SUM,
                    STATUS_NONCONFORM,
                    "high",
                    vec![CITE_87_PRICE_FIX.to_string()],
                    format!(
                        "分项合计（{}）与投标总价（{}）不一致",
                        render_amount(items_sum)?,
                        render_amount(total_number)?
                    ),
                    vec![],
                );
            }
        }
        if !prices.items.is_empty() {
            if let Some(items_sum) = prices.items_sum {
                let items_total: f64 = prices
                    .items
                    .iter()
                    .fold(0.0, |acc, item| acc + item.amount.unwrap_or(0.0));
                if (items_total - items_sum).abs() > AMT_EPS {
                    self.emit(
                        CHK_AR_ITEMS,
                        STATUS_NONCONFORM,
                        "high",
                        vec![CITE_87_PRICE_FIX.to_string()],
                        format!(
                            "分项明细合计（{}）与分项合计（{}）不一致",
                            render_amount(items_total)?,
                            render_amount(items_sum)?
                        ),
                        vec![],
                    );
                }
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- bond

    fn check_bond(&mut self) -> Result<(), OrganError> {
        let required = self.tender.bond.clone();
        let response = self.bid.as_ref().and_then(|b| b.bond_response.clone());
        let (Some(required), Some(response)) = (required, response) else {
            return Ok(());
        };
        let clause = self.rejection_clause(&["保证金"]);
        let mut basis = vec![];
        if let Some(c) = &clause {
            basis.push(c.item_id.clone());
        }
        basis.push(CITE_87_INVALID.to_string());
        if let (Some(ramt), Some(reqamt)) = (response.amount, required.amount) {
            if ramt < reqamt - AMT_EPS {
                self.bond_flag = true;
                self.emit(
                    CHK_BD_AMOUNT,
                    STATUS_NONCONFORM,
                    "mid",
                    basis.clone(),
                    format!(
                        "投标保证金 {} 低于要求的 {}",
                        render_amount(ramt)?,
                        render_amount(reqamt)?
                    ),
                    vec![],
                );
            }
        }
        if !response.forms.is_empty() {
            let invalid: Vec<&str> = response
                .forms
                .iter()
                .filter(|form| !required.forms.contains(form))
                .map(|f| f.as_str())
                .collect();
            if !invalid.is_empty() {
                self.bond_flag = true;
                self.emit(
                    CHK_BD_FORM,
                    STATUS_NONCONFORM,
                    "mid",
                    basis.clone(),
                    format!(
                        "保证金缴纳形式「{}」不在允许形式（{}）内",
                        invalid.join("、"),
                        required.forms.join("、")
                    ),
                    vec![],
                );
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- dates

    fn check_dates(&mut self) {
        let required = self.tender.key_dates.validity_days;
        let actual = self.bid.as_ref().and_then(|b| b.key_dates.validity_days);
        let clause = self.rejection_clause(&["有效期"]);
        if let (Some(req), Some(act), Some(cl)) = (required, actual, clause) {
            if req != 0 && act < req {
                self.validity_flag = true;
                self.emit(
                    CHK_DT_VALIDITY,
                    STATUS_NONCONFORM,
                    "mid",
                    vec![cl.item_id.clone(), CITE_87_VALIDITY.to_string()],
                    format!(
                        "投标有效期 {} 日历天，不足要求的 {} 日历天（{}）",
                        act, req, cl.item_id
                    ),
                    vec![],
                );
            }
        }
    }

    // ---------------------------------------------------------------- rejections

    fn check_rejections(&mut self) -> Result<(), OrganError> {
        self.check_over_cap()?;
        self.check_implied_bond();
        self.check_implied_validity();
        self.check_implied_star();
        Ok(())
    }

    fn check_over_cap(&mut self) -> Result<(), OrganError> {
        let cap = self.price_cap();
        let prices = self.bid.as_ref().and_then(|b| b.prices.clone());
        let Some(prices) = prices else { return Ok(()) };
        let Some(total) = prices.total_number else {
            return Ok(());
        };
        let Some(cap) = cap else { return Ok(()) };
        if total > cap + AMT_EPS {
            if let Some(clause) = self.rejection_clause(&["最高限价"]) {
                self.emit(
                    CHK_RJ_CAP,
                    STATUS_NONCONFORM,
                    "high",
                    vec![
                        clause.item_id.clone(),
                        CITE_87_INVALID.to_string(),
                        CITE_IMPL_REJECT.to_string(),
                    ],
                    format!(
                        "投标总价 {} 超过最高限价 {}，按 {} 投标无效",
                        render_amount(total)?,
                        render_amount(cap)?,
                        clause.item_id
                    ),
                    vec![],
                );
            }
        }
        Ok(())
    }

    fn check_implied_bond(&mut self) {
        if !self.bond_flag {
            return;
        }
        if let Some(clause) = self.rejection_clause(&["保证金"]) {
            self.emit(
                CHK_RJ_BOND,
                STATUS_NONCONFORM,
                "high",
                vec![clause.item_id.clone(), CITE_87_INVALID.to_string()],
                format!(
                    "未按要求提交投标保证金，命中否决条款{}（{}）",
                    clause.item_id, clause.text
                ),
                vec![],
            );
        }
    }

    fn check_implied_validity(&mut self) {
        if !self.validity_flag {
            return;
        }
        if let Some(clause) = self.rejection_clause(&["有效期"]) {
            self.emit(
                CHK_RJ_VALIDITY,
                STATUS_NONCONFORM,
                "high",
                vec![clause.item_id.clone()],
                format!(
                    "投标有效期不足，命中否决条款{}（{}）",
                    clause.item_id, clause.text
                ),
                vec![],
            );
        }
    }

    fn check_implied_star(&mut self) {
        if !self.star_rejection {
            return;
        }
        if let Some(clause) = self.rejection_clause(&["★"]) {
            self.emit(
                CHK_RJ_STAR,
                STATUS_NONCONFORM,
                "high",
                vec![clause.item_id.clone(), CITE_IMPL_REJECT.to_string()],
                format!(
                    "★条款不满足或未响应，命中否决条款{}（{}）",
                    clause.item_id, clause.text
                ),
                vec![],
            );
        }
    }

    // ---------------------------------------------------------------- price hint

    fn check_price_hint(&mut self) -> Result<(), OrganError> {
        let cap = self.price_cap();
        let prices = self.bid.as_ref().and_then(|b| b.prices.clone());
        let Some(prices) = prices else { return Ok(()) };
        let Some(total) = prices.total_number else {
            return Ok(());
        };
        let Some(cap) = cap else { return Ok(()) };
        let ratio = 0.8f64;
        let clause = self.rejection_clause(&["最高限价"]);
        let mut basis = vec![CITE_87_LOW_PRICE.to_string()];
        if let Some(c) = &clause {
            basis.push(c.item_id.clone());
        }
        if total < ratio * cap - AMT_EPS {
            self.emit(
                CHK_PC_LOW,
                STATUS_MANUAL,
                "low",
                basis,
                format!(
                    "投标总价 {} 低于最高限价的 {:.0}%，存在低于成本报价嫌疑，提请人工复核",
                    render_amount(total)?,
                    ratio * 100.0
                ),
                vec![],
            );
        }
        Ok(())
    }
}

fn run_checks(tender: &TenderCard, bid: &BidCard) -> Result<Vec<RawFinding>, OrganError> {
    let mut c = Checker::new(tender.clone(), Some(bid.clone()));
    c.check_qualifications();
    c.check_star_responses();
    c.check_arithmetic()?;
    c.check_bond()?;
    c.check_dates();
    c.check_rejections()?;
    c.check_price_hint()?;
    Ok(c.findings)
}

fn run_tender_checks(tender: &TenderCard) -> Vec<RawFinding> {
    let mut c = Checker::new(tender.clone(), None);
    c.check_tender_dates();
    c.findings
}

// --------------------------------------------------------------------- findings

fn anchor_for(basis: &Basis, entries: &[String]) -> Result<Option<Clause>, OrganError> {
    for entry in entries {
        let Some(caps) = re_law().captures(entry) else {
            continue;
        };
        let law = caps.get(1).unwrap().as_str();
        let article = caps.get(2).unwrap().as_str();
        let prefix = match law {
            "政府采购货物和服务招标投标管理办法" => "87-order",
            "招标投标法实施条例" => "impl-reg",
            "中华人民共和国招标投标法" => "tender-law",
            _ => continue,
        };
        let clause_id = format!("{}:{}", prefix, article);
        if basis.clause(&clause_id).is_some() {
            return Ok(Some(basis.anchor(&clause_id)?.clone()));
        }
    }
    for entry in entries {
        if re_clause().is_match(entry) && basis.clause(CLAUSE_TENDER_CLAUSE).is_some() {
            return Ok(Some(basis.anchor(CLAUSE_TENDER_CLAUSE)?.clone()));
        }
    }
    Ok(None)
}

fn to_findings(raw: &[RawFinding], basis: &Basis) -> Result<(Vec<Finding>, i64), OrganError> {
    let mut findings: Vec<Finding> = vec![];
    let mut sequence: BTreeMap<String, i64> = BTreeMap::new();
    let mut blocked = 0i64;
    for f in raw {
        let check_id = if f.check_id.is_empty() {
            "CHK-UNKNOWN".to_string()
        } else {
            f.check_id.clone()
        };
        let counter = sequence.entry(check_id.clone()).or_insert(0);
        *counter += 1;
        let rule_id = format!("{}#{}", check_id, *counter);
        let mut verdict = match f.status {
            STATUS_NONCONFORM => FAIL,
            STATUS_MANUAL => NOT_APPLICABLE,
            STATUS_CONFORM => PASS,
            _ => NOT_APPLICABLE,
        };
        let anchor = anchor_for(basis, &f.basis)?;
        let mut message = f.message.clone();
        if verdict == FAIL {
            if anchor.is_none() {
                verdict = NOT_APPLICABLE;
                let joined = if f.basis.is_empty() {
                    "无".to_string()
                } else {
                    f.basis.join("、")
                };
                message = format!("{}（依据不可解析：{}；降级为待人工确认）", message, joined);
            } else {
                blocked += 1;
            }
        }
        let evidence_payload = JsonValue::Array(f.evidence.iter().map(|e| e.as_json()).collect());
        let basis_json =
            JsonValue::Array(f.basis.iter().map(|s| JsonValue::str(s.clone())).collect());
        let finding = Finding::new(rule_id, verdict, message, anchor.as_ref())
            .evidence("check_id", JsonValue::str(f.check_id.clone()))
            .evidence("status", JsonValue::str(f.status))
            .evidence("risk_level", JsonValue::str(f.risk_level))
            .evidence("basis", basis_json)
            .evidence("evidence", evidence_payload);
        findings.push(finding);
    }
    Ok((findings, blocked))
}

fn summary_finding(raw: &[RawFinding], blocked: i64, basis: &Basis) -> Result<Finding, OrganError> {
    let manual = raw.iter().filter(|f| f.status == STATUS_MANUAL).count() as i64;
    let conform = raw.iter().filter(|f| f.status == STATUS_CONFORM).count() as i64;
    let anchor = basis.anchor(CLAUSE_RULE_PACK)?;
    let message = if !raw.is_empty() {
        format!(
            "校核完成：非符合结论 {} 条（不符合 {} / 待人工确认 {}）",
            raw.len(),
            blocked,
            manual
        )
    } else {
        "校核完成：未发现非符合结论".to_string()
    };
    Ok(Finding::new(
        RULE_REVIEW,
        if blocked > 0 { FAIL } else { PASS },
        message,
        Some(anchor),
    )
    .evidence("findings", JsonValue::int(raw.len() as i64))
    .evidence("blocking", JsonValue::int(blocked))
    .evidence("manual", JsonValue::int(manual))
    .evidence("conform", JsonValue::int(conform)))
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据知识库坐标 {} 核对，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    if subject.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    let Some(tender_val) = subject.get("tender").filter(|v| v.as_object().is_some()) else {
        return Err(OrganError::value_error("缺少 tender（参数卡对象）"));
    };
    let Some(bid_val) = subject.get("bid").filter(|v| v.as_object().is_some()) else {
        return Err(OrganError::value_error("缺少 bid（参数卡对象）"));
    };
    if let Some(dt) = subject.get("doc_text") {
        if !dt.is_null() && dt.as_str().is_none() {
            return Err(OrganError::value_error("doc_text 必须是字符串"));
        }
    }
    let tender = parse_tender(tender_val)?;
    let bid = parse_bid(bid_val)?;
    let mut raw: Vec<RawFinding> = vec![];
    raw.extend(run_tender_checks(&tender));
    raw.extend(run_checks(&tender, &bid)?);
    let (mut findings, blocked) = to_findings(&raw, basis)?;
    findings.push(summary_finding(&raw, blocked, basis)?);
    to_records(findings)
}
