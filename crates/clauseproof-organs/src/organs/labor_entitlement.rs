//! Organ \`labor-entitlement\` — 1:1 port of legacy \`src/clauseproof/packs/labor-entitlement/\`.

use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, NOT_APPLICABLE, PASS};
use clauseproof_core::pydec::PyDec;
use clauseproof_core::pyutil::{py_format_fixed, py_strip};
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::collections::BTreeMap;

const VERSION: &str = "2026-10-13";
const SLUG: &str = "labor-entitlement";
const RULE_SEVERANCE: &str = "labor.severance";
const RULE_OVERTIME: &str = "labor.overtime";
const RULE_ANNUAL_LEAVE: &str = "labor.annual_leave";
const RULE_DOUBLE_WAGE: &str = "labor.double_wage";
const CLAUSE_GATE: &str = "contract.gate";
const CLAUSE_MODULE: &str = "contract.module";
const PENDING_HINT: &str = "参数条目尚未核对（status=pending），按「未挂原文核对不得进入计算路径」纪律拒绝计算。请先按数据台账逐条核对官方原文并置 status=verified。";
const ALLOWED_KEYS: [&str; 6] = [
    "employment",
    "termination",
    "modules",
    "preview",
    "case_id",
    "note",
];
const MODULES: [&str; 4] = ["severance", "overtime", "annual_leave", "double_wage"];
const WORK_SYSTEMS: [&str; 3] = ["standard", "comprehensive", "irregular"];
const TERMINATION_GROUNDS: [&str; 8] = [
    "mutual_agreement",
    "employee_fault_dismissal",
    "employer_unilateral_no_fault",
    "economic_layoff",
    "illegal_termination",
    "contract_expiry_employer_no_renewal",
    "employee_resignation_art38",
    "employee_resignation_voluntary",
];
const OVERTIME_KINDS: [&str; 3] = ["workday_extension", "rest_day", "statutory_holiday"];

// ------------------------------------------------------------------ helpers

fn verr(msg: impl Into<String>) -> OrganError {
    OrganError::value_error(msg)
}

fn quote(s: &str) -> String {
    py_repr_str(s)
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

fn render_lcc(message: &str, details: &[String]) -> String {
    let mut out = message.to_string();
    for d in details {
        out.push_str(&format!("\n  - {}", d));
    }
    out
}

fn to_decimal(value: &JsonValue, field: &str) -> Result<PyDec, String> {
    match value {
        JsonValue::Bool(_) => Err(format!("{}: 布尔值不是合法数值", field)),
        JsonValue::Int(i) => Ok(PyDec::from_i64(*i)),
        JsonValue::BigInt(s) => {
            PyDec::parse(s).ok_or_else(|| "[<class 'decimal.ConversionSyntax'>]".to_string())
        }
        JsonValue::Float(f) => PyDec::parse(&organ_core::json::py_float_repr(*f))
            .ok_or_else(|| "[<class 'decimal.ConversionSyntax'>]".to_string()),
        JsonValue::Str(s) => {
            let text = py_strip(s);
            if text.is_empty() {
                return Err(format!("{}: 空字符串不是合法数值", field));
            }
            PyDec::parse(text).ok_or_else(|| "[<class 'decimal.ConversionSyntax'>]".to_string())
        }
        other => Err(format!("{}: 不支持的数值类型 {}", field, other.type_name())),
    }
}

fn quantize_money(v: &PyDec) -> Result<PyDec, String> {
    v.quantize_exp(-2, true)
        .ok_or_else(|| "quantize".to_string())
}

fn qstr(v: &PyDec) -> Result<String, String> {
    Ok(quantize_money(v)?.to_py_str())
}

fn pairs_of(v: &JsonValue) -> Vec<(String, JsonValue)> {
    match v {
        JsonValue::Object(p) => p.clone(),
        _ => Vec::new(),
    }
}

// ------------------------------------------------------------------ dates

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    y: i64,
    m: u32,
    d: u32,
}

fn days_in_month(y: i64, m: u32) -> u32 {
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

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

impl Date {
    fn new(y: i64, m: u32, d: u32) -> Result<Date, String> {
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return Err(format!("invalid date: {}-{}-{}", y, m, d));
        }
        Ok(Date { y, m, d })
    }
    fn days(&self) -> i64 {
        days_from_civil(self.y, self.m as i64, self.d as i64)
    }
    fn from_days(z: i64) -> Result<Date, String> {
        let (y, m, d) = civil_from_days(z);
        Date::new(y, m, d)
    }
    fn add_days(&self, n: i64) -> Result<Date, String> {
        Date::from_days(self.days() + n)
    }
    fn diff_days(&self, other: &Date) -> i64 {
        self.days() - other.days()
    }
    fn add_months(&self, months: i64) -> Result<Date, String> {
        let total = (self.m as i64 - 1) + months;
        let year = self.y + total.div_euclid(12);
        let month = (total.rem_euclid(12) + 1) as u32;
        let day = self.d.min(days_in_month(year, month));
        Date::new(year, month, day)
    }
    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
    fn ym(&self) -> String {
        format!("{:04}-{:02}", self.y, self.m)
    }
}

fn try_parse_date(text: &str) -> Option<Date> {
    for sep in ['-', '/'] {
        let parts: Vec<&str> = text.split(sep).collect();
        if parts.len() != 3 {
            continue;
        }
        if parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        if parts[0].len() > 4 || parts[1].len() > 2 || parts[2].len() > 2 {
            continue;
        }
        let y: i64 = parts[0].parse().ok()?;
        let m: u32 = parts[1].parse().ok()?;
        let d: u32 = parts[2].parse().ok()?;
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) || !(1..=9999).contains(&y) {
            continue;
        }
        return Some(Date { y, m, d });
    }
    None
}

fn parse_date(value: Option<&JsonValue>, field_name: &str) -> Result<Date, String> {
    match value {
        Some(JsonValue::Str(s)) => {
            let text = py_strip(s);
            if text.is_empty() {
                return Err(format!("{}: 日期为空", field_name));
            }
            try_parse_date(text).ok_or_else(|| {
                format!(
                    "{}: 日期格式非法 {}（应为 YYYY-MM-DD）",
                    field_name,
                    value.unwrap().py_repr()
                )
            })
        }
        Some(v) => Err(format!(
            "{}: 不支持的日期类型 {}",
            field_name,
            v.type_name()
        )),
        None => Err(format!("{}: 不支持的日期类型 NoneType", field_name)),
    }
}

// ------------------------------------------------------------------ params

struct ParamEntry {
    path: String,
    raw: &'static JsonValue,
}

enum ParamValue {
    Dec(PyDec),
    Json(JsonValue),
}

impl ParamEntry {
    fn status(&self) -> String {
        get_str_default(self.raw, "status", "pending")
    }
    fn is_verified(&self) -> bool {
        self.status() == "verified"
    }
    fn value(&self) -> Result<ParamValue, String> {
        match self.raw.get("value") {
            Some(JsonValue::Array(_)) | Some(JsonValue::Object(_)) | Some(JsonValue::Bool(_)) => {
                Ok(ParamValue::Json(self.raw.get("value").unwrap().clone()))
            }
            Some(v) => Ok(ParamValue::Dec(to_decimal(v, &self.path)?)),
            None => Ok(ParamValue::Dec(to_decimal(&JsonValue::Null, &self.path)?)),
        }
    }
    fn source(&self) -> JsonValue {
        match self.raw.get("source").filter(|v| v.truthy()) {
            Some(JsonValue::Object(_)) => self.raw.get("source").unwrap().clone(),
            _ => JsonValue::Object(vec![]),
        }
    }
}

struct Ruleset {
    raw: &'static JsonValue,
    source_file: Option<String>,
}

impl Ruleset {
    fn region_code(&self) -> String {
        get_str_default(self.raw, "region_code", "")
    }
    fn region_name(&self) -> String {
        get_str_default(self.raw, "region_name", "")
    }
    fn year(&self) -> i64 {
        py_int_opt(self.raw.get("year")).unwrap_or(0)
    }
    fn coordinate_repr(&self) -> String {
        format!("({}, {})", quote(&self.region_code()), self.year())
    }
    fn entries(&self) -> BTreeMap<String, ParamEntry> {
        let mut result = BTreeMap::new();
        let params = self.raw.get("params").filter(|v| v.truthy());
        if let Some(p) = params {
            if let Some(pairs) = p.as_object() {
                for (name, raw) in pairs {
                    if raw.as_object().is_some() {
                        let path = format!("params.{}", name);
                        result.insert(path.clone(), ParamEntry { path, raw });
                    }
                }
            }
        }
        result
    }
    fn get(&self, name: &str) -> Result<ParamEntry, String> {
        let entries = self.entries();
        let key = format!("params.{}", name);
        match entries.into_iter().find(|(k, _)| k == &key) {
            Some((_, e)) => Ok(e),
            None => Err(format!(
                "参数包 {} 缺少条目 {}",
                self.coordinate_repr(),
                key
            )),
        }
    }
    fn status(&self) -> String {
        let declared = get_str_default(self.raw, "status", "pending");
        if declared != "verified" {
            return "pending".to_string();
        }
        for entry in self.entries().values() {
            if !entry.is_verified() {
                return "pending".to_string();
            }
        }
        "verified".to_string()
    }
    fn calendar_list(&self, key: &str) -> Vec<String> {
        let calendar = self
            .raw
            .get("params")
            .filter(|v| v.truthy())
            .and_then(|p| p.get("holiday_calendar"))
            .filter(|v| v.truthy());
        match calendar.and_then(|c| c.get(key)).filter(|v| v.truthy()) {
            Some(JsonValue::Array(items)) => items.iter().map(py_str).collect(),
            _ => Vec::new(),
        }
    }
    fn holiday_day_type(&self, day: &str) -> String {
        if self.calendar_list("days").iter().any(|d| d == day) {
            return "statutory_holiday".to_string();
        }
        if self.calendar_list("rest_days").iter().any(|d| d == day) {
            return "rest_day".to_string();
        }
        if self
            .calendar_list("adjusted_workdays")
            .iter()
            .any(|d| d == day)
        {
            return "adjusted_workday".to_string();
        }
        "workday".to_string()
    }
}

struct Constants {
    raw: &'static JsonValue,
}

fn walk_constants(prefix: &str, node: &'static JsonValue, out: &mut BTreeMap<String, ParamEntry>) {
    if node.as_object().is_some() {
        if node.get("status").is_some() {
            out.insert(
                prefix.to_string(),
                ParamEntry {
                    path: prefix.to_string(),
                    raw: node,
                },
            );
            return;
        }
        for (key, child) in node.as_object().unwrap() {
            let p = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{}.{}", prefix, key)
            };
            walk_constants(&p, child, out);
        }
    } else if let Some(items) = node.as_array() {
        for (index, child) in items.iter().enumerate() {
            walk_constants(&format!("{}[{}]", prefix, index), child, out);
        }
    }
}

impl Constants {
    fn entries(&self) -> BTreeMap<String, ParamEntry> {
        let mut result = BTreeMap::new();
        if let Some(c) = self.raw.get("constants").filter(|v| v.truthy()) {
            if let Some(pairs) = c.as_object() {
                for (key, node) in pairs {
                    walk_constants(key, node, &mut result);
                }
            }
        }
        result
    }
    fn get(&self, path: &str) -> Result<ParamEntry, String> {
        let entries = self.entries();
        match entries.into_iter().find(|(k, _)| k == path) {
            Some((_, e)) => Ok(e),
            None => Err(format!("常数包缺少条目 {}", path)),
        }
    }
}

fn parse_ruleset_filename(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix("ruleset-")?.strip_suffix(".json")?;
    let idx = rest.rfind('-')?;
    let region = &rest[..idx];
    let year = &rest[idx + 1..];
    if region.is_empty() || !region.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((region.to_string(), year.to_string()))
}

fn pending_entries(ruleset: &Ruleset, constants: Option<&Constants>) -> Vec<String> {
    let mut pending = Vec::new();
    for (path, entry) in ruleset.entries() {
        if entry.status() == "pending" {
            pending.push(format!("ruleset.{}", path));
        }
    }
    if let Some(c) = constants {
        for (path, entry) in c.entries() {
            if entry.status() == "pending" {
                pending.push(format!("constants.{}", path));
            }
        }
    }
    pending
}

const REQUIRED_SOURCE_KEYS: [&str; 4] = ["publisher", "published_year", "url", "retrieved_at"];

fn check_status(entry: &ParamEntry, problems: &mut Vec<String>) {
    let status = entry.status();
    if status != "pending" && status != "verified" {
        problems.push(format!("{}: status 非法 {}", entry.path, quote(&status)));
    }
}

fn check_source(entry: &ParamEntry, problems: &mut Vec<String>) {
    if !entry.is_verified() {
        return;
    }
    let source = entry.raw.get("source");
    let Some(src) = source.filter(|v| v.as_object().is_some()) else {
        problems.push(format!("{}: status=verified 但缺少 来源 字段", entry.path));
        return;
    };
    for key in REQUIRED_SOURCE_KEYS {
        if !src.get(key).is_some_and(|v| v.truthy()) {
            problems.push(format!(
                "{}: status=verified 但 来源 缺字段 {}",
                entry.path,
                quote(key)
            ));
        }
    }
}

fn validate_ruleset(ruleset: &Ruleset) -> Result<(), String> {
    let mut problems: Vec<String> = Vec::new();
    let raw = ruleset.raw;
    if ruleset.region_code().is_empty() {
        problems.push("缺少 region_code".to_string());
    }
    if ruleset.year() == 0 {
        problems.push("缺少 year".to_string());
    }
    if raw.get("schema_version").is_none() {
        problems.push("缺少 schema_version".to_string());
    }
    let params = raw.get("params");
    let params_ok = matches!(params, Some(JsonValue::Object(p)) if !p.is_empty());
    if !params_ok {
        problems.push("缺少 params".to_string());
    } else {
        let p = params.unwrap();
        for name in [
            "social_avg_wage_monthly",
            "min_wage_monthly",
            "holiday_calendar",
        ] {
            if p.get(name).is_none() {
                problems.push(format!("params 缺少必需条目 {}", quote(name)));
            }
        }
    }
    if let Some(file) = &ruleset.source_file {
        let base = file.rsplit('/').next().unwrap_or(file);
        match parse_ruleset_filename(base) {
            None => problems.push(format!(
                "文件名不符合 ruleset-<region>-<year>.json: {}",
                base
            )),
            Some((region, year_s)) => {
                if region != ruleset.region_code() {
                    problems.push(format!(
                        "文件名地区码 {} 与内部 region_code {} 不一致",
                        quote(&region),
                        quote(&ruleset.region_code())
                    ));
                }
                if year_s.parse::<i64>().ok() != Some(ruleset.year()) {
                    problems.push(format!(
                        "文件名年度 {} 与内部 year {} 不一致",
                        quote(&year_s),
                        ruleset.year()
                    ));
                }
            }
        }
    }
    for entry in ruleset.entries().values() {
        check_status(entry, &mut problems);
        check_source(entry, &mut problems);
    }
    if !problems.is_empty() {
        return Err(render_lcc(
            &format!("参数包校验失败（{}）", ruleset.coordinate_repr()),
            &problems,
        ));
    }
    Ok(())
}

fn validate_constants(constants: &Constants) -> Result<(), String> {
    let mut problems: Vec<String> = Vec::new();
    let entries = constants.entries();
    if entries.is_empty() {
        problems.push("常数包为空".to_string());
    }
    for entry in entries.values() {
        check_status(entry, &mut problems);
        if !entry.is_verified() {
            continue;
        }
        let basis_ok = match entry.raw.get("basis") {
            Some(JsonValue::Array(a)) => !a.is_empty(),
            Some(v) => v.truthy(),
            None => false,
        };
        if !basis_ok {
            problems.push(format!(
                "{}: status=verified 但缺 basis（条款依据）",
                entry.path
            ));
        }
        let src = entry.source();
        if !src.get("channel").is_some_and(|v| v.truthy()) {
            problems.push(format!(
                "{}: status=verified 但缺 source.channel",
                entry.path
            ));
        }
    }
    if !problems.is_empty() {
        return Err(render_lcc("法定常数包校验失败", &problems));
    }
    Ok(())
}

fn load_ruleset(region_code: &str, year: i64) -> Result<Ruleset, String> {
    let filename = format!("ruleset-{}-{}.json", region_code, year);
    if data::file(SLUG, &filename).is_none() {
        let mut available: Vec<String> = data::listing()
            .into_iter()
            .filter(|(o, n)| *o == SLUG && parse_ruleset_filename(n).is_some())
            .map(|(_, n)| n.to_string())
            .collect();
        available.sort();
        let avail_text = if available.is_empty() {
            "（无）".to_string()
        } else {
            available.join(", ")
        };
        return Err(format!(
            "无坐标 ({}, {}) 对应的参数包（期望文件 {}）。可用规则包: {}",
            region_code, year, filename, avail_text
        ));
    }
    let raw = data::json_static(SLUG, &filename);
    let ruleset = Ruleset {
        raw,
        source_file: Some(filename),
    };
    validate_ruleset(&ruleset)?;
    Ok(ruleset)
}

fn load_constants() -> Result<Constants, String> {
    let raw = data::json_static(SLUG, "constants.json");
    let constants = Constants { raw };
    validate_constants(&constants)?;
    Ok(constants)
}

struct EffectiveRuleset<'a> {
    ruleset: &'a Ruleset,
    constants: &'a Constants,
    allow_pending: bool,
    r_entries: BTreeMap<String, ParamEntry>,
    c_entries: BTreeMap<String, ParamEntry>,
}

impl<'a> EffectiveRuleset<'a> {
    fn new(
        ruleset: &'a Ruleset,
        constants: &'a Constants,
        allow_pending: bool,
    ) -> EffectiveRuleset<'a> {
        EffectiveRuleset {
            ruleset,
            constants,
            allow_pending,
            r_entries: ruleset.entries(),
            c_entries: constants.entries(),
        }
    }

    fn gate_check(&self, entry: &ParamEntry, kind: &str) -> Result<(), String> {
        if entry.status() == "pending" && !self.allow_pending {
            let msg = if kind == "param" {
                format!("参数 {} 未核对（pending）", entry.path)
            } else {
                format!("常数 {} 未核对（pending）", entry.path)
            };
            return Err(render_lcc(&msg, &[PENDING_HINT.to_string()]));
        }
        Ok(())
    }

    fn param_entry(&self, name: &str) -> Result<&ParamEntry, String> {
        let key = format!("params.{}", name);
        let entry = self
            .r_entries
            .get(&key)
            .ok_or_else(|| format!("参数包 {} 缺少条目 {}", self.ruleset.coordinate_repr(), key))?;
        self.gate_check(entry, "param")?;
        Ok(entry)
    }

    fn param_dec(&self, name: &str) -> Result<PyDec, String> {
        let entry = self.param_entry(name)?;
        match entry.value()? {
            ParamValue::Dec(d) => Ok(d),
            ParamValue::Json(v) => to_decimal(&v, name),
        }
    }

    fn const_entry(&self, path: &str) -> Result<&ParamEntry, String> {
        let entry = self
            .c_entries
            .get(path)
            .ok_or_else(|| format!("常数包缺少条目 {}", path))?;
        self.gate_check(entry, "const")?;
        Ok(entry)
    }

    fn const_dec(&self, path: &str) -> Result<PyDec, String> {
        let entry = self.const_entry(path)?;
        match entry.value()? {
            ParamValue::Dec(d) => Ok(d),
            ParamValue::Json(v) => to_decimal(&v, path),
        }
    }

    fn region_name(&self) -> String {
        self.ruleset.region_name()
    }
    fn social_avg_wage_monthly(&self) -> Result<PyDec, String> {
        self.param_dec("social_avg_wage_monthly")
    }
    fn min_wage_monthly(&self) -> Result<PyDec, String> {
        self.param_dec("min_wage_monthly")
    }
    fn calendar_check(&self) -> Result<(), String> {
        let entry = self
            .r_entries
            .get("params.holiday_calendar")
            .ok_or_else(|| {
                format!(
                    "参数包 {} 缺少条目 params.holiday_calendar",
                    self.ruleset.coordinate_repr()
                )
            })?;
        self.gate_check(entry, "param")
    }
    fn holiday_day_type(&self, day: &str) -> Result<String, String> {
        self.calendar_check()?;
        Ok(self.ruleset.holiday_day_type(day))
    }
    fn severance_cap_multiple(&self) -> Result<PyDec, String> {
        self.const_dec("severance.cap_multiple_of_social_avg")
    }
    fn severance_cap_years(&self) -> Result<PyDec, String> {
        self.const_dec("severance.cap_years")
    }
    fn avg_wage_months(&self) -> Result<PyDec, String> {
        self.const_dec("severance.avg_wage_months")
    }
    fn full_year_threshold_months(&self) -> Result<PyDec, String> {
        self.const_dec("severance.rounding.full_year_threshold_months")
    }
    fn round_up_to_year(&self) -> Result<PyDec, String> {
        self.const_dec("severance.rounding.round_up_to_year")
    }
    fn round_down_to_half_month(&self) -> Result<PyDec, String> {
        self.const_dec("severance.rounding.round_down_to_half_month")
    }
    fn compensation_multiple(&self) -> Result<PyDec, String> {
        self.const_dec("severance.compensation_multiple")
    }
    fn overtime_rate(&self, kind: &str) -> Result<PyDec, String> {
        self.const_dec(&format!("overtime.rates.{}", kind))
    }
    fn overtime_standard_daily_hours(&self) -> Result<PyDec, String> {
        self.const_dec("overtime.standard_daily_hours")
    }
    fn monthly_pay_days(&self) -> Result<PyDec, String> {
        self.const_dec("annual_leave.monthly_pay_days")
    }
    fn entitlement_tiers(&self) -> Result<Vec<Tier>, String> {
        let mut tiers = Vec::new();
        let annual = self
            .constants
            .raw
            .get("constants")
            .filter(|v| v.truthy())
            .and_then(|c| c.get("annual_leave"))
            .filter(|v| v.truthy());
        if let Some(a) = annual {
            if let Some(items) = a.get("entitlement_tiers").and_then(|v| v.as_array()) {
                for (index, tier) in items.iter().enumerate() {
                    self.const_entry(&format!("annual_leave.entitlement_tiers[{}]", index))?;
                    let min = to_decimal(
                        tier.get("min_service_years").unwrap_or(&JsonValue::Null),
                        "min_service_years",
                    )?;
                    let max = match tier.get("max_service_years_exclusive") {
                        None | Some(JsonValue::Null) => None,
                        Some(v) => Some(to_decimal(v, "max_service_years_exclusive")?),
                    };
                    let days = to_decimal(tier.get("days").unwrap_or(&JsonValue::Null), "days")?;
                    tiers.push(Tier { min, max, days });
                }
            }
        }
        if tiers.is_empty() {
            return Err("常数包缺少 annual_leave.entitlement_tiers".to_string());
        }
        Ok(tiers)
    }
    fn unused_multiple(&self) -> Result<PyDec, String> {
        self.const_dec("annual_leave.unused_multiple")
    }
    fn already_paid_portion(&self) -> Result<PyDec, String> {
        self.const_dec("annual_leave.already_paid_portion")
    }
    fn days_per_year(&self) -> Result<PyDec, String> {
        self.const_dec("annual_leave.days_per_year")
    }
    fn double_wage_start_after_months(&self) -> Result<PyDec, String> {
        self.const_dec("double_wage.start_after_months")
    }
    fn double_wage_max_months(&self) -> Result<PyDec, String> {
        self.const_dec("double_wage.max_months")
    }
    fn double_wage_difference_multiple(&self) -> Result<PyDec, String> {
        self.const_dec("double_wage.difference_multiple")
    }
}

struct Tier {
    min: PyDec,
    max: Option<PyDec>,
    days: PyDec,
}

fn effective_ruleset<'a>(
    ruleset: &'a Ruleset,
    constants: &'a Constants,
    allow_pending: bool,
) -> Result<EffectiveRuleset<'a>, String> {
    if !allow_pending {
        let pending = pending_entries(ruleset, Some(constants));
        if !pending.is_empty() {
            let mut details = pending.clone();
            details.push(PENDING_HINT.to_string());
            return Err(render_lcc(
                &format!(
                    "门控拦截：{} 个条目尚未核对（pending），不得进入计算路径",
                    pending.len()
                ),
                &details,
            ));
        }
    }
    Ok(EffectiveRuleset::new(ruleset, constants, allow_pending))
}

// ------------------------------------------------------------------ model

struct OvertimeEntry {
    date: Date,
    hours: PyDec,
    kind: String,
}

struct EmploymentFacts {
    region_code: String,
    year: i64,
    hire_date: Date,
    terminate_date: Option<Date>,
    monthly_wages: Vec<PyDec>,
    work_system: String,
    cumulative_service_years: PyDec,
    contract_signed: bool,
    contract_signed_date: Option<Date>,
    overtime: Vec<OvertimeEntry>,
    annual_leave_taken_days: PyDec,
}

struct TerminationFacts {
    ground: String,
    notified_30d_in_advance: Option<bool>,
    #[allow(dead_code)]
    employee_fault: bool,
    #[allow(dead_code)]
    mutual_agreement: bool,
}

struct CaseInput {
    employment: EmploymentFacts,
    termination: Option<TerminationFacts>,
}

impl OvertimeEntry {
    fn from_dict(raw: &JsonValue, index: usize) -> Result<OvertimeEntry, String> {
        if raw.as_object().is_none() {
            return Err(format!("overtime[{}]: 应为对象", index));
        }
        let kind = get_str_default(raw, "kind", "auto");
        if kind != "auto" && !OVERTIME_KINDS.contains(&kind.as_str()) {
            return Err(format!(
                "overtime[{}]: kind 非法 {}，应为 auto 或 {}",
                index,
                quote(&kind),
                OVERTIME_KINDS.join("/")
            ));
        }
        let hours = match raw.get("hours") {
            Some(v) => to_decimal(v, &format!("overtime[{}].hours", index))?,
            None => to_decimal(&JsonValue::Int(0), &format!("overtime[{}].hours", index))?,
        };
        if hours.cmp_val(&PyDec::zero()) == Ordering::Less {
            return Err(format!("overtime[{}].hours 不得为负", index));
        }
        let date = parse_date(raw.get("date"), &format!("overtime[{}].date", index))?;
        Ok(OvertimeEntry { date, hours, kind })
    }
}

fn get_dec_or_zero(raw: &JsonValue, key: &str, field: &str) -> Result<PyDec, String> {
    match raw.get(key) {
        Some(v) => to_decimal(v, field),
        None => to_decimal(&JsonValue::Int(0), field),
    }
}

impl EmploymentFacts {
    fn from_dict(raw: &JsonValue) -> Result<EmploymentFacts, String> {
        if raw.as_object().is_none() {
            return Err("employment 事实应为对象".to_string());
        }
        let region_code = match raw.get("region_code") {
            Some(v) if v.truthy() => py_strip(&py_str(v)).to_string(),
            _ => String::new(),
        };
        if region_code.is_empty() {
            return Err("employment.region_code 必填（地区×年度参数坐标）".to_string());
        }
        let Some(year) = py_int_opt(raw.get("year")) else {
            return Err("employment.year 必填且为四位年度".to_string());
        };
        let hire_date = parse_date(raw.get("hire_date"), "employment.hire_date")?;
        let mut terminate_date = None;
        if truthy_opt(raw.get("terminate_date")) {
            let td = parse_date(raw.get("terminate_date"), "employment.terminate_date")?;
            if td < hire_date {
                return Err("employment.terminate_date 早于 hire_date（日期区间倒置）".to_string());
            }
            terminate_date = Some(td);
        }
        let work_system = get_str_default(raw, "work_system", "standard");
        if !WORK_SYSTEMS.contains(&work_system.as_str()) {
            return Err(format!(
                "employment.work_system 非法 {}，应为 {}",
                quote(&work_system),
                WORK_SYSTEMS.join("/")
            ));
        }
        let mut wages = Vec::new();
        if let Some(JsonValue::Array(items)) = raw.get("monthly_wages").filter(|v| v.truthy()) {
            for (index, item) in items.iter().enumerate() {
                let value = to_decimal(item, &format!("employment.monthly_wages[{}]", index))?;
                if value.cmp_val(&PyDec::zero()) == Ordering::Less {
                    return Err(format!("employment.monthly_wages[{}] 不得为负", index));
                }
                wages.push(value);
            }
        }
        let service_years = get_dec_or_zero(
            raw,
            "cumulative_service_years",
            "employment.cumulative_service_years",
        )?;
        if service_years.cmp_val(&PyDec::zero()) == Ordering::Less {
            return Err("employment.cumulative_service_years 不得为负".to_string());
        }
        let taken = get_dec_or_zero(
            raw,
            "annual_leave_taken_days",
            "employment.annual_leave_taken_days",
        )?;
        if taken.cmp_val(&PyDec::zero()) == Ordering::Less {
            return Err("employment.annual_leave_taken_days 不得为负".to_string());
        }
        let mut contract_signed_date = None;
        if truthy_opt(raw.get("contract_signed_date")) {
            contract_signed_date = Some(parse_date(
                raw.get("contract_signed_date"),
                "employment.contract_signed_date",
            )?);
        }
        let mut overtime = Vec::new();
        if let Some(JsonValue::Array(items)) = raw.get("overtime").filter(|v| v.truthy()) {
            for (index, item) in items.iter().enumerate() {
                overtime.push(OvertimeEntry::from_dict(item, index)?);
            }
        }
        let contract_signed = match raw.get("contract_signed") {
            None => true,
            Some(v) => v.truthy(),
        };
        Ok(EmploymentFacts {
            region_code,
            year,
            hire_date,
            terminate_date,
            monthly_wages: wages,
            work_system,
            cumulative_service_years: service_years,
            contract_signed,
            contract_signed_date,
            overtime,
            annual_leave_taken_days: taken,
        })
    }
}

impl TerminationFacts {
    fn from_dict(raw: &JsonValue) -> Result<TerminationFacts, String> {
        if raw.as_object().is_none() {
            return Err("termination 事实应为对象".to_string());
        }
        let ground = match raw.get("ground") {
            Some(v) if v.truthy() => py_strip(&py_str(v)).to_string(),
            _ => String::new(),
        };
        if !TERMINATION_GROUNDS.contains(&ground.as_str()) {
            return Err(format!(
                "termination.ground 非法 {}，应为 {}",
                quote(&ground),
                TERMINATION_GROUNDS.join(" / ")
            ));
        }
        let notified = match raw.get("notified_30d_in_advance") {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(v.truthy()),
        };
        Ok(TerminationFacts {
            ground,
            notified_30d_in_advance: notified,
            employee_fault: raw.get("employee_fault").is_some_and(|v| v.truthy()),
            mutual_agreement: raw.get("mutual_agreement").is_some_and(|v| v.truthy()),
        })
    }
}

impl CaseInput {
    fn from_dict(raw: &JsonValue) -> Result<CaseInput, String> {
        if raw.as_object().is_none() {
            return Err("输入应为 JSON 对象".to_string());
        }
        if !raw
            .as_object()
            .unwrap()
            .iter()
            .any(|(k, _)| k == "employment")
        {
            return Err("输入缺少 employment 段".to_string());
        }
        let termination = if truthy_opt(raw.get("termination")) {
            Some(TerminationFacts::from_dict(
                raw.get("termination").unwrap(),
            )?)
        } else {
            None
        };
        let employment = EmploymentFacts::from_dict(raw.get("employment").unwrap())?;
        Ok(CaseInput {
            employment,
            termination,
        })
    }
}

// ------------------------------------------------------------------ engines

fn monthly_average(wages: &[PyDec], ruleset: &EffectiveRuleset) -> Result<PyDec, String> {
    let window = ruleset.avg_wage_months()?.to_i64_trunc() as usize;
    let sample: &[PyDec] = if window > 0 && wages.len() > window {
        &wages[wages.len() - window..]
    } else {
        wages
    };
    let mut sum = PyDec::zero();
    for w in sample {
        sum = sum.add(w);
    }
    sum.div(&PyDec::from_i64(sample.len() as i64))
        .ok_or_else(|| "division by zero".to_string())
}

fn months_and_remainder(start: Date, end: Date) -> Result<(i64, i64), String> {
    let mut months = (end.y - start.y) * 12 + (end.m as i64 - start.m as i64);
    if start.add_months(months)? > end {
        months -= 1;
    }
    let anchor = start.add_months(months)?;
    Ok((months, end.diff_days(&anchor)))
}

fn service_years_for_compensation(
    hire_date: Date,
    terminate_date: Date,
    ruleset: &EffectiveRuleset,
) -> Result<PyDec, String> {
    if terminate_date < hire_date {
        return Err("终止日期早于起始日期，无法计算工作年限".to_string());
    }
    let (months, remainder) = months_and_remainder(hire_date, terminate_date)?;
    let mut service_months = PyDec::from_i64(months);
    if remainder >= 15 {
        let half = PyDec::parse("0.5").unwrap();
        service_months = service_months.add(&half);
    }
    let div12 = service_months
        .div(&PyDec::from_i64(12))
        .ok_or_else(|| "division".to_string())?;
    let full_years = PyDec::from_i64(div12.to_i64_floor());
    let rem_months = service_months.sub(&full_years.mul(&PyDec::from_i64(12)));
    let threshold = ruleset.full_year_threshold_months()?;
    if rem_months.cmp_val(&threshold) != Ordering::Less {
        return Ok(full_years.add(&ruleset.round_up_to_year()?));
    }
    if rem_months.cmp_val(&PyDec::zero()) == Ordering::Greater {
        return Ok(full_years.add(&ruleset.round_down_to_half_month()?));
    }
    Ok(full_years)
}

fn formula_by_ground(ground: &str) -> Option<&'static str> {
    match ground {
        "mutual_agreement" => Some("N"),
        "employee_fault_dismissal" => Some("none"),
        "employer_unilateral_no_fault" => Some("N"),
        "economic_layoff" => Some("N"),
        "illegal_termination" => Some("2N"),
        "contract_expiry_employer_no_renewal" => Some("N"),
        "employee_resignation_art38" => Some("N"),
        "employee_resignation_voluntary" => Some("none"),
        _ => None,
    }
}

fn reason_by_ground(ground: &str) -> &'static str {
    match ground {
        "mutual_agreement" => "协商一致解除（第 36 条）→ 应支付经济补偿",
        "employee_fault_dismissal" => "劳动者过错解除（第 39 条）→ 无需支付经济补偿",
        "employer_unilateral_no_fault" => "无过失性辞退（第 40 条）",
        "economic_layoff" => "经济性裁员（第 41 条）→ 应支付经济补偿",
        "illegal_termination" => "违法解除（第 48/87 条）→ 支付赔偿金",
        "contract_expiry_employer_no_renewal" => {
            "合同到期用人单位不续订（第 46 条第 5 项）→ 应支付经济补偿"
        }
        "employee_resignation_art38" => "劳动者被迫解除（第 38 条）→ 应支付经济补偿",
        "employee_resignation_voluntary" => "劳动者主动辞职 → 无需支付经济补偿",
        _ => "",
    }
}

fn formula_basis_ids(formula: &str) -> Vec<String> {
    match formula {
        "N" => vec!["LCL-46".to_string(), "LCL-47".to_string()],
        "N+1" => vec!["LCL-40".to_string(), "LCL-47".to_string()],
        "2N" => vec!["LCL-48".to_string(), "LCL-87".to_string()],
        _ => vec![],
    }
}

struct FormulaDecision {
    ground: String,
    formula: String,
    basis: Vec<String>,
    reason: String,
}

fn determine_formula(termination: &TerminationFacts) -> Result<FormulaDecision, String> {
    let ground = termination.ground.as_str();
    if formula_by_ground(ground).is_none() {
        return Err(format!("未知解除情形 {}", quote(ground)));
    }
    let (formula, reason) = if ground == "employer_unilateral_no_fault" {
        if !termination.notified_30d_in_advance.unwrap_or(false) {
            (
                "N+1".to_string(),
                "无过失性辞退（第 40 条）且未提前 30 日通知 → 额外支付一个月工资（代通知金）"
                    .to_string(),
            )
        } else {
            (
                "N".to_string(),
                "无过失性辞退（第 40 条）已提前 30 日通知 → 仅支付经济补偿".to_string(),
            )
        }
    } else {
        (
            formula_by_ground(ground).unwrap().to_string(),
            reason_by_ground(ground).to_string(),
        )
    };
    let basis = formula_basis_ids(&formula);
    Ok(FormulaDecision {
        ground: ground.to_string(),
        formula,
        basis,
        reason,
    })
}

fn type_average(wages: &[PyDec], ruleset: &EffectiveRuleset) -> Result<PyDec, String> {
    if wages.is_empty() {
        return Err("经济补偿计算需要 monthly_wages（解除前月工资序列）".to_string());
    }
    monthly_average(wages, ruleset)
}

fn severance_compute(
    facts: &EmploymentFacts,
    termination: Option<&TerminationFacts>,
    ruleset: &EffectiveRuleset,
) -> Result<JsonValue, String> {
    let Some(termination) = termination else {
        return Err("经济补偿计算需要 termination 段（解除情形）".to_string());
    };
    let Some(terminate_date) = facts.terminate_date else {
        return Err("经济补偿计算需要 terminate_date（工作年限终点）".to_string());
    };
    let decision = determine_formula(termination)?;
    let formula = decision.formula.clone();
    let service_years = service_years_for_compensation(facts.hire_date, terminate_date, ruleset)?;
    let wages = &facts.monthly_wages;
    if wages.is_empty() {
        return Err("经济补偿计算需要 monthly_wages（解除前月工资序列）".to_string());
    }
    let avg = type_average(wages, ruleset)?;
    let min_wage = ruleset.min_wage_monthly()?;
    let min_wage_applied = avg.cmp_val(&min_wage) == Ordering::Less;
    let basis_wage = if min_wage_applied {
        min_wage.clone()
    } else {
        avg.clone()
    };
    let cap_base = ruleset
        .social_avg_wage_monthly()?
        .mul(&ruleset.severance_cap_multiple()?);
    let cap_applied = basis_wage.cmp_val(&cap_base) == Ordering::Greater;
    let calc_base = if cap_applied {
        cap_base.clone()
    } else {
        basis_wage.clone()
    };
    let mut years_used = service_years.clone();
    if cap_applied && years_used.cmp_val(&ruleset.severance_cap_years()?) == Ordering::Greater {
        years_used = ruleset.severance_cap_years()?;
    }
    let amount = if formula == "none" {
        PyDec::zero()
    } else if formula == "2N" {
        calc_base
            .mul(&years_used)
            .mul(&ruleset.compensation_multiple()?)
    } else {
        let mut a = calc_base.mul(&years_used);
        if formula == "N+1" {
            a = a.add(wages.last().unwrap());
        }
        a
    };
    let window = ruleset.avg_wage_months()?.to_i64_trunc() as usize;
    let sample_count = wages.len().min(window);
    let mut steps: Vec<String> = Vec::new();
    steps.push(format!("口径判定：{}", decision.reason));
    steps.push(format!("工作年限取整：{} 年", service_years.to_py_str()));
    steps.push(format!(
        "月工资口径：解除前 {} 个月平均应得工资 = {}",
        sample_count,
        qstr(&avg)?
    ));
    if min_wage_applied {
        steps.push(format!("最低工资下限生效：取 {} 元", min_wage.to_py_str()));
    }
    if cap_applied {
        steps.push(format!(
            "三倍封顶生效：基数取 {} 元（社平工资 × 倍数）",
            qstr(&cap_base)?
        ));
        steps.push(format!(
            "封顶时年限不超过上限：年限取 {} 年",
            years_used.to_py_str()
        ));
    }
    if formula == "none" {
        steps.push("该情形无需支付经济补偿 → 金额 0".to_string());
    } else if formula == "2N" {
        steps.push("违法解除赔偿金 = 基数 × 年限 × 赔偿金倍数".to_string());
    } else if formula == "N+1" {
        steps.push(format!(
            "经济补偿 = 基数 × 年限；代通知金 = 上一个月工资 {}",
            qstr(wages.last().unwrap())?
        ));
    } else {
        steps.push("经济补偿 = 基数 × 年限".to_string());
    }
    Ok(JsonValue::obj(vec![
        ("formula", JsonValue::str(formula)),
        ("ground", JsonValue::str(decision.ground)),
        ("service_years", JsonValue::str(service_years.to_py_str())),
        ("monthly_wage_avg", JsonValue::str(qstr(&avg)?)),
        (
            "last_month_wage",
            JsonValue::str(qstr(wages.last().unwrap())?),
        ),
        ("min_wage_applied", JsonValue::Bool(min_wage_applied)),
        ("cap_applied", JsonValue::Bool(cap_applied)),
        ("cap_base", JsonValue::str(qstr(&cap_base)?)),
        ("basis_wage", JsonValue::str(qstr(&calc_base)?)),
        ("years_used", JsonValue::str(years_used.to_py_str())),
        ("years_capped", JsonValue::str(years_used.to_py_str())),
        ("amount", JsonValue::str(qstr(&amount)?)),
        (
            "steps",
            JsonValue::Array(steps.into_iter().map(JsonValue::str).collect()),
        ),
        (
            "basis",
            JsonValue::Array(
                decision
                    .basis
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        ("reason", JsonValue::str(decision.reason)),
    ]))
}

fn rate_kind_by_day_type(day_type: &str) -> &'static str {
    match day_type {
        "statutory_holiday" => "statutory_holiday",
        "rest_day" => "rest_day_no_compensatory",
        "adjusted_workday" => "rest_day_no_compensatory",
        _ => "workday_extension",
    }
}

fn kind_to_day_type(kind: &str) -> &'static str {
    match kind {
        "workday_extension" => "workday",
        "rest_day" => "rest_day",
        _ => "statutory_holiday",
    }
}

fn overtime_compute(
    facts: &EmploymentFacts,
    ruleset: &EffectiveRuleset,
) -> Result<JsonValue, String> {
    let wages = &facts.monthly_wages;
    if wages.is_empty() {
        return Err("加班费计算需要 monthly_wages（月工资序列）".to_string());
    }
    let mut base = monthly_average(wages, ruleset)?;
    let min_wage = ruleset.min_wage_monthly()?;
    let min_wage_applied = base.cmp_val(&min_wage) == Ordering::Less;
    if min_wage_applied {
        base = min_wage.clone();
    }
    let hourly = base
        .div(&ruleset.monthly_pay_days()?)
        .ok_or_else(|| "division".to_string())?
        .div(&ruleset.overtime_standard_daily_hours()?)
        .ok_or_else(|| "division".to_string())?;
    let mut entries: Vec<JsonValue> = Vec::new();
    let mut total = PyDec::zero();
    for item in &facts.overtime {
        let (day_type, source) = if item.kind == "auto" {
            (ruleset.holiday_day_type(&item.date.iso())?, "calendar")
        } else {
            (kind_to_day_type(&item.kind).to_string(), "explicit")
        };
        let rate = ruleset.overtime_rate(rate_kind_by_day_type(&day_type))?;
        let amount = hourly.mul(&item.hours).mul(&rate);
        total = total.add(&amount);
        entries.push(JsonValue::obj(vec![
            ("date", JsonValue::str(item.date.iso())),
            ("day_type", JsonValue::str(day_type)),
            ("rate", JsonValue::str(rate.to_py_str())),
            ("hours", JsonValue::str(item.hours.to_py_str())),
            ("entry_amount", JsonValue::str(qstr(&amount)?)),
            ("day_type_source", JsonValue::str(source)),
        ]));
    }
    let mut steps: Vec<String> = Vec::new();
    steps.push(format!("加班基数：月平均应得工资 = {} 元", qstr(&base)?));
    if min_wage_applied {
        steps.push(format!(
            "最低工资下限生效：基数取 {} 元",
            min_wage.to_py_str()
        ));
    }
    steps.push(format!(
        "小时工资 = 基数 ÷（月计薪天数 × 日标准工时）= {}",
        qstr(&hourly)?
    ));
    steps.push(format!("逐条按日历日期类型取倍率：{} 条", entries.len()));
    steps.push(format!("加班费合计 = {}", qstr(&total)?));
    Ok(JsonValue::obj(vec![
        ("hourly_base", JsonValue::str(hourly.to_py_str())),
        ("min_wage_applied", JsonValue::Bool(min_wage_applied)),
        ("entries", JsonValue::Array(entries)),
        ("total", JsonValue::str(qstr(&total)?)),
        ("amount", JsonValue::str(qstr(&total)?)),
        ("work_system", JsonValue::str(facts.work_system.clone())),
        (
            "steps",
            JsonValue::Array(steps.into_iter().map(JsonValue::str).collect()),
        ),
        (
            "basis",
            JsonValue::Array(vec![JsonValue::str("LL-44"), JsonValue::str("LL-36")]),
        ),
    ]))
}

fn annual_leave_compute(
    facts: &EmploymentFacts,
    ruleset: &EffectiveRuleset,
) -> Result<JsonValue, String> {
    let Some(terminate_date) = facts.terminate_date else {
        return Err("年休假折算需要 terminate_date（当年度折算终点）".to_string());
    };
    let wages = &facts.monthly_wages;
    if wages.is_empty() {
        return Err("年休假折算需要 monthly_wages（月工资序列）".to_string());
    }
    let mut entitlement = PyDec::zero();
    for tier in ruleset.entitlement_tiers()? {
        let ge_low = facts.cumulative_service_years.cmp_val(&tier.min) != Ordering::Less;
        let lt_high = match &tier.max {
            None => true,
            Some(h) => facts.cumulative_service_years.cmp_val(h) == Ordering::Less,
        };
        if ge_low && lt_high {
            entitlement = tier.days;
            break;
        }
    }
    let year_start = Date::new(terminate_date.y, 1, 1)?;
    let elapsed_days = terminate_date.diff_days(&year_start) + 1;
    let prorated = PyDec::from_i64(elapsed_days)
        .div(&ruleset.days_per_year()?)
        .ok_or_else(|| "division".to_string())?
        .mul(&entitlement);
    let unused_raw = prorated.sub(&facts.annual_leave_taken_days);
    let mut unused_int = unused_raw.to_i64_floor().max(0);
    let unused_days = PyDec::from_i64(unused_int);
    let monthly = monthly_average(wages, ruleset)?;
    let daily = monthly
        .div(&ruleset.monthly_pay_days()?)
        .ok_or_else(|| "division".to_string())?;
    let payable_total = daily.mul(&unused_days).mul(&ruleset.unused_multiple()?);
    let already_paid = daily
        .mul(&unused_days)
        .mul(&ruleset.already_paid_portion()?);
    let additional = payable_total.sub(&already_paid);
    let mut steps: Vec<String> = Vec::new();
    steps.push(format!(
        "年度应休天数（按累计工作年限分档）：{} 天",
        entitlement.to_py_str()
    ));
    steps.push(format!(
        "当年度已过日历天数：{} 天 → 折算应休 {} 天",
        elapsed_days,
        py_format_fixed(prorated.to_f64(), 6)
    ));
    steps.push(format!(
        "扣除当年度已安排 {} 天后，应休未休天数（向下取整）= {} 天",
        facts.annual_leave_taken_days.to_py_str(),
        unused_days.to_py_str()
    ));
    steps.push(format!(
        "日工资 = 月平均应得工资 {} 元 ÷ 月计薪天数 = {} 元",
        qstr(&monthly)?,
        daily.to_py_str()
    ));
    steps.push(format!(
        "未休年休假工资报酬（另付部分）= 日工资 × 未休天数 ×（未休倍数 − 已付比例）= {} 元",
        qstr(&additional)?
    ));
    if unused_int == 0 && unused_raw.to_i64_floor() < 0 {
        unused_int = 0;
    }
    let _ = unused_int;
    Ok(JsonValue::obj(vec![
        ("entitlement_days", JsonValue::str(entitlement.to_py_str())),
        ("prorated_days", JsonValue::str(prorated.to_py_str())),
        (
            "taken_days",
            JsonValue::str(facts.annual_leave_taken_days.to_py_str()),
        ),
        ("unused_days", JsonValue::str(unused_days.to_py_str())),
        ("daily_wage", JsonValue::str(daily.to_py_str())),
        ("monthly_wage", JsonValue::str(qstr(&monthly)?)),
        ("payable_total", JsonValue::str(qstr(&payable_total)?)),
        ("already_paid", JsonValue::str(qstr(&already_paid)?)),
        ("additional_due", JsonValue::str(qstr(&additional)?)),
        ("amount", JsonValue::str(qstr(&additional)?)),
        (
            "steps",
            JsonValue::Array(steps.into_iter().map(JsonValue::str).collect()),
        ),
        (
            "basis",
            JsonValue::Array(
                [
                    "ALR-3",
                    "ALR-5",
                    "MOHRSS-ORDER-1-ART10",
                    "MOHRSS-ORDER-1-ART11",
                    "MOHRSS-ORDER-1-ART12",
                ]
                .iter()
                .map(|s| JsonValue::str(*s))
                .collect(),
            ),
        ),
    ]))
}

fn double_wage_compute(
    facts: &EmploymentFacts,
    ruleset: &EffectiveRuleset,
) -> Result<JsonValue, String> {
    if facts.contract_signed {
        let basis = JsonValue::Array(vec![JsonValue::str("LCL-82")]);
        return Ok(JsonValue::obj(vec![
            ("signed", JsonValue::Bool(true)),
            ("months", JsonValue::Int(0)),
            ("total_difference", JsonValue::str(qstr(&PyDec::zero())?)),
            ("amount", JsonValue::str(qstr(&PyDec::zero())?)),
            (
                "steps",
                JsonValue::Array(vec![JsonValue::str(
                    "已订立书面劳动合同 → 不产生二倍工资差额",
                )]),
            ),
            ("basis", basis),
        ]));
    }
    let wages = &facts.monthly_wages;
    if wages.is_empty() {
        return Err("二倍工资计算需要 monthly_wages（月工资序列）".to_string());
    }
    let hire = facts.hire_date;
    let start_after = ruleset.double_wage_start_after_months()?.to_i64_trunc();
    let max_months = ruleset.double_wage_max_months()?.to_i64_trunc();
    let start = hire.add_months(start_after)?.add_days(1)?;
    let hard_end = hire.add_months(start_after + max_months)?;
    let mut end = facts.terminate_date.unwrap_or(hard_end);
    if end > hard_end {
        end = hard_end;
    }
    let months_count: i64 = if end < start {
        0
    } else {
        months_and_remainder(start, end)?.0 + 1
    };
    let monthly = monthly_average(wages, ruleset)?;
    let multiple = ruleset.double_wage_difference_multiple()?;
    let difference = monthly.mul(&PyDec::from_i64(months_count)).mul(&multiple);
    let mut detail: Vec<JsonValue> = Vec::new();
    for index in 0..months_count {
        let month = start.add_months(index)?;
        detail.push(JsonValue::obj(vec![
            ("month", JsonValue::str(month.ym())),
            ("due", JsonValue::str(qstr(&monthly)?)),
            ("paid", JsonValue::str(qstr(&PyDec::zero())?)),
            ("difference", JsonValue::str(qstr(&monthly.mul(&multiple))?)),
        ]));
    }
    let mut steps: Vec<String> = Vec::new();
    steps.push(format!(
        "用工之日：{}；起算日（满一个月次日）：{}",
        hire.iso(),
        start.iso()
    ));
    steps.push(format!(
        "计算区间：{} 至 {}（上限为用工满一年之日）",
        start.iso(),
        end.iso()
    ));
    steps.push(format!("区间月数（首尾含当月）：{} 个月", months_count));
    steps.push(format!(
        "月工资基数：{} 元 → 二倍工资差额 = 基数 × 月数 × 差额倍数 = {} 元",
        qstr(&monthly)?,
        qstr(&difference)?
    ));
    Ok(JsonValue::obj(vec![
        ("signed", JsonValue::Bool(false)),
        ("start_date", JsonValue::str(start.iso())),
        ("end_date", JsonValue::str(end.iso())),
        ("months", JsonValue::Int(months_count)),
        ("monthly_wage", JsonValue::str(qstr(&monthly)?)),
        ("monthly_detail", JsonValue::Array(detail)),
        ("total_difference", JsonValue::str(qstr(&difference)?)),
        ("amount", JsonValue::str(qstr(&difference)?)),
        (
            "steps",
            JsonValue::Array(steps.into_iter().map(JsonValue::str).collect()),
        ),
        ("basis", JsonValue::Array(vec![JsonValue::str("LCL-82")])),
    ]))
}

// ------------------------------------------------------------------ pipeline

struct CalcResult {
    coordinate: (String, i64),
    ruleset_status: String,
    modules: BTreeMap<String, JsonValue>,
    notices: Vec<String>,
    preview: bool,
}

fn compute_full_calc(
    case: &CaseInput,
    modules: &[String],
    preview_req: bool,
) -> Result<CalcResult, String> {
    let employment = &case.employment;
    let ruleset = load_ruleset(&employment.region_code, employment.year)?;
    let constants = load_constants()?;
    let has_pending = !pending_entries(&ruleset, Some(&constants)).is_empty();
    let preview = preview_req && has_pending;
    let effective = effective_ruleset(&ruleset, &constants, preview)?;
    let mut result = CalcResult {
        coordinate: (effective.ruleset.region_code(), effective.ruleset.year()),
        ruleset_status: ruleset.status(),
        modules: BTreeMap::new(),
        notices: Vec::new(),
        preview,
    };
    let _ = effective.region_name();
    if preview {
        result.notices.push(
            "预览模式：参数条目存在未核对（pending）项，仅展示参数元信息，不输出任何金额结论。"
                .to_string(),
        );
    }
    if preview {
        return Ok(result);
    }
    let mut basis_ids: Vec<String> = Vec::new();
    for name in modules {
        let payload = if name == "severance" {
            if case.termination.is_none() {
                result
                    .notices
                    .push("未提供 termination 段，跳过经济补偿/赔偿金计算。".to_string());
                continue;
            }
            severance_compute(employment, case.termination.as_ref(), &effective)?
        } else if name == "overtime" {
            overtime_compute(employment, &effective)?
        } else if name == "annual_leave" {
            annual_leave_compute(employment, &effective)?
        } else if name == "double_wage" {
            double_wage_compute(employment, &effective)?
        } else {
            return Err(format!("未知计算模块 {}", quote(name)));
        };
        if let Some(JsonValue::Array(items)) = payload.get("basis") {
            for item in items {
                basis_ids.push(py_str(item));
            }
        }
        result.modules.insert(name.clone(), payload);
    }
    let mut unique: Vec<String> = Vec::new();
    for b in basis_ids {
        if !unique.contains(&b) {
            unique.push(b);
        }
    }
    let _ = unique;
    Ok(result)
}

// ------------------------------------------------------------------ findings

fn rule_by_module(name: &str) -> &'static str {
    match name {
        "severance" => RULE_SEVERANCE,
        "overtime" => RULE_OVERTIME,
        "annual_leave" => RULE_ANNUAL_LEAVE,
        _ => RULE_DOUBLE_WAGE,
    }
}

fn module_label(name: &str) -> String {
    match name {
        "severance" => "经济补偿/赔偿金".to_string(),
        "overtime" => "加班费".to_string(),
        "annual_leave" => "未休年休假折算".to_string(),
        "double_wage" => "未签书面劳动合同二倍工资".to_string(),
        other => other.to_string(),
    }
}

fn module_clause_for(name: &str, payload: &JsonValue) -> String {
    if name == "severance" {
        let formula = str_or_none(payload.get("formula"));
        match formula.as_str() {
            "N" => "LCL-47".to_string(),
            "N+1" => "LCL-40".to_string(),
            "2N" => "LCL-87".to_string(),
            "none" => "contract.caliber".to_string(),
            _ => "LCL-47".to_string(),
        }
    } else {
        match name {
            "overtime" => "LL-44".to_string(),
            "annual_leave" => "ALR-3".to_string(),
            _ => "LCL-82".to_string(),
        }
    }
}

fn str_or_none(v: Option<&JsonValue>) -> String {
    match v {
        None | Some(JsonValue::Null) => "None".to_string(),
        Some(x) => py_str(x),
    }
}

fn module_message(name: &str, payload: &JsonValue) -> String {
    let amounts = str_or_none(payload.get("amount"));
    let label = module_label(name);
    match name {
        "severance" => format!(
            "{}：口径 {}，工作年限 {} 年，金额 {} 元",
            label,
            str_or_none(payload.get("formula")),
            str_or_none(payload.get("years_used")),
            amounts
        ),
        "overtime" => {
            let n = payload
                .get("entries")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            format!(
                "{}：{} 条加班明细，合计 {} 元（小时工资基数 {}）",
                label,
                n,
                amounts,
                str_or_none(payload.get("hourly_base"))
            )
        }
        "annual_leave" => format!(
            "{}：应休 {} 天，未休 {} 天，另付 {} 元",
            label,
            str_or_none(payload.get("entitlement_days")),
            str_or_none(payload.get("unused_days")),
            amounts
        ),
        _ => format!(
            "{}：{} 个月，差额 {} 元",
            label,
            str_or_none(payload.get("months")),
            amounts
        ),
    }
}

fn module_evidence(name: &str, payload: &JsonValue) -> JsonValue {
    let keys: &[&str] = match name {
        "severance" => &[
            "formula",
            "ground",
            "service_years",
            "years_used",
            "monthly_wage_avg",
            "basis_wage",
            "cap_applied",
            "min_wage_applied",
            "amount",
        ],
        "overtime" => &["hourly_base", "min_wage_applied", "total", "amount"],
        "annual_leave" => &[
            "entitlement_days",
            "prorated_days",
            "taken_days",
            "unused_days",
            "daily_wage",
            "additional_due",
            "amount",
        ],
        _ => &[
            "signed",
            "start_date",
            "end_date",
            "months",
            "monthly_wage",
            "total_difference",
            "amount",
        ],
    };
    let mut evidence: Vec<(String, JsonValue)> = Vec::new();
    evidence.push(("module".to_string(), JsonValue::str(name.to_string())));
    let basis_ids = match payload.get("basis").filter(|v| v.truthy()) {
        Some(JsonValue::Array(a)) => JsonValue::Array(a.clone()),
        _ => JsonValue::Array(vec![]),
    };
    evidence.push(("basis_ids".to_string(), basis_ids));
    for key in keys {
        if let Some(value) = payload.get(key) {
            if !value.is_null() {
                let converted = match value {
                    JsonValue::Bool(_) => value.clone(),
                    other => JsonValue::str(py_str(other)),
                };
                evidence.push((key.to_string(), converted));
            }
        }
    }
    let steps = match payload.get("steps").filter(|v| v.truthy()) {
        Some(JsonValue::Array(a)) => JsonValue::Array(a.clone()),
        _ => JsonValue::Array(vec![]),
    };
    evidence.push(("steps".to_string(), steps));
    JsonValue::Object(evidence)
}

fn anchor_labor<'a>(basis: &'a Basis, clause_id: &str) -> Result<&'a Clause, OrganError> {
    basis.anchor(clause_id)
}

fn module_finding(name: &str, payload: &JsonValue, basis: &Basis) -> Result<Finding, OrganError> {
    let clause_id = module_clause_for(name, payload);
    let anchor = anchor_labor(basis, &clause_id)?;
    let evidence = module_evidence(name, payload);
    Ok(Finding::new(
        rule_by_module(name),
        PASS,
        module_message(name, payload),
        Some(anchor),
    )
    .evidence_entries(pairs_of(&evidence)))
}

fn validate_subject(subject: &JsonValue) -> Result<(CaseInput, Vec<String>, bool), String> {
    if subject.as_object().is_none() {
        return Err("输入必须是 JSON 对象".to_string());
    }
    let mut unknown: Vec<String> = subject
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !ALLOWED_KEYS.contains(&k.as_str()))
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        return Err(format!("输入含未知字段：{}", unknown.join(", ")));
    }
    if !subject
        .as_object()
        .unwrap()
        .iter()
        .any(|(k, _)| k == "employment")
    {
        return Err("输入缺少 employment 段".to_string());
    }
    let modules: Vec<String> = match subject.get("modules") {
        None | Some(JsonValue::Null) => MODULES.iter().map(|s| s.to_string()).collect(),
        Some(JsonValue::Array(items)) if !items.is_empty() => {
            let mods: Vec<String> = items.iter().map(py_str).collect();
            let mut unk: Vec<String> = {
                let mut v: Vec<String> = mods
                    .iter()
                    .filter(|m| !MODULES.contains(&m.as_str()))
                    .cloned()
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            // Python sorted(set(modules) - set(MODULES))
            let _ = &mut unk;
            if !unk.is_empty() {
                return Err(format!("未知计算模块：{}", unk.join(", ")));
            }
            mods
        }
        Some(_) => return Err("modules 必须是非空字符串数组".to_string()),
    };
    let preview = match subject.get("preview") {
        Some(v) => v.truthy(),
        None => false,
    };
    let case = CaseInput::from_dict(subject)?;
    Ok((case, modules, preview))
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据参数包核对日期 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    let (case, modules, preview) = validate_subject(subject).map_err(verr)?;
    let result = compute_full_calc(&case, &modules, preview).map_err(verr)?;
    let mut findings: Vec<Finding> = Vec::new();
    if result.preview {
        for name in &modules {
            let anchor = anchor_labor(basis, CLAUSE_GATE)?;
            let evidence = JsonValue::obj(vec![
                ("module", JsonValue::str(name.clone())),
                ("preview", JsonValue::Bool(true)),
                (
                    "ruleset_status",
                    JsonValue::str(result.ruleset_status.clone()),
                ),
                (
                    "coordinate",
                    JsonValue::Array(vec![
                        JsonValue::str(result.coordinate.0.clone()),
                        JsonValue::Int(result.coordinate.1),
                    ]),
                ),
            ]);
            findings.push(
                Finding::new(
                    rule_by_module(name),
                    NOT_APPLICABLE,
                    format!(
                        "预览模式：{} 未输出金额（参数条目 pending，门控未放行）",
                        module_label(name)
                    ),
                    Some(anchor),
                )
                .evidence_entries(pairs_of(&evidence)),
            );
        }
        return to_records(findings);
    }
    for name in &modules {
        match result.modules.get(name) {
            None => {
                let anchor = anchor_labor(basis, CLAUSE_MODULE)?;
                let evidence = JsonValue::obj(vec![
                    ("module", JsonValue::str(name.clone())),
                    ("skipped", JsonValue::Bool(true)),
                    (
                        "notices",
                        JsonValue::Array(
                            result
                                .notices
                                .iter()
                                .map(|s| JsonValue::str(s.clone()))
                                .collect(),
                        ),
                    ),
                ]);
                findings.push(
                    Finding::new(
                        rule_by_module(name),
                        NOT_APPLICABLE,
                        format!(
                            "{} 未计算：输入缺少该模块所需事实（不硬判）",
                            module_label(name)
                        ),
                        Some(anchor),
                    )
                    .evidence_entries(pairs_of(&evidence)),
                );
            }
            Some(payload) => {
                findings.push(module_finding(name, payload, basis)?);
            }
        }
    }
    to_records(findings)
}
