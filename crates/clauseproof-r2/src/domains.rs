//! R2 domain adapters (port of r2/domains.py + adapters/income_tax.py + adapters/labor_entitlement.py).

use crate::canon::{
    is_safe_id_str, money, money_delta_str, money_str, py_repr_opt, py_repr_quote, sha256_hex_bytes,
};
use crate::{r2_contract, r2_input};
use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::pydec::PyDec;
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::sync::OnceLock;

pub const DOMAIN_IDS: [&str; 2] = ["income-tax", "labor-entitlement"];
pub const MONEY_QUANT: &str = "0.01";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Domain {
    IncomeTax,
    Labor,
}

fn ev<'a>(evidence: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    evidence.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn obj_ev<'a>(record: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    record.get("evidence").and_then(|e| e.get(key))
}

fn ev_str_default(v: Option<&JsonValue>, default: &str) -> String {
    match v {
        None => default.to_string(),
        Some(x) => py_str(x),
    }
}

fn truthy_opt(v: Option<&JsonValue>) -> bool {
    v.is_some_and(|x| x.truthy())
}

fn get_str_default(v: &JsonValue, key: &str, default: &str) -> String {
    match v.get(key) {
        None => default.to_string(),
        Some(x) => py_str(x),
    }
}

fn fact_value<'a>(facts: &'a [JsonValue], id: &str) -> &'a JsonValue {
    for f in facts {
        if f.get("fact_id").and_then(|v| v.as_str()) == Some(id) {
            return f.get("value").unwrap_or(&JsonValue::Null);
        }
    }
    &JsonValue::Null
}

fn fact_index(facts: &[JsonValue]) -> Vec<(&str, &JsonValue)> {
    let mut out = Vec::new();
    for f in facts {
        if f.as_object().is_none() {
            continue;
        }
        if let Some(id) = f.get("fact_id").and_then(|v| v.as_str()) {
            out.push((id, f));
        }
    }
    out
}

fn required_facts(domain: Domain) -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    match domain {
        Domain::IncomeTax => vec![
            ("FACT-MONTHLY-GROSS", "amount", Some("CNY")),
            ("FACT-MONTH-COUNT", "count", Some("months")),
            ("FACT-SPECIAL-DEDUCTION", "amount", Some("CNY")),
            ("FACT-CHILD-COUNT", "count", Some("persons")),
            ("FACT-CHILD-SHARE", "ratio", Some("ratio")),
            ("FACT-ELDERLY-ONLY-CHILD", "boolean", None),
        ],
        Domain::Labor => {
            let mut v: Vec<(&'static str, &'static str, Option<&'static str>)> = vec![
                ("FACT-HIRE-DATE", "date", None),
                ("FACT-TERMINATE-DATE", "date", None),
            ];
            const WAGES: [&str; 12] = [
                "FACT-WAGE-01",
                "FACT-WAGE-02",
                "FACT-WAGE-03",
                "FACT-WAGE-04",
                "FACT-WAGE-05",
                "FACT-WAGE-06",
                "FACT-WAGE-07",
                "FACT-WAGE-08",
                "FACT-WAGE-09",
                "FACT-WAGE-10",
                "FACT-WAGE-11",
                "FACT-WAGE-12",
            ];
            for w in WAGES {
                v.push((w, "amount", Some("CNY")));
            }
            v.extend([
                ("FACT-WORK-SYSTEM", "text", None),
                ("FACT-SERVICE-YEARS", "text", None),
                ("FACT-CONTRACT-SIGNED", "boolean", None),
                ("FACT-ANNUAL-LEAVE-TAKEN", "text", None),
                ("FACT-TERMINATION-GROUND", "text", None),
                ("FACT-NOTIFIED-30D", "boolean", None),
            ]);
            v
        }
    }
}

const LABOR_WAGES: [&str; 12] = [
    "FACT-WAGE-01",
    "FACT-WAGE-02",
    "FACT-WAGE-03",
    "FACT-WAGE-04",
    "FACT-WAGE-05",
    "FACT-WAGE-06",
    "FACT-WAGE-07",
    "FACT-WAGE-08",
    "FACT-WAGE-09",
    "FACT-WAGE-10",
    "FACT-WAGE-11",
    "FACT-WAGE-12",
];

fn labor_regions() -> &'static JsonValue {
    data::json_static("labor-entitlement", "regions.json")
}

fn labor_region_codes() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(items) = labor_regions().get("regions").and_then(|v| v.as_array()) {
        for entry in items {
            if let Some(code) = entry.get("code") {
                if code.truthy() {
                    out.push(py_str(code));
                }
            }
        }
    }
    out
}

pub fn short_region_name(code: &str) -> String {
    let mut name: Option<String> = None;
    if let Some(items) = labor_regions().get("regions").and_then(|v| v.as_array()) {
        for entry in items {
            if entry.get("code").and_then(|v| v.as_str()) == Some(code) {
                name = match entry.get("name") {
                    Some(v) if v.truthy() => Some(py_str(v)),
                    _ => None,
                };
                break;
            }
        }
    }
    let name = name.unwrap_or_else(|| code.to_string());
    for suffix in ["特别行政区", "自治区", "市", "省"] {
        let n_chars = name.chars().count();
        let s_chars = suffix.chars().count();
        if name.ends_with(suffix) && n_chars > s_chars {
            return name.chars().take(n_chars - s_chars).collect();
        }
    }
    name
}

fn is_region_code(v: Option<&JsonValue>) -> bool {
    match v {
        Some(JsonValue::Str(s)) => s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    }
}

pub fn safe_record_key(rule_id: &str, separator: &str) -> String {
    let mut characters: Vec<String> = Vec::new();
    for c in rule_id.chars() {
        if c.is_ascii_alphanumeric() {
            characters.push(c.to_ascii_lowercase().to_string());
        } else {
            characters.push(separator.to_string());
        }
    }
    let mut key: String = characters.concat();
    let trim_chars: &[char] = &['-', '_', '.'];
    key = key.trim_matches(trim_chars).to_string();
    for marker in ["--", "__", "-_", "_-"] {
        while key.contains(marker) {
            key = key.replace(marker, separator);
        }
    }
    if key.chars().count() > 64 {
        key = key
            .chars()
            .take(64)
            .collect::<String>()
            .trim_end_matches(trim_chars)
            .to_string();
    }
    if key.is_empty() || !is_safe_id_str(&key) {
        key = "record".to_string();
    }
    key
}

fn event_year(event: &JsonValue) -> i64 {
    let date = get_str_default(event, "event_date", "");
    let prefix: String = date.chars().take(4).collect();
    prefix.trim().parse::<i64>().unwrap_or(0)
}

fn check_primary_common(event: &JsonValue, primary: &JsonValue) -> Result<(), OrganError> {
    let event_date = event.get("event_date").cloned().unwrap_or(JsonValue::Null);
    let ey = event_year(event);
    let py = primary.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
    if py != ey {
        return Err(r2_input(format!(
            "主坐标 year={} 与事项日期 {} 不一致",
            py,
            py_str(&event_date)
        )));
    }
    let pr = primary.get("region");
    let er = event.get("region");
    let same = match (pr, er) {
        (Some(JsonValue::Str(a)), Some(JsonValue::Str(b))) => a == b,
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !same {
        return Err(r2_input(format!(
            "主坐标 region={} 与事项地区 {} 不一致",
            py_repr_opt(pr),
            py_repr_opt(er)
        )));
    }
    Ok(())
}

impl Domain {
    pub fn from_pack_id(pack_id: &str) -> Option<Domain> {
        match pack_id {
            "income-tax" => Some(Domain::IncomeTax),
            "labor-entitlement" => Some(Domain::Labor),
            _ => None,
        }
    }

    pub fn pack_id(&self) -> &'static str {
        match self {
            Domain::IncomeTax => "income-tax",
            Domain::Labor => "labor-entitlement",
        }
    }
    pub fn organ(&self) -> &'static str {
        self.pack_id()
    }
    pub fn rule_prefix(&self) -> &'static str {
        match self {
            Domain::IncomeTax => "tax.",
            Domain::Labor => "labor.",
        }
    }
    pub fn basis_version(&self) -> &'static str {
        match self {
            Domain::IncomeTax => "2026-10-07",
            Domain::Labor => "2026-10-13",
        }
    }

    pub fn check_event(&self, event: &JsonValue) -> Result<(), OrganError> {
        let region = event.get("region");
        if !truthy_opt(region) {
            return Err(r2_input("缺少事项地区 event.region"));
        }
        match self {
            Domain::IncomeTax => {
                if region.and_then(|v| v.as_str()) != Some("CN") {
                    return Err(r2_input("R2.1a 仅支持 event.region=CN（不做第二地区）"));
                }
                Ok(())
            }
            Domain::Labor => {
                if !is_region_code(region) {
                    return Err(r2_input(format!(
                        "labor-entitlement 的 event.region 必须是六位行政区划代码，实为 {}",
                        py_repr_opt(region)
                    )));
                }
                let code = region.and_then(|v| v.as_str()).unwrap_or("");
                if !labor_region_codes().iter().any(|c| c == code) {
                    return Err(r2_input(format!(
                        "event.region={} 未在 labor-entitlement 地区主数据登记",
                        py_repr_opt(region)
                    )));
                }
                Ok(())
            }
        }
    }

    pub fn check_coordinate(
        &self,
        index: usize,
        coordinate: &JsonValue,
        _event: &JsonValue,
    ) -> Result<(), OrganError> {
        let year_ok = matches!(coordinate.get("year"), Some(JsonValue::Int(_)));
        if !year_ok {
            return Err(r2_input(format!("coordinates[{}].year 必须是整数", index)));
        }
        let year = coordinate.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
        match self {
            Domain::IncomeTax => {
                if !(2019..=2026).contains(&year) {
                    return Err(r2_input(format!(
                        "coordinates[{}].year={} 未注册（允许 2019–2026）",
                        index, year
                    )));
                }
                let region = coordinate.get("region");
                if region.and_then(|v| v.as_str()) != Some("CN") {
                    return Err(r2_input(format!(
                        "coordinates[{}].region={} 未注册（R2.1a 仅 CN）",
                        index,
                        py_repr_opt(region)
                    )));
                }
                Ok(())
            }
            Domain::Labor => {
                let region = coordinate.get("region");
                if !is_region_code(region) {
                    return Err(r2_input(format!(
                        "coordinates[{}].region={} 必须是六位行政区划代码",
                        index,
                        py_repr_opt(region)
                    )));
                }
                let code = region.and_then(|v| v.as_str()).unwrap_or("");
                if !labor_region_codes().iter().any(|c| c == code) {
                    return Err(r2_input(format!(
                        "coordinates[{}].region={} 未在 labor-entitlement 地区主数据登记",
                        index,
                        py_repr_opt(region)
                    )));
                }
                Ok(())
            }
        }
    }

    pub fn check_primary(&self, event: &JsonValue, primary: &JsonValue) -> Result<(), OrganError> {
        check_primary_common(event, primary)
    }

    pub fn require_fact_values(&self, facts: &[JsonValue]) -> Result<(), OrganError> {
        let index = fact_index(facts);
        let required = required_facts(*self);
        let missing: Vec<&str> = required
            .iter()
            .filter(|(name, _, _)| !index.iter().any(|(id, _)| id == name))
            .map(|(name, _, _)| *name)
            .collect();
        if !missing.is_empty() {
            let msg = match self {
                Domain::IncomeTax => {
                    format!("事实卡缺少 income-tax 必需事实：{}", missing.join(", "))
                }
                Domain::Labor => format!(
                    "事实卡缺少 labor-entitlement 必需事实：{}（缺证不得默认值）",
                    missing.join(", ")
                ),
            };
            return Err(r2_input(msg));
        }
        for (name, kind, unit) in required {
            let fact = index
                .iter()
                .find(|(id, _)| *id == name)
                .map(|(_, f)| *f)
                .unwrap();
            let actual_kind = fact.get("kind");
            if actual_kind.and_then(|v| v.as_str()) != Some(kind) {
                return Err(r2_input(format!(
                    "事实 {} 的 kind 应为 {}，实为 {}",
                    name,
                    kind,
                    py_repr_opt(actual_kind)
                )));
            }
            if let Some(u) = unit {
                let actual_unit = fact.get("unit");
                if actual_unit.and_then(|v| v.as_str()) != Some(u) {
                    return Err(r2_input(format!(
                        "事实 {} 的 unit 应为 {}，实为 {}",
                        name,
                        u,
                        py_repr_opt(actual_unit)
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn check_basis(&self, basis: &Basis) -> Result<(), OrganError> {
        match self {
            Domain::IncomeTax => Ok(()),
            Domain::Labor => {
                for clause_id in ["LCL-40", "LCL-47"] {
                    basis.anchor(clause_id)?;
                }
                Ok(())
            }
        }
    }

    pub fn verify_identities(&self, coordinates: &[JsonValue]) -> Result<(), OrganError> {
        match self {
            Domain::IncomeTax => verify_identities_income(coordinates),
            Domain::Labor => verify_identities_labor(coordinates),
        }
    }

    pub fn subject_payload(&self, facts: &[JsonValue]) -> JsonValue {
        match self {
            Domain::IncomeTax => JsonValue::obj(vec![
                (
                    "uniform_month",
                    JsonValue::obj(vec![
                        ("gross", fact_value(facts, "FACT-MONTHLY-GROSS").clone()),
                        (
                            "special_deduction",
                            fact_value(facts, "FACT-SPECIAL-DEDUCTION").clone(),
                        ),
                    ]),
                ),
                ("month_count", fact_value(facts, "FACT-MONTH-COUNT").clone()),
                (
                    "special_additional_claims",
                    JsonValue::Array(vec![
                        JsonValue::obj(vec![
                            ("item", JsonValue::str("child_education")),
                            ("children", fact_value(facts, "FACT-CHILD-COUNT").clone()),
                            ("share_ratio", fact_value(facts, "FACT-CHILD-SHARE").clone()),
                        ]),
                        JsonValue::obj(vec![
                            ("item", JsonValue::str("support_elderly")),
                            (
                                "only_child",
                                fact_value(facts, "FACT-ELDERLY-ONLY-CHILD").clone(),
                            ),
                        ]),
                    ]),
                ),
            ]),
            Domain::Labor => {
                let wages: Vec<JsonValue> = LABOR_WAGES
                    .iter()
                    .map(|id| fact_value(facts, id).clone())
                    .collect();
                JsonValue::obj(vec![
                    (
                        "employment",
                        JsonValue::obj(vec![
                            ("hire_date", fact_value(facts, "FACT-HIRE-DATE").clone()),
                            (
                                "terminate_date",
                                fact_value(facts, "FACT-TERMINATE-DATE").clone(),
                            ),
                            ("monthly_wages", JsonValue::Array(wages)),
                            ("work_system", fact_value(facts, "FACT-WORK-SYSTEM").clone()),
                            (
                                "cumulative_service_years",
                                fact_value(facts, "FACT-SERVICE-YEARS").clone(),
                            ),
                            (
                                "contract_signed",
                                fact_value(facts, "FACT-CONTRACT-SIGNED").clone(),
                            ),
                            (
                                "annual_leave_taken_days",
                                fact_value(facts, "FACT-ANNUAL-LEAVE-TAKEN").clone(),
                            ),
                        ]),
                    ),
                    (
                        "termination",
                        JsonValue::obj(vec![
                            (
                                "ground",
                                fact_value(facts, "FACT-TERMINATION-GROUND").clone(),
                            ),
                            (
                                "notified_30d_in_advance",
                                fact_value(facts, "FACT-NOTIFIED-30D").clone(),
                            ),
                        ]),
                    ),
                    (
                        "modules",
                        JsonValue::Array(vec![JsonValue::str("severance")]),
                    ),
                ])
            }
        }
    }

    pub fn apply_coordinate(&self, subject: &JsonValue, coordinate: &JsonValue) -> JsonValue {
        match self {
            Domain::IncomeTax => {
                let mut built = JsonValue::obj(vec![(
                    "year",
                    JsonValue::Int(coordinate.get("year").and_then(|v| v.as_i64()).unwrap_or(0)),
                )]);
                if let Some(pairs) = subject.as_object() {
                    for (k, v) in pairs {
                        built.set(k, v.clone());
                    }
                }
                built
            }
            Domain::Labor => {
                let mut emp = subject
                    .get("employment")
                    .and_then(|v| v.as_object())
                    .map(|p| p.to_vec())
                    .unwrap_or_default();
                emp.push((
                    "region_code".to_string(),
                    coordinate.get("region").cloned().unwrap_or(JsonValue::Null),
                ));
                emp.push((
                    "year".to_string(),
                    JsonValue::Int(coordinate.get("year").and_then(|v| v.as_i64()).unwrap_or(0)),
                ));
                let term = subject
                    .get("termination")
                    .and_then(|v| v.as_object())
                    .map(|p| p.to_vec())
                    .unwrap_or_default();
                let modules = subject
                    .get("modules")
                    .and_then(|v| v.as_array())
                    .map(|a| a.to_vec())
                    .unwrap_or_default();
                JsonValue::obj(vec![
                    ("employment", JsonValue::Object(emp)),
                    ("termination", JsonValue::Object(term)),
                    ("modules", JsonValue::Array(modules)),
                ])
            }
        }
    }

    pub fn strip_coordinate(&self, subject: &JsonValue) -> JsonValue {
        match self {
            Domain::IncomeTax => {
                let mut body = subject.clone();
                body.remove("year");
                body
            }
            Domain::Labor => {
                let mut emp = subject
                    .get("employment")
                    .and_then(|v| v.as_object())
                    .map(|p| p.to_vec())
                    .unwrap_or_default();
                emp.retain(|(k, _)| k != "region_code" && k != "year");
                let mut body = subject.clone();
                body.set("employment", JsonValue::Object(emp));
                body
            }
        }
    }

    pub fn build_subject(&self, facts: &[JsonValue], coordinate: &JsonValue) -> JsonValue {
        let payload = self.subject_payload(facts);
        self.apply_coordinate(&payload, coordinate)
    }

    pub fn assert_same_facts(
        &self,
        facts: &[JsonValue],
        coordinates: &[JsonValue],
    ) -> Result<(), OrganError> {
        let mut shapes: Vec<JsonValue> = Vec::new();
        for coordinate in coordinates {
            shapes.push(self.strip_coordinate(&self.build_subject(facts, coordinate)));
        }
        for other in shapes.iter().skip(1) {
            if other != &shapes[0] {
                return Err(r2_contract(
                    "主/对照 subject 除坐标字段外不一致：事实值被改动",
                ));
            }
        }
        Ok(())
    }

    pub fn record_key(&self, rule_id: &str) -> String {
        match self {
            Domain::IncomeTax => safe_record_key(rule_id, "-"),
            Domain::Labor => safe_record_key(rule_id, "_"),
        }
    }

    pub fn owns_record(&self, organ_record_id: Option<&JsonValue>) -> bool {
        match organ_record_id {
            Some(JsonValue::Str(s)) => s.starts_with(self.rule_prefix()),
            _ => false,
        }
    }

    pub fn record_amount(&self, rule_id: &str, evidence: &[(String, JsonValue)]) -> Option<String> {
        match self {
            Domain::IncomeTax => {
                if rule_id.starts_with("tax.claim:") {
                    return money(ev(evidence, "annual_amount"));
                }
                if rule_id.starts_with("tax.month:") {
                    return money(ev(evidence, "withholding"));
                }
                if rule_id == "tax.result" || rule_id == "tax.settlement" {
                    return money(ev(evidence, "annual_tax"));
                }
                None
            }
            Domain::Labor => {
                if rule_id.starts_with("labor.") {
                    return money(ev(evidence, "amount"));
                }
                None
            }
        }
    }

    pub fn calculation(
        &self,
        rule_id: &str,
        message: &str,
        evidence: &[(String, JsonValue)],
        amount: Option<&str>,
    ) -> JsonValue {
        let msg_or = |fallback: &str| -> String {
            if message.is_empty() {
                fallback.to_string()
            } else {
                message.to_string()
            }
        };
        let Some(amount) = amount else {
            return JsonValue::obj(vec![
                ("formula", JsonValue::str("器官记录（本项无金额）")),
                ("substitution", JsonValue::str(msg_or("见器官记录"))),
                ("result", JsonValue::str("不适用")),
                ("rounding", JsonValue::str("none")),
            ]);
        };
        match self {
            Domain::IncomeTax => {
                if rule_id.starts_with("tax.claim:") {
                    let monthly =
                        money(ev(evidence, "monthly_amount")).unwrap_or_else(|| "-".to_string());
                    let months = ev_str_default(ev(evidence, "months_claimed"), "-");
                    return JsonValue::obj(vec![
                        ("formula", JsonValue::str("年额 = 月额 × 月数")),
                        (
                            "substitution",
                            JsonValue::str(format!("{} × {} = {}", monthly, months, amount)),
                        ),
                        (
                            "intermediate",
                            JsonValue::Array(vec![
                                JsonValue::str(format!("monthly_amount={}", monthly)),
                                JsonValue::str(format!("months_claimed={}", months)),
                                JsonValue::str(format!("annual_amount={}", amount)),
                            ]),
                        ),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                if rule_id.starts_with("tax.month:") {
                    let cumulative =
                        money(ev(evidence, "cumulative_tax")).unwrap_or_else(|| "-".to_string());
                    let before =
                        money(ev(evidence, "withheld_before")).unwrap_or_else(|| "-".to_string());
                    let rate = ev_str_default(ev(evidence, "rate"), "-");
                    let quick = ev_str_default(ev(evidence, "quick_deduction"), "-");
                    let taxable = money(ev(evidence, "cumulative_taxable"))
                        .unwrap_or_else(|| "-".to_string());
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str("本期应预扣 = 累计应预扣 − 累计已预扣"),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!("{} − {} = {}", cumulative, before, amount)),
                        ),
                        (
                            "intermediate",
                            JsonValue::Array(vec![
                                JsonValue::str(format!("cumulative_taxable={}", taxable)),
                                JsonValue::str(format!("rate={}", rate)),
                                JsonValue::str(format!("quick_deduction={}", quick)),
                                JsonValue::str(format!("cumulative_tax={}", cumulative)),
                                JsonValue::str(format!("withheld_before={}", before)),
                                JsonValue::str(format!("withholding={}", amount)),
                            ]),
                        ),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                if rule_id == "tax.settlement" {
                    let taxable = money(ev(evidence, "cumulative_taxable_income"))
                        .unwrap_or_else(|| "-".to_string());
                    let rate = ev_str_default(ev(evidence, "rate"), "-");
                    let quick = ev_str_default(ev(evidence, "quick_deduction"), "-");
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str("年应纳税额 = 应纳税所得额 × 税率 − 速算扣除数"),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!(
                                "{} × {} − {} = {}",
                                taxable, rate, quick, amount
                            )),
                        ),
                        (
                            "intermediate",
                            JsonValue::Array(vec![
                                JsonValue::str(format!("cumulative_taxable_income={}", taxable)),
                                JsonValue::str(format!("rate={}", rate)),
                                JsonValue::str(format!("quick_deduction={}", quick)),
                                JsonValue::str(format!("annual_tax={}", amount)),
                            ]),
                        ),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                if rule_id == "tax.result" {
                    let withheld =
                        money(ev(evidence, "withheld_total")).unwrap_or_else(|| "-".to_string());
                    let refund =
                        money(ev(evidence, "refund_or_owe")).unwrap_or_else(|| "-".to_string());
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str("应纳税额 = 已预扣合计 + 应退/应补"),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!("{} + {} = {}", withheld, refund, amount)),
                        ),
                        (
                            "intermediate",
                            JsonValue::Array(vec![
                                JsonValue::str(format!("withheld_total={}", withheld)),
                                JsonValue::str(format!("annual_tax={}", amount)),
                                JsonValue::str(format!("refund_or_owe={}", refund)),
                            ]),
                        ),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                JsonValue::obj(vec![
                    ("formula", JsonValue::str("器官记录")),
                    (
                        "substitution",
                        JsonValue::str(msg_or("见器官记录与条款锚点")),
                    ),
                    ("result", JsonValue::str(amount)),
                    ("rounding", JsonValue::str("ROUND_HALF_UP")),
                ])
            }
            Domain::Labor => {
                let formula = match ev(evidence, "formula") {
                    Some(v) if v.truthy() => py_str(v),
                    _ => "-".to_string(),
                };
                let base = money(ev(evidence, "basis_wage")).unwrap_or_else(|| "-".to_string());
                let years = ev_str_default(ev(evidence, "years_used"), "-");
                let monthly_avg =
                    money(ev(evidence, "monthly_wage_avg")).unwrap_or_else(|| "-".to_string());
                let cap_applied = ev_str_default(ev(evidence, "cap_applied"), "-");
                let mut intermediate: Vec<JsonValue> = vec![
                    JsonValue::str(format!("formula={}", formula)),
                    JsonValue::str(format!("monthly_wage_avg={}", monthly_avg)),
                    JsonValue::str(format!("basis_wage={}", base)),
                    JsonValue::str(format!("years_used={}", years)),
                    JsonValue::str(format!("cap_applied={}", cap_applied)),
                ];
                if formula == "N+1" {
                    let extra = residual(amount, &base, &years);
                    intermediate.push(JsonValue::str(format!("notice_pay={}", extra)));
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str(
                                "经济补偿 = 封顶后基数 × 工作年限 + 代通知金（上一个月工资）",
                            ),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!(
                                "{} × {} + {} = {}",
                                base, years, extra, amount
                            )),
                        ),
                        ("intermediate", JsonValue::Array(intermediate)),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                if formula == "N" {
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str("经济补偿 = 封顶后基数 × 工作年限"),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!("{} × {} = {}", base, years, amount)),
                        ),
                        ("intermediate", JsonValue::Array(intermediate)),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                if formula == "2N" {
                    return JsonValue::obj(vec![
                        (
                            "formula",
                            JsonValue::str("赔偿金 = 封顶后基数 × 工作年限 × 赔偿金倍数"),
                        ),
                        (
                            "substitution",
                            JsonValue::str(format!("{} × {} × 2 = {}", base, years, amount)),
                        ),
                        ("intermediate", JsonValue::Array(intermediate)),
                        ("result", JsonValue::str(amount)),
                        ("rounding", JsonValue::str("ROUND_HALF_UP")),
                    ]);
                }
                JsonValue::obj(vec![
                    ("formula", JsonValue::str("器官记录")),
                    (
                        "substitution",
                        JsonValue::str(msg_or("见器官记录与条款锚点")),
                    ),
                    ("result", JsonValue::str(amount)),
                    ("rounding", JsonValue::str("ROUND_HALF_UP")),
                ])
            }
        }
    }

    pub fn classify(
        &self,
        primary: &JsonValue,
        contrast: &JsonValue,
        masked: bool,
    ) -> (String, String, String) {
        if masked {
            return (
                "unchanged".to_string(),
                "none".to_string(),
                "两侧均因 open blocking pending 未出确定结论；不比较金额差。".to_string(),
            );
        }
        let left = primary.get("amount");
        let right = contrast.get("amount");
        let left_s = left.and_then(|v| v.as_str());
        let right_s = right.and_then(|v| v.as_str());
        if let (Some(left_s), Some(right_s)) = (left_s, right_s) {
            let same_amount = match (PyDec::parse(left_s), PyDec::parse(right_s)) {
                (Some(a), Some(b)) => a.cmp_val(&b) == Ordering::Equal,
                _ => false,
            };
            let pv = primary
                .get("verdict")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let cv = contrast
                .get("verdict")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if same_amount {
                if pv == cv {
                    return (
                        "unchanged".to_string(),
                        "none".to_string(),
                        "两侧金额与结论一致，无差异。".to_string(),
                    );
                }
                return (
                    "conclusion_changed".to_string(),
                    "none".to_string(),
                    format!("两侧金额相同但结论不同：{} → {}。", pv, cv),
                );
            }
            let delta =
                money_delta_str(Some(left_s), Some(right_s)).unwrap_or_else(|| "-".to_string());
            let out = match self {
                Domain::IncomeTax => {
                    let organ_id = primary
                        .get("organ_record_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if organ_id.starts_with("tax.claim:") {
                        let monthly_left = money(obj_ev(primary, "monthly_amount"))
                            .unwrap_or_else(|| left_s.to_string());
                        let monthly_right = money(obj_ev(contrast, "monthly_amount"))
                            .unwrap_or_else(|| right_s.to_string());
                        (
                            "rule_parameter_changed".to_string(),
                            "rule_parameter_changed".to_string(),
                            format!(
                                "专项附加扣除参数在对照坐标发生变化（{} → {}）；同一事实卡下年额由 {} 变为 {}，差 {}。",
                                monthly_left, monthly_right, left_s, right_s, delta
                            ),
                        )
                    } else {
                        (
                            "downstream_amount_changed".to_string(),
                            "downstream".to_string(),
                            format!(
                                "该记录是上游扣除参数变化的下游金额结果：同一事实卡在对照坐标下由器官重算，{} → {}，差 {}。",
                                left_s, right_s, delta
                            ),
                        )
                    }
                }
                Domain::Labor => {
                    let base_left =
                        money(obj_ev(primary, "basis_wage")).unwrap_or_else(|| left_s.to_string());
                    let base_right = money(obj_ev(contrast, "basis_wage"))
                        .unwrap_or_else(|| right_s.to_string());
                    let years = match obj_ev(primary, "years_used").filter(|v| v.truthy()) {
                        Some(v) => py_str(v),
                        None => match obj_ev(contrast, "years_used").filter(|v| v.truthy()) {
                            Some(v) => py_str(v),
                            None => "-".to_string(),
                        },
                    };
                    let base_delta = money_delta_str(Some(&base_left), Some(&base_right))
                        .unwrap_or_else(|| "-".to_string());
                    (
                        "downstream_amount_changed".to_string(),
                        "rule_parameter_changed".to_string(),
                        format!(
                            "社平工资三倍封顶基数不同：主坐标封顶基数 {} 元、对照坐标封顶基数 {} 元（两地社平工资 × 3 倍封顶，非输入事实被改动）；同一事实卡下工作年限 {} 年不变，经济补偿由 {} 元变为 {} 元（delta = contrast − primary = {} 元；封顶基数差 {} × {} 年）。",
                            base_left, base_right, years, left_s, right_s, delta, base_delta, years
                        ),
                    )
                }
            };
            return out;
        }
        (
            "unchanged".to_string(),
            "none".to_string(),
            "至少一侧无金额，不比较金额差。".to_string(),
        )
    }

    pub fn difference_basis(
        &self,
        record: &JsonValue,
        coordinate: &JsonValue,
        basis: &Basis,
    ) -> Result<JsonValue, OrganError> {
        match self {
            Domain::IncomeTax => {
                let Some(JsonValue::Object(pairs)) = record.get("basis_ref") else {
                    return Err(r2_contract("差异依据缺失：记录没有 basis_ref"));
                };
                Ok(JsonValue::Object(pairs.clone()))
            }
            Domain::Labor => {
                let anchor = basis.anchor("LCL-47")?;
                let ruleset = coordinate
                    .get("ruleset")
                    .cloned()
                    .unwrap_or(JsonValue::Null);
                let path = format!(
                    "{}；规则包 {}（pack_version={}，pack_sha256={}）",
                    anchor.path,
                    get_str_default(&ruleset, "pack_file", "None"),
                    get_str_default(&ruleset, "pack_version", "None"),
                    get_str_default(&ruleset, "pack_sha256", "None"),
                );
                let mut ref_pairs: Vec<(String, JsonValue)> = vec![
                    (
                        "clause_id".to_string(),
                        JsonValue::str(anchor.clause_id.clone()),
                    ),
                    ("path".to_string(), JsonValue::str(path)),
                    (
                        "version".to_string(),
                        JsonValue::str(anchor.version.clone()),
                    ),
                    ("status".to_string(), JsonValue::str("verified")),
                ];
                if !anchor.text.is_empty() {
                    ref_pairs.push(("quote".to_string(), JsonValue::str(anchor.text.clone())));
                }
                Ok(JsonValue::Object(ref_pairs))
            }
        }
    }

    pub fn result_amount(&self, findings: &[Record]) -> Result<String, OrganError> {
        match self {
            Domain::IncomeTax => {
                for f in findings {
                    if f.key == "tax.result" {
                        let amount = money(ev(&f.evidence, "annual_tax"));
                        return match amount {
                            Some(a) => Ok(a),
                            None => Err(r2_contract("tax.result 缺少可解析的 annual_tax")),
                        };
                    }
                }
                Err(r2_contract("income-tax 未产出 tax.result，无法复算年税额"))
            }
            Domain::Labor => {
                for f in findings {
                    if f.key == "labor.severance" {
                        let amount = money(ev(&f.evidence, "amount"));
                        return match amount {
                            Some(a) => Ok(a),
                            None => Err(r2_contract("labor.severance 缺少可解析的 amount")),
                        };
                    }
                }
                Err(r2_contract(
                    "labor-entitlement 未产出 labor.severance，无法复算经济补偿",
                ))
            }
        }
    }

    pub fn applicability(&self, matter: &JsonValue) -> JsonValue {
        let event = matter.get("event").cloned().unwrap_or(JsonValue::Null);
        let coords = matter
            .get("coordinates")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        let primary = coords.first().cloned().unwrap_or(JsonValue::Null);
        let contrast = coords.get(1).cloned().unwrap_or(JsonValue::Null);
        let event_date = py_str(event.get("event_date").unwrap_or(&JsonValue::Null));
        let event_region = py_str(event.get("region").unwrap_or(&JsonValue::Null));
        let pyear = primary.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
        let cyear = contrast.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
        let p_ruleset = primary.get("ruleset").cloned().unwrap_or(JsonValue::Null);
        let c_ruleset = contrast.get("ruleset").cloned().unwrap_or(JsonValue::Null);
        match self {
            Domain::IncomeTax => {
                let c_region = py_str(contrast.get("region").unwrap_or(&JsonValue::Null));
                JsonValue::obj(vec![
                    (
                        "primary",
                        JsonValue::obj(vec![
                            ("adopted", JsonValue::Bool(true)),
                            (
                                "selection_reason",
                                JsonValue::str(format!(
                                    "事项日期 {} 落在 {} 纳税年度；事项地区 {} 与主坐标 region 一致；规则包 {}（{}）为事项时点适用的规则包快照，逐条结论以器官status 门控为准。",
                                    event_date,
                                    pyear,
                                    event_region,
                                    get_str_default(&p_ruleset, "pack_file", "None"),
                                    get_str_default(&p_ruleset, "pack_version", "None"),
                                )),
                            ),
                        ]),
                    ),
                    (
                        "contrast",
                        JsonValue::obj(vec![
                            ("adopted", JsonValue::Bool(false)),
                            (
                                "selection_reason",
                                JsonValue::str(format!(
                                    "对照坐标 {}/{} 用于展示同一事实卡在另一册规则下的金额与结论差。",
                                    cyear, c_region
                                )),
                            ),
                            (
                                "not_adopted_reason",
                                JsonValue::str(format!(
                                    "事项日期 {} 不属于 {} 纳税年度（或地区不一致），规则包 {} 对本案不适用；该坐标仅作对照，不得用于申报。",
                                    event_date,
                                    cyear,
                                    get_str_default(&c_ruleset, "pack_file", "None"),
                                )),
                            ),
                        ]),
                    ),
                ])
            }
            Domain::Labor => {
                let event_region_name = short_region_name(&event_region);
                let c_region = py_str(contrast.get("region").unwrap_or(&JsonValue::Null));
                let contrast_region = short_region_name(&c_region);
                JsonValue::obj(vec![
                    (
                        "primary",
                        JsonValue::obj(vec![
                            ("adopted", JsonValue::Bool(true)),
                            (
                                "selection_reason",
                                JsonValue::str(format!(
                                    "事项日期 {} 落在 {} 年度；事项地区 {} 与主坐标 region 一致；规则包 {}（{}）为该地区×年度的随包参数包快照，逐条结论以器官 status 门控为准。",
                                    event_date,
                                    pyear,
                                    event_region_name,
                                    get_str_default(&p_ruleset, "pack_file", "None"),
                                    get_str_default(&p_ruleset, "pack_version", "None"),
                                )),
                            ),
                        ]),
                    ),
                    (
                        "contrast",
                        JsonValue::obj(vec![
                            ("adopted", JsonValue::Bool(false)),
                            (
                                "selection_reason",
                                JsonValue::str(format!(
                                    "对照坐标 {}/{} 用于展示同一事实卡在另一地区参数包下的金额差。",
                                    cyear, contrast_region
                                )),
                            ),
                            (
                                "not_adopted_reason",
                                JsonValue::str(format!(
                                    "{}坐标仅作地区对照，不适用于{}事件（事项日期 {}，事件地区 {}）；规则包 {} 对本案不适用，该坐标不得用于本案结论。",
                                    contrast_region,
                                    event_region_name,
                                    event_date,
                                    event_region,
                                    get_str_default(&c_ruleset, "pack_file", "None"),
                                )),
                            ),
                        ]),
                    ),
                ])
            }
        }
    }
}

fn residual(amount: &str, base: &str, years: &str) -> String {
    let parsed = (|| -> Option<String> {
        let a = PyDec::parse(amount)?;
        let b = PyDec::parse(base)?;
        let y = PyDec::parse(years)?;
        let diff = a.sub(&b.mul(&y));
        diff.quantize_exp(-2, true).map(|q| q.to_py_str())
    })();
    parsed.unwrap_or_else(|| "-".to_string())
}

fn verify_identities_income(coordinates: &[JsonValue]) -> Result<(), OrganError> {
    let manifest = data::json_static("income-tax", "manifest.json");
    let version = manifest.get("version").cloned().unwrap_or(JsonValue::Null);
    let mut entries: Vec<(i64, JsonValue)> = Vec::new();
    if let Some(items) = manifest.get("packs").and_then(|v| v.as_array()) {
        for e in items {
            entries.push((
                e.get("year").and_then(|v| v.as_i64()).unwrap_or(0),
                e.clone(),
            ));
        }
    }
    for (index, coordinate) in coordinates.iter().enumerate() {
        let ruleset = coordinate.get("ruleset");
        if ruleset.map_or(true, |v| v.as_object().is_none()) {
            return Err(r2_contract(format!(
                "coordinates[{}] 缺少 ruleset 身份",
                index
            )));
        }
        let ruleset = ruleset.unwrap();
        let pack_id = ruleset.get("pack_id");
        if pack_id.and_then(|v| v.as_str()) != Some("income-tax") {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_id={} 不是 R2.1a 支持的 income-tax",
                index,
                py_repr_opt(pack_id)
            )));
        }
        let year = match coordinate.get("year") {
            Some(JsonValue::Int(y)) => *y,
            _ => {
                return Err(r2_input(format!(
                    "coordinates[{}].year 无已注册规则包",
                    index
                )))
            }
        };
        let Some(entry) = entries.iter().find(|(y, _)| *y == year).map(|(_, e)| e) else {
            return Err(r2_input(format!(
                "coordinates[{}].year 无已注册规则包",
                index
            )));
        };
        let pack_file = ruleset.get("pack_file");
        let entry_file = entry.get("file");
        if pack_file != entry_file {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_file={} 与注册表 {} 不符",
                index,
                py_repr_opt(pack_file),
                py_repr_opt(entry_file)
            )));
        }
        let pack_version = ruleset.get("pack_version");
        if pack_version != Some(&version) {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_version={} 与规则包快照 {} 不符",
                index,
                py_repr_opt(pack_version),
                py_repr_opt(Some(&version))
            )));
        }
        let file_name = entry_file.and_then(|v| v.as_str()).unwrap_or("");
        let Some(text) = data::file("income-tax", file_name) else {
            return Err(r2_contract(format!(
                "随包规则包 {} 字节与 manifest 登记不符",
                file_name
            )));
        };
        let actual = sha256_hex_bytes(text.as_bytes());
        let expected = entry.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
        if actual != expected {
            return Err(r2_contract(format!(
                "随包规则包 {} 字节与 manifest 登记不符",
                file_name
            )));
        }
        let pack_sha = ruleset.get("pack_sha256");
        if pack_sha.and_then(|v| v.as_str()) != Some(actual.as_str()) {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_sha256 与真实文件不符",
                index
            )));
        }
    }
    Ok(())
}

fn verify_identities_labor(coordinates: &[JsonValue]) -> Result<(), OrganError> {
    let manifest = data::json_static("labor-entitlement", "manifest.json");
    let version = manifest.get("version").cloned().unwrap_or(JsonValue::Null);
    let files = manifest.get("files").cloned().unwrap_or(JsonValue::Null);
    for (index, coordinate) in coordinates.iter().enumerate() {
        let ruleset = coordinate.get("ruleset");
        if ruleset.map_or(true, |v| v.as_object().is_none()) {
            return Err(r2_contract(format!(
                "coordinates[{}] 缺少 ruleset 身份",
                index
            )));
        }
        let ruleset = ruleset.unwrap();
        let pack_id = ruleset.get("pack_id");
        if pack_id.and_then(|v| v.as_str()) != Some("labor-entitlement") {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_id={} 不是 labor-entitlement",
                index,
                py_repr_opt(pack_id)
            )));
        }
        let region = coordinate.get("region");
        let year = coordinate.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
        let expected = format!(
            "ruleset-{}-{}.json",
            py_str(region.unwrap_or(&JsonValue::Null)),
            year
        );
        let file_entry = files.get(&expected);
        if file_entry.is_none() {
            return Err(r2_input(format!(
                "coordinates[{}] region/year 无已注册规则包（{}）",
                index, expected
            )));
        }
        let pack_file = ruleset.get("pack_file");
        if pack_file.and_then(|v| v.as_str()) != Some(expected.as_str()) {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_file={} 与地区×年度规则包 {} 不符",
                index,
                py_repr_opt(pack_file),
                py_repr_quote(&expected)
            )));
        }
        let pack_version = ruleset.get("pack_version");
        if pack_version != Some(&version) {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_version={} 与规则包快照 {} 不符",
                index,
                py_repr_opt(pack_version),
                py_repr_opt(Some(&version))
            )));
        }
        let Some(text) = data::file("labor-entitlement", &expected) else {
            return Err(r2_contract(format!(
                "随包规则包 {} 字节与 manifest 登记不符",
                expected
            )));
        };
        let actual = sha256_hex_bytes(text.as_bytes());
        let expected_sha = file_entry
            .unwrap()
            .get("sha256")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if actual != expected_sha {
            return Err(r2_contract(format!(
                "随包规则包 {} 字节与 manifest 登记不符",
                expected
            )));
        }
        let pack_sha = ruleset.get("pack_sha256");
        if pack_sha.and_then(|v| v.as_str()) != Some(actual.as_str()) {
            return Err(r2_contract(format!(
                "coordinates[{}].ruleset.pack_sha256 与真实文件不符",
                index
            )));
        }
    }
    Ok(())
}

pub fn get_domain(pack_id: Option<&JsonValue>) -> Result<Domain, OrganError> {
    match pack_id
        .and_then(|v| v.as_str())
        .and_then(Domain::from_pack_id)
    {
        Some(d) => Ok(d),
        None => Err(r2_contract(format!(
            "ruleset.pack_id={} 不是已注册的领域适配器（允许：{}）",
            py_repr_opt(pack_id),
            DOMAIN_IDS.join(" / ")
        ))),
    }
}

pub fn shared_pack_id(coordinates: Option<&JsonValue>) -> Result<String, OrganError> {
    let Some(JsonValue::Array(list)) = coordinates else {
        return Err(r2_input(
            "coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）",
        ));
    };
    if list.len() != 2 {
        return Err(r2_input(
            "coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）",
        ));
    }
    let mut pack_ids: Vec<String> = Vec::new();
    for (index, coordinate) in list.iter().enumerate() {
        if coordinate.as_object().is_none() {
            return Err(r2_input(format!("coordinates[{}] 必须是对象", index)));
        }
        let ruleset = coordinate.get("ruleset");
        if ruleset.map_or(true, |v| v.as_object().is_none()) {
            return Err(r2_contract(format!(
                "coordinates[{}] 缺少 ruleset 身份",
                index
            )));
        }
        let pack_id = ruleset.unwrap().get("pack_id");
        match pack_id {
            Some(JsonValue::Str(s)) if !s.is_empty() => pack_ids.push(s.clone()),
            _ => {
                return Err(r2_contract(format!(
                    "coordinates[{}].ruleset.pack_id 缺失或不是字符串",
                    index
                )))
            }
        }
    }
    if pack_ids[0] != pack_ids[1] {
        return Err(r2_contract(format!(
            "主/对照坐标 ruleset.pack_id 不一致（{} / {}）：不得跨域混算，也不得只取第一个坐标的领域",
            pack_ids[0], pack_ids[1]
        )));
    }
    get_domain(Some(&JsonValue::str(pack_ids[0].clone())))?;
    Ok(pack_ids.remove(0))
}

pub fn resolve_adapter(obj: &JsonValue) -> Result<Domain, OrganError> {
    if obj.as_object().is_none() {
        return Err(r2_input("matter 必须是 JSON 对象"));
    }
    let pack_id = shared_pack_id(obj.get("coordinates"))?;
    get_domain(Some(&JsonValue::str(pack_id)))
}

pub fn money_quant() -> &'static str {
    let _ = MONEY_QUANT;
    let _ = money_str;
    "0.01"
}

pub fn _unused() {
    static _X: OnceLock<()> = OnceLock::new();
}
