//! Organ `occupational-surveillance` — 1:1 port of `src/clauseproof/packs/occupational-surveillance/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::collections::{BTreeMap, BTreeSet};

const VERSION: &str = "2026-10-14";
const EXAM_TYPES: &[&str] = &["pre_placement", "periodic", "post_placement", "emergency"];
const CLAUSE_GATE: &str = "contract.gate";
const CLAUSE_COMPARE: &str = "contract.compare";
const CLAUSE_VERSION: &str = "contract.version";

fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn opt(v: Option<&JsonValue>) -> JsonValue {
    v.cloned().unwrap_or(JsonValue::Null)
}
fn truthy(v: Option<&JsonValue>) -> bool {
    v.map(|x| x.truthy()).unwrap_or(false)
}
fn obj(v: Option<&JsonValue>) -> &JsonValue {
    v.unwrap_or(&JsonValue::Null)
}
fn arr(v: Option<&JsonValue>) -> &[JsonValue] {
    v.and_then(|x| x.as_array()).unwrap_or(&[])
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    y: i32,
    m: u32,
    d: u32,
}
impl Date {
    fn parse(text: &str) -> Option<Date> {
        let b = text.as_bytes();
        if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let y: i32 = text.get(0..4)?.parse().ok()?;
        let m: u32 = text.get(5..7)?.parse().ok()?;
        let d: u32 = text.get(8..10)?.parse().ok()?;
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return None;
        }
        Some(Date { y, m, d })
    }
    fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
    fn days_from_civil(&self) -> i64 {
        let y = self.y as i64 - if self.m <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = self.m as i64 + if self.m > 2 { -3 } else { 9 };
        let doy = (153 * mp + 2) / 5 + self.d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }
    fn add_months(self, months: i32) -> Date {
        let total = self.m as i32 - 1 + months;
        let y = self.y + total.div_euclid(12);
        let m = (total.rem_euclid(12) + 1) as u32;
        Date {
            y,
            m,
            d: self.d.min(days_in_month(y, m)),
        }
    }
}
fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}
fn parse_date_field(v: &JsonValue, field: &str) -> Result<Date, OrganError> {
    match v.as_str() {
        Some(t) if !t.trim().is_empty() => Date::parse(t.trim()).ok_or_else(|| {
            OrganError::value_error(format!("字段 {} 不是合法 ISO-8601 日期 {}：time data '{}' does not match format '%Y-%m-%d'", field, py_repr_str(t.trim()), t.trim()))
        }),
        _ => Err(OrganError::value_error(format!("字段 {} 必须是 ISO-8601 日期字符串（如 2026-09-15）", field))),
    }
}
fn dec_cmp(a: f64, b: f64, op: &str) -> bool {
    match op {
        ">=" => a >= b,
        ">" => a > b,
        "<=" => a <= b,
        "<" => a < b,
        "==" => a == b,
        _ => false,
    }
}

fn manifest() -> &'static JsonValue {
    data::json_static("occupational-surveillance", "rules-manifest.json")
}
fn ruleset(rid: &str) -> Result<&'static JsonValue, OrganError> {
    for e in arr(manifest().get("rulesets")) {
        if get_s(e, "ruleset_id") == rid {
            let name = get_s(e, "file");
            return Ok(data::json_static("occupational-surveillance", name));
        }
    }
    Err(OrganError::value_error(format!(
        "manifest 未登记规则集 {}（已登记：{}）",
        py_repr_str(rid),
        arr(manifest().get("rulesets"))
            .iter()
            .map(|e| get_s(e, "ruleset_id"))
            .collect::<Vec<_>>()
            .join(", ")
    )))
}
fn factor<'a>(rs: &'a JsonValue, code: &str) -> Option<&'a JsonValue> {
    arr(rs.get("factors"))
        .iter()
        .find(|f| get_s(f, "factor_code") == code)
}
fn resolve_ruleset_id(exam_date: &JsonValue) -> Result<String, OrganError> {
    let cut = Date::parse(get_s(obj(manifest().get("cutover")), "date")).expect("cutover date");
    let cutover = obj(manifest().get("cutover"));
    let rid = match exam_date {
        JsonValue::Int(y) => {
            if *y == cut.y as i64 {
                return Err(OrganError::value_error(format!("年度 {} 内含标准切口日 {}，同一批档案分属两版规则，无法用年度锚定版本。请给出精确体检日期（exam_date）。", y, cut.iso())));
            }
            get_s(cutover, if *y > cut.y as i64 { "after" } else { "before" }).to_string()
        }
        JsonValue::Str(t) if t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()) => {
            let y: i64 = t.parse().unwrap();
            if y == cut.y as i64 {
                return Err(OrganError::value_error(format!("年度 {} 内含标准切口日 {}，同一批档案分属两版规则，无法用年度锚定版本。请给出精确体检日期（exam_date）。", y, cut.iso())));
            }
            get_s(cutover, if y > cut.y as i64 { "after" } else { "before" }).to_string()
        }
        JsonValue::Str(t) => {
            let d = Date::parse(t.trim()).ok_or_else(|| OrganError::value_error(format!("字段 exam_date 不是合法 ISO-8601 日期 {}：time data '{}' does not match format '%Y-%m-%d'", py_repr_str(t.trim()), t.trim())))?;
            get_s(cutover, if d >= cut { "after" } else { "before" }).to_string()
        }
        other => {
            return Err(OrganError::value_error(format!(
                "exam_date 必须是 ISO 日期字符串、date 或年份整数，实际 {}",
                other.py_repr()
            )))
        }
    };
    Ok(rid)
}

fn collect_full(factor: &JsonValue) -> (Vec<String>, Vec<JsonValue>) {
    let mut pending = Vec::new();
    let mut required = Vec::new();
    let code = get_s(factor, "factor_code");
    let label = format!("{}({})", get_s(factor, "factor_id"), code);
    for (name, block) in [
        ("", factor),
        ("eligibility", obj(factor.get("eligibility"))),
        ("period", obj(factor.get("period"))),
    ] {
        let status = get_s(block, "status");
        let where_s = if name.is_empty() {
            label.clone()
        } else {
            format!("{}.{}", label, name)
        };
        if status == "pending" {
            pending.push(where_s);
        } else if status == "input_required" {
            required.push(JsonValue::obj(vec![
                ("target", JsonValue::str(where_s)),
                ("basis", JsonValue::str(get_s(block, "basis"))),
                ("factor_code", JsonValue::str(code)),
                ("blocking", JsonValue::Bool(name != "period")),
            ]));
        }
    }
    for (i, d) in arr(factor.get("target_diseases")).iter().enumerate() {
        if get_s(d, "status") == "pending" {
            pending.push(format!("{}.target_diseases[{}]", label, i));
        }
    }
    for key in EXAM_TYPES {
        let block = obj(factor.get("examinations").and_then(|e| e.get(key)));
        if get_s(block, "status") == "pending" {
            pending.push(format!("{}.examinations.{}", label, key));
        }
        for group in ["required_items", "supplementary_items", "optional_items"] {
            for (i, item) in arr(block.get(group)).iter().enumerate() {
                let where_s = format!("{}.examinations.{}.{}[{}]", label, key, group, i);
                if get_s(item, "status") == "pending" {
                    pending.push(where_s);
                } else if get_s(item, "status") == "input_required" {
                    required.push(JsonValue::obj(vec![
                        ("target", JsonValue::str(where_s)),
                        ("basis", JsonValue::str(get_s(item, "basis"))),
                        ("factor_code", JsonValue::str(code)),
                        ("blocking", JsonValue::Bool(true)),
                    ]));
                }
            }
        }
    }
    (pending, required)
}

fn collect_minimal(factor: &JsonValue) -> (Vec<String>, Vec<JsonValue>) {
    let mut pending = Vec::new();
    let mut required = Vec::new();
    let code = get_s(factor, "factor_code");
    if get_s(factor, "status") == "pending" {
        pending.push(format!("{}({})", get_s(factor, "factor_id"), code));
    }
    if get_s(obj(factor.get("eligibility")), "status") == "input_required" {
        required.push(JsonValue::obj(vec![
            (
                "target",
                JsonValue::str(format!(
                    "{}({}).eligibility",
                    get_s(factor, "factor_id"),
                    code
                )),
            ),
            (
                "basis",
                JsonValue::str(get_s(obj(factor.get("eligibility")), "basis")),
            ),
            ("factor_code", JsonValue::str(code)),
            ("blocking", JsonValue::Bool(true)),
        ]));
    }
    (pending, required)
}

fn effective_ruleset<'a>(
    rs: &'a JsonValue,
    scope: &str,
    required_factor_ids: Option<&[String]>,
) -> Result<(&'a JsonValue, Vec<JsonValue>), OrganError> {
    let full = scope == "plan" || scope == "check";
    let mut codes: Vec<String> = match required_factor_ids {
        Some(ids) => {
            let sorted: BTreeSet<String> = ids.iter().cloned().collect();
            let unknown: Vec<String> = sorted
                .iter()
                .filter(|c| factor(rs, c).is_none())
                .cloned()
                .collect();
            if !unknown.is_empty() {
                return Err(OrganError::value_error(format!(
                    "规则集 {} 中不存在危害因素：{}",
                    get_s(rs, "ruleset_id"),
                    unknown.join(", ")
                )));
            }
            sorted.into_iter().collect()
        }
        None => arr(rs.get("factors"))
            .iter()
            .map(|f| get_s(f, "factor_code").to_string())
            .collect(),
    };
    codes.sort();
    codes.dedup();
    let mut pending: Vec<String> = Vec::new();
    let mut missing_inputs = Vec::new();
    for c in &codes {
        let f = factor(rs, c).unwrap();
        let (p, m) = if full {
            collect_full(f)
        } else {
            collect_minimal(f)
        };
        pending.extend(p);
        missing_inputs.extend(m);
    }
    if !pending.is_empty() {
        let coords = pending
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = if pending.len() <= 8 {
            String::new()
        } else {
            format!("（等 {} 项）", pending.len())
        };
        return Err(OrganError::value_error(format!("规则包门控拦截：scope={} 引用了 {} 个未核对条目：{}{}。未挂原文核对的条目不得进入核查路径。", scope, pending.len(), coords, more)));
    }
    Ok((rs, missing_inputs))
}

fn missing_input_error(items: &[JsonValue]) -> OrganError {
    let detail = items
        .iter()
        .take(8)
        .map(|it| format!("{}：{}", get_s(it, "target"), get_s(it, "basis")))
        .collect::<Vec<_>>()
        .join("; ");
    OrganError::value_error(format!(
        "缺少 {} 项规则包不承载的外部输入，无法完成判定（绝不静默取默认值）：{}",
        items.len(),
        detail
    ))
}

fn basis_text(factor: &JsonValue) -> String {
    let doc = obj(factor.get("basis"))
        .get("doc_code")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let clause = factor
        .get("factor_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !doc.is_empty() && !clause.is_empty() {
        format!("{} 第 {} 节", doc, clause)
    } else {
        if clause.is_empty() {
            doc.to_string()
        } else {
            clause.to_string()
        }
    }
}

struct FactorPlan {
    factor_code: String,
    factor_name: String,
    applicability_state: String,
    applicability_reason: String,
    applicability_basis: String,
    exams: BTreeMap<String, Vec<String>>,
    exam_bases: BTreeMap<(String, String), String>,
    period: JsonValue,
    basis: String,
}

fn plan_for_factor(f: &JsonValue, ref_f: &JsonValue) -> FactorPlan {
    let bt = basis_text(f);
    let elig = obj(f.get("eligibility"));
    let kind = get_s(elig, "kind");
    let (state, reason) = match kind {
        "pending" => ("input_required", "适用性条目尚未核对".to_string()),
        "input_required" => (
            "input_required",
            if get_s(elig, "basis").is_empty() {
                "适用性需按具体情况确定".to_string()
            } else {
                get_s(elig, "basis").to_string()
            },
        ),
        "always" => ("applicable", "该危害因素一律纳入监护".to_string()),
        "threshold" => {
            let op = get_s(elig, "comparator");
            let threshold = elig.get("threshold").filter(|t| !t.is_null());
            match threshold {
                None => ("input_required", "适用性阈值尚未核对".to_string()),
                Some(th) => match obj(ref_f.get("exposure"))
                    .get("value")
                    .filter(|v| !v.is_null())
                {
                    None => (
                        "input_required",
                        format!(
                            "需提供接触浓度/强度（{} {}）方可判定适用性",
                            op,
                            get_s(elig, "unit")
                        ),
                    ),
                    Some(ev) => {
                        let ok =
                            dec_cmp(ev.as_f64().unwrap_or(0.0), th.as_f64().unwrap_or(0.0), op);
                        (
                            if ok { "applicable" } else { "not_applicable" },
                            format!(
                                "接触水平 {} {} {} 阈值 {}",
                                s(ev),
                                get_s(elig, "unit"),
                                op,
                                s(th)
                            ),
                        )
                    }
                },
            }
        }
        _ => ("input_required", "适用性类型未登记".to_string()),
    };
    let mut exams = BTreeMap::new();
    let mut exam_bases = BTreeMap::new();
    if state == "applicable" {
        for key in EXAM_TYPES {
            let block = obj(f.get("examinations").and_then(|e| e.get(key)));
            let mut codes = Vec::new();
            for item in arr(block.get("required_items")) {
                let code = get_s(item, "item_code");
                if !code.is_empty() {
                    codes.push(code.to_string());
                    exam_bases.insert(
                        (key.to_string(), code.to_string()),
                        get_s(item, "basis").to_string(),
                    );
                }
            }
            exams.insert(key.to_string(), codes);
        }
    }
    FactorPlan {
        factor_code: get_s(f, "factor_code").to_string(),
        factor_name: get_s(f, "factor_name").to_string(),
        applicability_state: state.to_string(),
        applicability_reason: reason,
        applicability_basis: bt.clone(),
        exams,
        exam_bases,
        period: f
            .get("period")
            .cloned()
            .unwrap_or(JsonValue::Object(vec![])),
        basis: bt,
    }
}

fn judge_period(
    period: &JsonValue,
    last: Option<Date>,
    current: Option<Date>,
) -> (String, Option<String>, String) {
    let kind = get_s(period, "kind");
    match kind {
        "pending" => (
            "input_required".into(),
            None,
            "周期条目尚未核对，不参与判定".into(),
        ),
        "input_required" => (
            "input_required".into(),
            None,
            if get_s(period, "basis").is_empty() {
                "周期需按具体情况确定（规则包不承载）".into()
            } else {
                get_s(period, "basis").into()
            },
        ),
        "none" => (
            "not_applicable".into(),
            None,
            "该危害因素无检查周期要求".into(),
        ),
        "months" => {
            let months = period.get("value").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let Some(last) = last else {
                return (
                    "no_baseline".into(),
                    None,
                    "无上次检查记录（首次检查），不判超期".into(),
                );
            };
            let due = last.add_months(months);
            let cur = current.unwrap_or(last);
            if cur < due {
                ("compliant".into(), Some(due.iso()), String::new())
            } else if cur == due {
                ("due".into(), Some(due.iso()), String::new())
            } else {
                (
                    "overdue".into(),
                    Some(due.iso()),
                    format!(
                        "距上次检查 {} 天，超过规则包规定周期",
                        cur.days_from_civil() - due.days_from_civil()
                    ),
                )
            }
        }
        _ => ("input_required".into(), None, "周期类型未登记".into()),
    }
}

fn anchor_for<'a>(
    basis: &'a Basis,
    rs: &JsonValue,
    code: &str,
) -> Result<&'a clauseproof_core::Clause, OrganError> {
    if let Some(f) = factor(rs, code) {
        let cid = get_s(f, "factor_id");
        if basis.clause(cid).is_some() {
            return basis.anchor(cid);
        }
    }
    basis.anchor(CLAUSE_VERSION)
}

fn detail_pending(f: &JsonValue) -> bool {
    if get_s(f, "status") == "pending" {
        return true;
    }
    if get_s(obj(f.get("eligibility")), "status") == "pending" {
        return true;
    }
    if get_s(obj(f.get("period")), "status") == "pending" {
        return true;
    }
    if arr(f.get("target_diseases"))
        .iter()
        .any(|d| get_s(d, "status") == "pending")
    {
        return true;
    }
    for key in EXAM_TYPES {
        let block = obj(f.get("examinations").and_then(|e| e.get(key)));
        if get_s(block, "status") == "pending" {
            return true;
        }
        for group in ["required_items", "supplementary_items", "optional_items"] {
            if arr(block.get(group))
                .iter()
                .any(|it| get_s(it, "status") == "pending")
            {
                return true;
            }
        }
    }
    false
}

fn basis_of(rs: &JsonValue, code: &str) -> String {
    let Some(f) = factor(rs, code) else {
        return String::new();
    };
    let doc = obj(f.get("basis"))
        .get("doc_code")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let doc = if doc.is_empty() {
        obj(rs.get("basis"))
            .get("doc_code")
            .and_then(|v| v.as_str())
            .unwrap_or("")
    } else {
        doc
    };
    format!("{} 第 {} 节", doc, get_s(f, "factor_id"))
}

fn to_records_err(findings: Vec<Finding>) -> Result<Vec<Record>, OrganError> {
    to_records(findings)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据知识库核对日期 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    if subject.as_object().is_none() {
        return Err(OrganError::value_error("输入必须是 JSON 对象"));
    }
    let mut unknown: Vec<&str> = Vec::new();
    for (k, _) in subject.as_object().unwrap() {
        if !matches!(
            k.as_str(),
            "position" | "records" | "compare" | "case_id" | "note"
        ) {
            unknown.push(k.as_str());
        }
    }
    unknown.sort();
    if !unknown.is_empty() {
        return Err(OrganError::value_error(format!(
            "输入含未知字段：{}",
            unknown.join(", ")
        )));
    }
    if get_s(subject, "case_id").trim().is_empty() {
        return Err(OrganError::value_error(
            "输入缺少 case_id（一次判定运行的稳定标识）",
        ));
    }
    if !["position", "records", "compare"]
        .iter()
        .any(|k| subject.contains_key(k))
    {
        return Err(OrganError::value_error(
            "输入至少需要 position / records / compare 之一",
        ));
    }
    let mut findings: Vec<Finding> = Vec::new();

    // 1) position → plan
    if let Some(pos) = subject.get("position") {
        if pos.as_object().is_none() {
            return Err(OrganError::value_error("岗位画像必须是 JSON 对象"));
        }
        let pid = pos
            .get("position_id")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| OrganError::value_error("缺少必填字段 position_id"))?;
        let exam_date = parse_date_field(
            pos.get("exam_date").unwrap_or(&JsonValue::Null),
            "exam_date",
        )?;
        let raw_factors = pos
            .get("factors")
            .and_then(|v| v.as_array())
            .filter(|a| !a.is_empty())
            .ok_or_else(|| OrganError::value_error("岗位画像的 factors 不得为空"))?;
        let mut refs = Vec::new();
        for (i, rf) in raw_factors.iter().enumerate() {
            if rf.as_object().is_none() {
                return Err(OrganError::value_error(format!(
                    "factors[{}] 必须是对象",
                    i
                )));
            }
            let code = rf
                .get("factor_code")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| OrganError::value_error("缺少必填字段 factor_code"))?;
            let exp = obj(rf.get("exposure"));
            if !exp.is_null() && exp.as_object().is_none() {
                return Err(OrganError::value_error(format!(
                    "factors[{}].exposure 必须是对象",
                    i
                )));
            }
            let years = rf.get("years");
            if let Some(y) = years {
                if !y.is_null() && y.as_i64().is_none() {
                    return Err(OrganError::value_error(format!(
                        "factors[{}].years 必须是整数",
                        i
                    )));
                }
            }
            refs.push((code, exp.clone()));
        }
        let last = obj(pos.get("last_exam_dates"));
        if !last.is_null() && last.as_object().is_none() {
            return Err(OrganError::value_error("last_exam_dates 必须是对象"));
        }
        let mut last_dates: BTreeMap<String, Date> = BTreeMap::new();
        for (k, v) in last.as_object().map(|a| a.to_vec()).unwrap_or_default() {
            if !EXAM_TYPES.contains(&k.as_str()) {
                return Err(OrganError::value_error(format!(
                    "last_exam_dates 含未知检查时点 {}（合法值：{}）",
                    py_repr_str(&k),
                    EXAM_TYPES.join(", ")
                )));
            }
            let parsed = parse_date_field(&v, &format!("last_exam_dates.{}", k))?;
            last_dates.insert(k, parsed);
        }
        let rid = resolve_ruleset_id(&JsonValue::str(exam_date.iso()))?;
        let rs = ruleset(&rid)?;
        let ids: Vec<String> = refs.iter().map(|(c, _)| c.clone()).collect();
        let (_, eff_missing) = effective_ruleset(rs, "plan", Some(&ids))?;
        let blocking: Vec<JsonValue> = eff_missing
            .iter()
            .filter(|m| truthy(m.get("blocking")))
            .cloned()
            .collect();
        if !blocking.is_empty() {
            return Err(missing_input_error(&blocking));
        }
        let mut fplans = Vec::new();
        let mut plan_missing: Vec<JsonValue> = Vec::new();
        for (code, exp) in &refs {
            let f = factor(rs, code).ok_or_else(|| {
                OrganError::value_error(format!("规则集中不存在危害因素 {}", py_repr_str(code)))
            })?;
            let mut rf = JsonValue::Object(vec![]);
            rf.set("factor_code", JsonValue::str(code.clone()));
            rf.set("exposure", exp.clone());
            let fp = plan_for_factor(f, &rf);
            if fp.applicability_state == "input_required" {
                plan_missing.push(JsonValue::obj(vec![
                    (
                        "target",
                        JsonValue::str(format!("{}/{}/applicability", pid, code)),
                    ),
                    ("basis", JsonValue::str(fp.applicability_reason.clone())),
                    ("factor_code", JsonValue::str(code.clone())),
                    ("blocking", JsonValue::Bool(true)),
                ]));
            }
            let p = obj(f.get("period"));
            if get_s(p, "status") == "input_required" {
                plan_missing.push(JsonValue::obj(vec![
                    (
                        "target",
                        JsonValue::str(format!("{}/{}/period", code, "周期")),
                    ),
                    (
                        "basis",
                        JsonValue::str(if get_s(p, "basis").is_empty() {
                            get_s(p, "note")
                        } else {
                            get_s(p, "basis")
                        }),
                    ),
                    ("factor_code", JsonValue::str(code.clone())),
                    ("blocking", JsonValue::Bool(false)),
                ]));
            }
            fplans.push(fp);
        }
        let blocking2: Vec<JsonValue> = plan_missing
            .iter()
            .filter(|m| truthy(m.get("blocking")))
            .cloned()
            .collect();
        if !blocking2.is_empty() {
            return Err(missing_input_error(&blocking2));
        }
        let _ = last_dates;
        for fp in &fplans {
            let anchor = anchor_for(basis, rs, &fp.factor_code)?;
            let applicable = fp.applicability_state == "applicable";
            let mut req = Vec::new();
            for key in EXAM_TYPES {
                if let Some(items) = fp.exams.get(*key) {
                    req.push(JsonValue::Array(
                        items.iter().map(|x| JsonValue::str(x.clone())).collect(),
                    ));
                }
            }
            let exam_text = fp
                .exams
                .iter()
                .map(|(k, v)| format!("{} {} 项", k, v.len()))
                .collect::<Vec<_>>()
                .join(" / ");
            let msg = format!(
                "{}：{}；应检项 {}",
                fp.factor_name,
                fp.applicability_reason,
                if applicable {
                    exam_text
                } else {
                    "不产出（适用性未确认）".into()
                }
            );
            findings.push(
                Finding::new(
                    format!("occupational.plan:{}:{}", pid, fp.factor_code),
                    if applicable { PASS } else { NOT_APPLICABLE },
                    msg,
                    Some(anchor),
                )
                .evidence("ruleset_id", JsonValue::str(rid.clone()))
                .evidence("position_id", JsonValue::str(pid.clone()))
                .evidence("factor_code", JsonValue::str(fp.factor_code.clone()))
                .evidence("factor_name", JsonValue::str(fp.factor_name.clone()))
                .evidence(
                    "applicability",
                    JsonValue::str(fp.applicability_state.clone()),
                )
                .evidence(
                    "applicability_reason",
                    JsonValue::str(fp.applicability_reason.clone()),
                )
                .evidence("period", fp.period.clone())
                .evidence(
                    "required_items",
                    JsonValue::obj_owned(
                        fp.exams
                            .iter()
                            .map(|(k, v)| {
                                (
                                    k.clone(),
                                    JsonValue::Array(
                                        v.iter().map(|x| JsonValue::str(x.clone())).collect(),
                                    ),
                                )
                            })
                            .collect(),
                    ),
                ),
            );
            let _ = req;
        }
    }

    // 2) records → coverage
    if let Some(records) = subject.get("records") {
        let records = match records {
            JsonValue::Null => &[],
            JsonValue::Array(a) => a.as_slice(),
            _ => return Err(OrganError::value_error("records 必须是数组")),
        };
        for raw in records {
            let raw = if raw.as_object().is_some()
                && !raw.contains_key("record_id")
                && raw.get("record").and_then(|v| v.as_object()).is_some()
            {
                raw.get("record").unwrap()
            } else {
                raw
            };
            if raw.as_object().is_none() {
                return Err(OrganError::value_error("监护档案必须是 JSON 对象"));
            }
            let exam_type = get_s(raw, "exam_type").trim().to_string();
            if !EXAM_TYPES.contains(&exam_type.as_str()) {
                return Err(OrganError::value_error(format!(
                    "exam_type {} 不识别（合法值：{}）",
                    py_repr_str(&exam_type),
                    EXAM_TYPES.join(", ")
                )));
            }
            let rid_key = get_s(raw, "record_id").trim().to_string();
            if rid_key.is_empty() {
                return Err(OrganError::value_error("缺少必填字段 record_id"));
            }
            let eid = get_s(raw, "employee_id").trim().to_string();
            if eid.is_empty() {
                return Err(OrganError::value_error("缺少必填字段 employee_id"));
            }
            let fcode = get_s(raw, "factor_code").trim().to_string();
            if fcode.is_empty() {
                return Err(OrganError::value_error("缺少必填字段 factor_code"));
            }
            let exam_date = parse_date_field(
                raw.get("exam_date").unwrap_or(&JsonValue::Null),
                "exam_date",
            )?;
            let last_exam_date = match raw.get("last_exam_date") {
                None | Some(JsonValue::Null) => None,
                Some(v) => Some(parse_date_field(v, "last_exam_date")?),
            };
            let raw_items = raw
                .get("items")
                .and_then(|v| v.as_array())
                .ok_or_else(|| OrganError::value_error("缺少必填字段 items"))?;
            let mut items = Vec::new();
            for (i, it) in raw_items.iter().enumerate() {
                if let Some(st) = it.as_str() {
                    items.push(st.trim().to_string());
                } else if let Some(code) = it
                    .as_object()
                    .and_then(|o| o.iter().find(|(k, _)| k == "item_code").map(|(_, v)| v))
                    .and_then(|v| v.as_str())
                {
                    items.push(code.to_string());
                } else {
                    return Err(OrganError::value_error(format!(
                        "items[{}] 必须是项目代码字符串",
                        i
                    )));
                }
            }
            let rid = resolve_ruleset_id(&JsonValue::str(exam_date.iso()))?;
            let rs = ruleset(&rid)?;
            let (_, eff_missing) =
                effective_ruleset(rs, "check", Some(std::slice::from_ref(&fcode)))?;
            let blocking: Vec<JsonValue> = eff_missing
                .iter()
                .filter(|m| truthy(m.get("blocking")))
                .cloned()
                .collect();
            if !blocking.is_empty() {
                return Err(missing_input_error(&blocking));
            }
            let f = factor(rs, &fcode).ok_or_else(|| {
                OrganError::value_error(format!("规则集中不存在危害因素 {}", py_repr_str(&fcode)))
            })?;
            let mut rf = JsonValue::Object(vec![]);
            rf.set("factor_code", JsonValue::str(fcode.clone()));
            let fp = plan_for_factor(f, &rf);
            let mut plan_missing: Vec<JsonValue> = Vec::new();
            if fp.applicability_state == "input_required" {
                plan_missing.push(JsonValue::obj(vec![
                    (
                        "target",
                        JsonValue::str(format!("{}/{}/applicability", rid_key, fcode)),
                    ),
                    ("basis", JsonValue::str(fp.applicability_reason.clone())),
                    ("factor_code", JsonValue::str(fcode.clone())),
                    ("blocking", JsonValue::Bool(true)),
                ]));
            }
            let blocking2: Vec<JsonValue> = plan_missing
                .iter()
                .filter(|m| truthy(m.get("blocking")))
                .cloned()
                .collect();
            if !blocking2.is_empty() {
                return Err(missing_input_error(&blocking2));
            }
            let anchor = anchor_for(basis, rs, &fcode)?;
            let (verdict, period_verdict, missing_items, unmapped_items, findings_detail) =
                if fp.applicability_state == "not_applicable" {
                    (
                        "not_applicable",
                        "not_applicable".to_string(),
                        vec![],
                        vec![],
                        vec![JsonValue::obj(vec![
                            ("kind", JsonValue::str("not_applicable")),
                            ("message", JsonValue::str(fp.applicability_reason.clone())),
                            ("basis", JsonValue::str(fp.applicability_basis.clone())),
                        ])],
                    )
                } else {
                    let Some(expected) = fp.exams.get(&exam_type) else {
                        return Err(OrganError::value_error(format!(
                            "该因素的应检清单未包含时点 {}",
                            py_repr_str(&exam_type)
                        )));
                    };
                    let expected_set: BTreeSet<String> = expected.iter().cloned().collect();
                    let mut actual: BTreeSet<String> = BTreeSet::new();
                    let mut unmapped = Vec::new();
                    // alias map from ruleset
                    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
                    let am = obj(rs.get("alias_map"));
                    if get_s(am, "status") == "verified" {
                        for (k, v) in obj(am.get("map"))
                            .as_object()
                            .map(|a| a.to_vec())
                            .unwrap_or_default()
                        {
                            aliases.insert(k, s(&v));
                        }
                    }
                    for text in &items {
                        if expected_set.contains(text) {
                            actual.insert(text.clone());
                        } else if let Some(code) = aliases.get(text) {
                            actual.insert(code.clone());
                        } else {
                            unmapped.push(text.clone());
                        }
                    }
                    let missing: Vec<String> = expected_set.difference(&actual).cloned().collect();
                    let missing_set: BTreeSet<String> = missing.iter().cloned().collect();
                    let (pv, _due, pnote) = if exam_type == "periodic" {
                        judge_period(&fp.period, last_exam_date, Some(exam_date))
                    } else {
                        ("not_applicable".into(), None, String::new())
                    };
                    let period_bad = pv == "overdue";
                    let verdict = if expected_set.is_empty() || missing_set.is_empty() {
                        if period_bad {
                            "partial"
                        } else {
                            "compliant"
                        }
                    } else if expected_set.is_subset(&missing_set) {
                        "non_compliant"
                    } else {
                        "partial"
                    };
                    let mut det = Vec::new();
                    for code in &missing {
                        let ib = fp
                            .exam_bases
                            .get(&(exam_type.clone(), code.clone()))
                            .cloned()
                            .unwrap_or_default();
                        det.push(JsonValue::obj(vec![
                            ("kind", JsonValue::str("missing_item")),
                            ("message", JsonValue::str(format!("缺必检项目 {}", code))),
                            ("item_code", JsonValue::str(code.clone())),
                            ("basis", JsonValue::str(ib)),
                        ]));
                    }
                    for text in &unmapped {
                        det.push(JsonValue::obj(vec![
                            ("kind", JsonValue::str("warning")),
                            (
                                "message",
                                JsonValue::str(format!(
                                    "实检项目 {} 无法归一到规范项目代码（不判缺失，请人工确认）",
                                    py_repr_str(text)
                                )),
                            ),
                            ("basis", JsonValue::str(fp.basis.clone())),
                            ("item_code", JsonValue::str(text.clone())),
                        ]));
                    }
                    if period_bad {
                        det.push(JsonValue::obj(vec![
                            ("kind", JsonValue::str("period_overdue")),
                            (
                                "message",
                                JsonValue::str(if pnote.is_empty() {
                                    "检查周期超期".into()
                                } else {
                                    pnote
                                }),
                            ),
                            ("basis", JsonValue::str(fp.basis.clone())),
                        ]));
                    }
                    (verdict, pv, missing, unmapped, det)
                };
            let v = match verdict {
                "compliant" => PASS,
                "partial" | "non_compliant" => FAIL,
                _ => NOT_APPLICABLE,
            };
            let pv_txt = if period_verdict.is_empty() {
                String::new()
            } else {
                format!("；周期 {}", period_verdict)
            };
            findings.push(
                Finding::new(
                    format!("occupational.coverage:{}", rid_key),
                    v,
                    format!(
                        "覆盖度 {}（{}/{}）：缺项 {} 项{}",
                        verdict,
                        fcode,
                        exam_type,
                        missing_items.len(),
                        pv_txt
                    ),
                    Some(anchor),
                )
                .evidence("record_id", JsonValue::str(rid_key))
                .evidence("employee_id", JsonValue::str(eid))
                .evidence("factor_code", JsonValue::str(fcode))
                .evidence("exam_type", JsonValue::str(exam_type))
                .evidence("verdict", JsonValue::str(verdict))
                .evidence("period_verdict", JsonValue::str(period_verdict))
                .evidence(
                    "missing_items",
                    JsonValue::Array(
                        missing_items
                            .iter()
                            .map(|x| JsonValue::str(x.clone()))
                            .collect(),
                    ),
                )
                .evidence(
                    "unmapped_items",
                    JsonValue::Array(
                        unmapped_items
                            .iter()
                            .map(|x| JsonValue::str(x.clone()))
                            .collect(),
                    ),
                )
                .evidence("findings", JsonValue::Array(findings_detail))
                .evidence("failed_reason", JsonValue::str("")),
            );
        }
    }

    // 3) compare
    if let Some(spec) = subject.get("compare") {
        if spec.as_object().is_none() {
            return Err(OrganError::value_error(
                "compare 必须是对象 {ruleset_a, ruleset_b}",
            ));
        }
        let mut unknown: Vec<&str> = Vec::new();
        for (k, _) in spec.as_object().unwrap() {
            if !matches!(k.as_str(), "ruleset_a" | "ruleset_b") {
                unknown.push(k.as_str());
            }
        }
        unknown.sort();
        if !unknown.is_empty() {
            return Err(OrganError::value_error(format!(
                "compare 含未知字段：{}",
                unknown.join(", ")
            )));
        }
        let ra = get_s(spec, "ruleset_a").to_string();
        let rb = get_s(spec, "ruleset_b").to_string();
        if ra.is_empty() || rb.is_empty() {
            return Err(OrganError::value_error(
                "compare 需要 ruleset_a 与 ruleset_b",
            ));
        }
        let (rsa, _) = effective_ruleset(ruleset(&ra)?, "compare", None)?;
        let (rsb, _) = effective_ruleset(ruleset(&rb)?, "compare", None)?;
        let codes_a: BTreeSet<String> = arr(rsa.get("factors"))
            .iter()
            .map(|f| get_s(f, "factor_code").to_string())
            .collect();
        let codes_b: BTreeSet<String> = arr(rsb.get("factors"))
            .iter()
            .map(|f| get_s(f, "factor_code").to_string())
            .collect();
        let mut entries: Vec<(String, String, String, String, String, String)> = Vec::new();
        for code in codes_b.difference(&codes_a) {
            entries.push((
                "factor_added".into(),
                code.clone(),
                format!(
                    "新增危害因素：{}",
                    get_s(factor(rsb, code).unwrap(), "factor_name")
                ),
                String::new(),
                String::new(),
                basis_of(rsb, code),
            ));
        }
        for code in codes_a.difference(&codes_b) {
            entries.push((
                "factor_removed".into(),
                code.clone(),
                format!(
                    "删除危害因素：{}",
                    get_s(factor(rsa, code).unwrap(), "factor_name")
                ),
                String::new(),
                basis_of(rsa, code),
                String::new(),
            ));
        }
        let mut skipped: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for code in codes_a.intersection(&codes_b) {
            let fa = factor(rsa, code).unwrap();
            let fb = factor(rsb, code).unwrap();
            if detail_pending(fa) || detail_pending(fb) {
                let mut sides = Vec::new();
                if detail_pending(fa) {
                    sides.push(ra.clone());
                }
                if detail_pending(fb) {
                    sides.push(rb.clone());
                }
                skipped
                    .entry(sides.join(", "))
                    .or_default()
                    .push(code.clone());
                continue;
            }
            for key in EXAM_TYPES {
                let ba = obj(fa.get("examinations").and_then(|e| e.get(key)));
                let bb = obj(fb.get("examinations").and_then(|e| e.get(key)));
                let req_a: BTreeSet<String> = arr(ba.get("required_items"))
                    .iter()
                    .map(|i| get_s(i, "item_code").to_string())
                    .collect();
                let req_b: BTreeSet<String> = arr(bb.get("required_items"))
                    .iter()
                    .map(|i| get_s(i, "item_code").to_string())
                    .collect();
                if req_a != req_b {
                    let mut parts = Vec::new();
                    let added: Vec<String> = req_b.difference(&req_a).cloned().collect();
                    let removed: Vec<String> = req_a.difference(&req_b).cloned().collect();
                    if !added.is_empty() {
                        parts.push(format!("新增 {}", added.join(", ")));
                    }
                    if !removed.is_empty() {
                        parts.push(format!("删除 {}", removed.join(", ")));
                    }
                    entries.push((
                        "required_items_changed".into(),
                        format!("{}/{}", code, key),
                        format!("{} 的 {} 必检项目构成变化", get_s(fa, "factor_name"), key),
                        parts.join("；"),
                        basis_of(rsa, code),
                        basis_of(rsb, code),
                    ));
                }
                let oa = arr(ba.get("optional_items"));
                let ob = arr(bb.get("optional_items"));
                if oa.is_empty() != ob.is_empty() {
                    entries.push((
                        "optional_items_adjusted".into(),
                        format!("{}/{}", code, key),
                        format!("{} 的 {} 选检项目调整", get_s(fa, "factor_name"), key),
                        format!("由 {} 项变为 {} 项", oa.len(), ob.len()),
                        basis_of(rsa, code),
                        basis_of(rsb, code),
                    ));
                }
            }
            let pa = obj(fa.get("period"));
            let pb = obj(fb.get("period"));
            if pa.get("kind") != pb.get("kind") || pa.get("value") != pb.get("value") {
                entries.push((
                    "period_changed".into(),
                    code.clone(),
                    format!("{} 检查周期变化", get_s(fa, "factor_name")),
                    format!(
                        "{}/{} → {}/{}",
                        get_s(pa, "kind"),
                        s(pa.get("value").unwrap_or(&JsonValue::Null)),
                        get_s(pb, "kind"),
                        s(pb.get("value").unwrap_or(&JsonValue::Null))
                    ),
                    basis_of(rsa, code),
                    basis_of(rsb, code),
                ));
            }
        }
        let mut notes = Vec::new();
        for (sides, codes) in skipped {
            let shown = codes.iter().take(8).cloned().collect::<Vec<_>>().join("、");
            let more = if codes.len() <= 8 {
                String::new()
            } else {
                format!("（等 {} 个）", codes.len())
            };
            notes.push(format!("{} 个共同因素的明细在 {} 侧尚未核对 → 已跳过其条目级比较（避免把「未转写」误报成「标准差异」）：{}{}", codes.len(), sides, shown, more));
        }
        if entries.is_empty() {
            notes.push("两版结构对照无差异条目。".into());
        }
        for (kind, key, label, detail, ba, bb) in &entries {
            let code = key.split('/').next().unwrap_or(key);
            let side = if kind == "factor_added" { &rb } else { &ra };
            let anchor = anchor_for(basis, ruleset(side)?, code)
                .unwrap_or_else(|_| basis.anchor(CLAUSE_COMPARE).unwrap());
            findings.push(
                Finding::new(
                    format!("occupational.compare:{}:{}", kind, key),
                    PASS,
                    format!("{}（{}）{}", label, kind, detail),
                    Some(anchor),
                )
                .evidence("kind", JsonValue::str(kind.clone()))
                .evidence("key", JsonValue::str(key.clone()))
                .evidence("detail", JsonValue::str(detail.clone()))
                .evidence("basis_a", JsonValue::str(ba.clone()))
                .evidence("basis_b", JsonValue::str(bb.clone())),
            );
        }
        let by_kind_set: BTreeSet<&str> = entries.iter().map(|e| e.0.as_str()).collect();
        let by_kind: Vec<(String, JsonValue)> = by_kind_set
            .iter()
            .map(|k| {
                (
                    k.to_string(),
                    JsonValue::Int(entries.iter().filter(|e| e.0 == *k).count() as i64),
                )
            })
            .collect();
        findings.push(
            Finding::new(
                "occupational.compare:summary",
                PASS,
                format!("版本对照：{} → {}，差异 {} 条", ra, rb, entries.len()),
                Some(basis.anchor(CLAUSE_COMPARE)?),
            )
            .evidence("entries", JsonValue::Int(entries.len() as i64))
            .evidence(
                "notes",
                JsonValue::Array(notes.iter().map(|n| JsonValue::str(n.clone())).collect()),
            )
            .evidence("by_kind", JsonValue::obj_owned(by_kind)),
        );
    }
    let _ = (CLAUSE_GATE, to_records_err);
    to_records(findings)
}
