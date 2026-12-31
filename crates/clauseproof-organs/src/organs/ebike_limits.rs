//! Organ `ebike-limits` — 1:1 port of `src/clauseproof/packs/ebike-limits/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::dec::Dec;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::collections::BTreeMap;

const PARAMS_VERSION: &str = "2026-10-14";
const CLAUSE_STATUS_GATE: &str = "contract:status-gate";
const CLAUSE_FOUR_STATES: &str = "contract:four-states";
const CLAUSE_NOT_PROVIDED: &str = "contract:not-provided";
const RULESET_FILES: &[(&str, &str, &str)] = &[
    ("gb17761-2024.json", "vehicle", "GB17761-2024"),
    ("gb17761-2018.json", "vehicle", "GB17761-2018"),
    ("gb43854-2024.json", "battery", "GB43854-2024"),
    ("gb42296-2022.json", "charger", "GB42296-2022"),
];
const UNIT_ALIASES: &[(&str, &[&str])] = &[
    ("%", &["%", "％", "百分比"]),
    ("Ah", &["Ah", "ah", "安时"]),
    ("V", &["V", "v", "伏", "伏特", "volt"]),
    ("W", &["W", "w", "瓦", "瓦特", "watt"]),
    ("g", &["g", "G", "克", "gram"]),
    ("kg", &["kg", "KG", "千克", "公斤", "kilogram"]),
    ("km", &["km", "KM", "千米", "公里", "kilometer"]),
    ("km/h", &["km/h", "KM/H", "千米/小时", "公里/小时", "kph"]),
    ("m", &["m", "M", "米", "meter"]),
    ("m/s", &["m/s", "米/秒"]),
    ("‰", &["‰", "千分比", "per mille"]),
];
const UNIT_FACTORS: &[(&str, &[(&str, &str)])] = &[
    ("kg", &[("kg", "1"), ("g", "0.001"), ("t", "1000")]),
    ("g", &[("g", "1"), ("kg", "1000"), ("mg", "0.001")]),
    ("km/h", &[("km/h", "1"), ("m/s", "3.6"), ("km/s", "3600")]),
    (
        "m/s",
        &[("m/s", "1"), ("km/h", "0.2777777777777777777777777778")],
    ),
    ("km", &[("km", "1"), ("m", "0.001")]),
    ("m", &[("m", "1"), ("km", "1000"), ("mm", "0.001")]),
    ("%", &[("%", "1"), ("‰", "0.1")]),
    ("‰", &[("‰", "1"), ("%", "10")]),
    ("V", &[("V", "1"), ("mV", "0.001")]),
    ("W", &[("W", "1"), ("kW", "1000")]),
    ("Ah", &[("Ah", "1")]),
    ("", &[("", "1")]),
];
const DIMENSIONLESS: &[&str] = &["", "none", "text", "bool"];
const ALL_STATES: &[&str] = &[
    "compliant",
    "non_compliant",
    "not_applicable",
    "not_provided",
];
const OVERALL_PRECEDENCE: &[&str] = &["non_compliant", "not_provided", "not_assessed", "compliant"];

fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn opt(v: Option<&JsonValue>) -> JsonValue {
    v.cloned().unwrap_or(JsonValue::Null)
}

fn decode_dec(v: &JsonValue) -> Option<Dec> {
    match v {
        JsonValue::Null | JsonValue::Bool(_) => None,
        JsonValue::Int(i) => Dec::parse(&i.to_string()),
        JsonValue::BigInt(s) => Dec::parse(s),
        JsonValue::Float(f) => Dec::from_f64(*f),
        JsonValue::Str(t) => Dec::parse(t),
        _ => None,
    }
}
fn coerce(v: &JsonValue) -> String {
    match v {
        JsonValue::Bool(b) => {
            if *b {
                "true".into()
            } else {
                "false".into()
            }
        }
        JsonValue::Str(t) => t.clone(),
        other => decode_dec(other)
            .map(|d| d.fmt_py())
            .unwrap_or_else(|| s(other)),
    }
}
fn coerce_cmp(a: &JsonValue, b: &JsonValue) -> Ordering {
    match (decode_dec(a), decode_dec(b)) {
        (Some(x), Some(y)) => x.cmp_dec(&y),
        _ => coerce(a).cmp(&coerce(b)),
    }
}
fn compare(observed: &JsonValue, op: &str, limit: &JsonValue) -> bool {
    match op {
        "in" | "not_in" => {
            let pool: Vec<&JsonValue> = match limit {
                JsonValue::Array(a) => a.iter().collect(),
                other => vec![other],
            };
            let member = pool
                .iter()
                .any(|x| coerce_cmp(observed, x) == Ordering::Equal);
            if op == "in" {
                member
            } else {
                !member
            }
        }
        "range" => {
            let arr = limit.as_array().unwrap_or(&[]);
            if arr.len() < 2 {
                return false;
            }
            coerce_cmp(&arr[0], observed) != Ordering::Greater
                && coerce_cmp(observed, &arr[1]) != Ordering::Greater
        }
        _ => {
            let ord = coerce_cmp(observed, limit);
            match op {
                "<=" => ord != Ordering::Greater,
                ">=" => ord != Ordering::Less,
                "<" => ord == Ordering::Less,
                ">" => ord == Ordering::Greater,
                "==" => ord == Ordering::Equal,
                "!=" => ord != Ordering::Equal,
                _ => false,
            }
        }
    }
}
fn alias_index() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (canonical, aliases) in UNIT_ALIASES {
        for a in *aliases {
            m.entry((*a).to_string())
                .or_insert_with(|| canonical.to_string());
        }
    }
    m
}
fn resolve_unit(token: &str, aliases: &BTreeMap<String, String>) -> String {
    let t = token.trim();
    if DIMENSIONLESS.contains(&t) {
        return t.to_string();
    }
    if UNIT_FACTORS.iter().any(|(target, _)| *target == t) {
        return t.to_string();
    }
    aliases.get(t).cloned().unwrap_or_else(|| t.to_string())
}
fn normalize_unit(
    value: &JsonValue,
    source_unit: &str,
    target_unit: &str,
    aliases: &BTreeMap<String, String>,
) -> Result<(Dec, bool), (&'static str, String)> {
    let target = resolve_unit(target_unit, aliases);
    let source = resolve_unit(source_unit, aliases);
    if DIMENSIONLESS.contains(&target.as_str()) && DIMENSIONLESS.contains(&source.as_str()) {
        return Ok((Dec::zero(), false));
    }
    if source.is_empty() {
        return Err(("unit_unknown", "档案未提供单位，无法与限值比较".into()));
    }
    let number = decode_dec(value).ok_or(("unparsable", "值不可解析为数值".to_string()))?;
    if source == target {
        return Ok((number, false));
    }
    let Some((_, factors)) = UNIT_FACTORS.iter().find(|(t, _)| *t == target) else {
        return Err((
            "unit_incompatible",
            format!(
                "单位 {} 无法换算到 {}（未登记换算）",
                py_repr_str(&source),
                py_repr_str(&target)
            ),
        ));
    };
    let Some(factor) = factors.iter().find(|(u, _)| *u == source).map(|(_, f)| *f) else {
        return Err((
            "unit_incompatible",
            format!(
                "单位 {} 无法换算到 {}（未登记换算）",
                py_repr_str(&source),
                py_repr_str(&target)
            ),
        ));
    };
    let f = Dec::parse(factor).expect("factor");
    Ok((number.mul(&f), true))
}
fn observed_text(v: &JsonValue) -> Option<String> {
    match v {
        JsonValue::Null => None,
        JsonValue::Bool(b) => Some(if *b { "true".into() } else { "false".into() }),
        other => Some(s(other)),
    }
}
fn eval_applies_if(expr: Option<&JsonValue>, params: &JsonValue) -> Option<bool> {
    let Some(expr) = expr.filter(|v| !v.is_null()) else {
        return Some(true);
    };
    if let Some(p) = expr.get("param") {
        let provided = params.get(p.as_str().unwrap_or(""));
        let entry = provided.filter(|e| e.as_object().is_some())?;
        let number = decode_dec(entry.get("value").unwrap_or(&JsonValue::Null));
        let target = expr.get("value").unwrap_or(&JsonValue::Null);
        let op = get_s(expr, "op");
        match number {
            Some(n) => {
                if !matches!(
                    op,
                    "<=" | ">=" | "<" | ">" | "==" | "!=" | "in" | "not_in" | "range"
                ) {
                    return None;
                }
                Some(compare(&JsonValue::Str(n.fmt_py()), op, target))
            }
            None => {
                if let JsonValue::Str(raw) = entry.get("value").unwrap_or(&JsonValue::Null) {
                    if op == "==" || op == "!=" {
                        let hit = raw == target.as_str().unwrap_or("");
                        return Some(if op == "==" { hit } else { !hit });
                    }
                }
                None
            }
        }
    } else if let Some(all) = expr.get("all").and_then(|v| v.as_array()) {
        let results: Vec<Option<bool>> = all
            .iter()
            .map(|x| eval_applies_if(Some(x), params))
            .collect();
        if results.contains(&Some(false)) {
            Some(false)
        } else if results.iter().any(|x| x.is_none()) {
            None
        } else {
            Some(true)
        }
    } else if let Some(any) = expr.get("any").and_then(|v| v.as_array()) {
        let results: Vec<Option<bool>> = any
            .iter()
            .map(|x| eval_applies_if(Some(x), params))
            .collect();
        if results.contains(&Some(true)) {
            Some(true)
        } else if results.iter().any(|x| x.is_none()) {
            None
        } else {
            Some(false)
        }
    } else if let Some(not) = expr.get("not") {
        eval_applies_if(Some(not), params).map(|b| !b)
    } else {
        None
    }
}

fn check_param(
    rule: &JsonValue,
    params: &JsonValue,
    aliases: &BTreeMap<String, String>,
) -> JsonValue {
    let rid = get_s(rule, "id");
    let param = get_s(rule, "param");
    let standard = get_s(rule, "standard_code");
    let clause = get_s(rule, "clause");
    let clause_status = get_s(rule, "clause_status");
    let op = get_s(rule, "op");
    let limit = opt(rule.get("value"));
    let unit = get_s(rule, "unit");
    let base = |state: &str,
                observed: JsonValue,
                reason: Option<&str>,
                severity: &str,
                notes: &str|
     -> JsonValue {
        JsonValue::obj(vec![
            ("rule_id", JsonValue::str(rid)),
            ("param", JsonValue::str(param)),
            ("standard", JsonValue::str(standard)),
            ("clause", JsonValue::str(clause)),
            ("clause_status", JsonValue::str(clause_status)),
            ("op", JsonValue::str(op)),
            ("limit", limit.clone()),
            ("unit", JsonValue::str(unit)),
            ("observed", observed),
            ("state", JsonValue::str(state)),
            (
                "reason",
                reason.map(JsonValue::str).unwrap_or(JsonValue::Null),
            ),
            ("severity", JsonValue::str(severity)),
            ("notes", JsonValue::str(notes)),
        ])
    };
    match eval_applies_if(rule.get("applies_if"), params) {
        Some(false) => return base("not_applicable", JsonValue::Null, None, "normal", ""),
        None => {
            return base(
                "not_provided",
                JsonValue::Null,
                Some("condition_unknown"),
                "normal",
                "",
            )
        }
        _ => {}
    }
    let Some(provided) = params.get(param).filter(|p| p.as_object().is_some()) else {
        return base(
            "not_provided",
            JsonValue::Null,
            Some("missing"),
            "normal",
            "",
        );
    };
    if get_s(provided, "reason") == "mapping_uncertain" {
        return base(
            "not_provided",
            JsonValue::Null,
            Some("mapping_uncertain"),
            "normal",
            "",
        );
    }
    let raw_value = provided.get("value").unwrap_or(&JsonValue::Null);
    if raw_value.is_null() {
        return base(
            "not_provided",
            JsonValue::Null,
            Some("null_value"),
            "normal",
            "",
        );
    }
    let ut = unit.trim();
    if ut.is_empty() || ["none", "text", "bool"].contains(&ut.to_lowercase().as_str()) {
        let ok = compare(raw_value, op, &limit);
        return base(
            if ok { "compliant" } else { "non_compliant" },
            JsonValue::str(observed_text(raw_value).unwrap_or_default()),
            None,
            "normal",
            "",
        );
    }
    let source_unit = get_s(provided, "unit");
    match normalize_unit(raw_value, source_unit, unit, aliases) {
        Err((reason, msg)) => base(
            "not_provided",
            JsonValue::str(observed_text(raw_value).unwrap_or_default()),
            Some(reason),
            "normal",
            &msg,
        ),
        Ok((number, downgraded)) => {
            let ok = compare(&JsonValue::Str(number.fmt_py()), op, &limit);
            let sev = if downgraded { "warning" } else { "normal" };
            let notes = if downgraded {
                format!("单位已由 {} 换算为 {}", source_unit, unit)
            } else {
                String::new()
            };
            base(
                if ok { "compliant" } else { "non_compliant" },
                JsonValue::str(number.fmt_py()),
                None,
                sev,
                &notes,
            )
        }
    }
}

fn counts(findings: &[JsonValue]) -> JsonValue {
    let mut pairs = Vec::new();
    for state in ALL_STATES {
        pairs.push((
            state.to_string(),
            JsonValue::Int(
                findings
                    .iter()
                    .filter(|f| get_s(f, "state") == *state)
                    .count() as i64,
            ),
        ));
    }
    JsonValue::obj_owned(pairs)
}
fn dimension_overall(findings: &[JsonValue]) -> &'static str {
    let states: Vec<&str> = findings.iter().map(|f| get_s(f, "state")).collect();
    if states.contains(&"non_compliant") {
        return "non_compliant";
    }
    if states.contains(&"not_provided") {
        return "not_provided";
    }
    let relevant: Vec<&str> = states
        .into_iter()
        .filter(|s| *s != "not_applicable")
        .collect();
    if relevant.is_empty() {
        return "not_assessed";
    }
    if relevant.iter().all(|s| *s == "compliant") {
        return "compliant";
    }
    "not_assessed"
}
fn date_key(text: &str) -> Option<(i32, i32, i32)> {
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}
fn anchor_version(subject: &JsonValue) -> Result<String, OrganError> {
    let basis_value = subject
        .get("model_design_date")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            subject
                .get("market_date")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| {
            OrganError::value_error("档案未提供 model_design_date 或 market_date，无法锚定版本")
        })?;
    let point = date_key(basis_value).ok_or_else(|| {
        OrganError::value_error(format!(
            "日期格式应为 YYYY-MM-DD: {}",
            py_repr_str(basis_value)
        ))
    })?;
    let windows = [
        ("GB17761-2024", Some((2025, 9, 1)), None),
        ("GB17761-2018", None, Some((2025, 9, 1))),
    ];
    for (vk, from, until) in windows {
        if let Some(f) = from {
            if point < f {
                continue;
            }
        }
        if let Some(u) = until {
            if point >= u {
                continue;
            }
        }
        return Ok(vk.to_string());
    }
    Err(OrganError::value_error(format!(
        "日期 {} 未命中任何版本窗口",
        basis_value
    )))
}

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    if subject
        .get("profile_id")
        .and_then(|v| v.as_str())
        .map(|s| s.is_empty())
        .unwrap_or(true)
    {
        return Err(OrganError::value_error("档案缺少 profile_id（string）"));
    }
    let Some(params) = subject.get("params").filter(|v| v.as_object().is_some()) else {
        return Err(OrganError::value_error("档案缺少 params 对象"));
    };
    for (name, entry) in params.as_object().unwrap() {
        if entry.as_object().is_some() {
            if entry.get("value").is_none() && entry.get("reason").is_none() {
                return Err(OrganError::value_error(format!(
                    "params[{}] 缺少 value（或映射不确定标记）",
                    py_repr_str(name)
                )));
            }
            if let Some(u) = entry.get("unit") {
                if u.as_str().is_none() {
                    return Err(OrganError::value_error(format!(
                        "params[{}].unit 必须是字符串",
                        py_repr_str(name)
                    )));
                }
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
    let profile_id = get_s(subject, "profile_id").to_string();
    let version_key = subject
        .get("version_key")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| anchor_version(subject).unwrap_or_default());
    if subject.get("version_key").is_none() {
        anchor_version(subject)?;
    }
    let params = subject.get("params").unwrap();
    let aliases = alias_index();
    let mut dimensions: Vec<JsonValue> = Vec::new();
    let mut participating: Vec<&str> = Vec::new();
    for (file_name, scope, expected_key) in RULESET_FILES {
        if *scope == "vehicle" && version_key != *expected_key {
            continue;
        }
        let doc = data::json_static("ebike-limits", file_name);
        let effective: Vec<&JsonValue> = arr_rules(doc)
            .iter()
            .filter(|r| get_s(r, "status") == "verified")
            .collect();
        let excluded: Vec<JsonValue> = arr_rules(doc)
            .iter()
            .filter(|r| get_s(r, "status") != "verified")
            .map(|r| {
                JsonValue::obj(vec![
                    ("rule_id", opt(r.get("id"))),
                    ("param", opt(r.get("param"))),
                    ("status", opt(r.get("status"))),
                    ("reason", JsonValue::str("not_verified")),
                ])
            })
            .collect();
        let std_code = get_s(obj(doc.get("standard")), "code");
        let mut f = Vec::new();
        for rule in &effective {
            let mut r = (*rule).clone();
            r.set("standard_code", JsonValue::str(std_code));
            f.push(check_param(&r, params, &aliases));
        }
        let overall = dimension_overall(&f);
        let participates = *scope == "vehicle" || !effective.is_empty();
        dimensions.push(JsonValue::obj(vec![
            ("scope", JsonValue::str(*scope)),
            ("standard", JsonValue::str(std_code)),
            ("ruleset_file", JsonValue::str(*file_name)),
            ("version_key", JsonValue::str(std_code)),
            (
                "effective_rule_count",
                JsonValue::Int(effective.len() as i64),
            ),
            ("excluded_rules", JsonValue::Array(excluded)),
            ("findings", JsonValue::Array(f.clone())),
            ("counts", counts(&f)),
            ("overall", JsonValue::str(overall)),
            ("participates", JsonValue::Bool(participates)),
        ]));
        if participates {
            participating.push(overall);
        }
    }
    let mut overall = "not_assessed";
    for cand in OVERALL_PRECEDENCE {
        if participating.contains(cand) {
            overall = cand;
            break;
        }
    }
    let all_findings: Vec<JsonValue> = dimensions
        .iter()
        .flat_map(|d| {
            d.get("findings")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    let excluded_all: Vec<JsonValue> = dimensions
        .iter()
        .flat_map(|d| {
            d.get("excluded_rules")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    let mut findings: Vec<Finding> = Vec::new();
    for dim in &dimensions {
        for ex in dim
            .get("excluded_rules")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            findings.push(
                Finding::new(
                    format!("ebike.excluded:{}", get_s(ex, "rule_id")),
                    NOT_APPLICABLE,
                    format!(
                        "{}：条目 {} 状态 {}，零参与核查路径（不参与判定）",
                        get_s(dim, "standard"),
                        get_s(ex, "param"),
                        get_s(ex, "status")
                    ),
                    Some(basis.anchor(CLAUSE_STATUS_GATE)?),
                )
                .evidence("standard", JsonValue::str(get_s(dim, "standard")))
                .evidence("rule_id", opt(ex.get("rule_id")))
                .evidence("param", opt(ex.get("param")))
                .evidence("status", opt(ex.get("status"))),
            );
        }
        for f in dim
            .get("findings")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let st = get_s(f, "state");
            let verdict = match st {
                "compliant" => PASS,
                "non_compliant" => FAIL,
                _ => NOT_APPLICABLE,
            };
            let mut bits = vec![format!("{}（{}）", get_s(f, "param"), get_s(f, "standard"))];
            let clause = get_s(f, "clause");
            if !clause.is_empty() {
                bits.push(format!("条款 {}", clause));
            }
            let unit = get_s(f, "unit");
            let obs = s(f.get("observed").unwrap());
            let lim = s(f.get("limit").unwrap());
            let op = get_s(f, "op");
            match st {
                "non_compliant" => bits.push(format!(
                    "观测 {} {} {} 限值 {} {}",
                    obs, unit, op, lim, unit
                )),
                "not_provided" => bits.push(format!("未判定（{}）", s(f.get("reason").unwrap()))),
                "not_applicable" => bits.push("不适用".into()),
                _ => bits.push(format!("观测 {} {}（限值 {} {}）", obs, unit, lim, unit)),
            }
            if let Some(n) = f.get("notes").and_then(|v| v.as_str()) {
                if !n.is_empty() {
                    bits.push(n.to_string());
                }
            }
            findings.push(
                Finding::new(
                    format!("ebike.finding:{}", get_s(f, "rule_id")),
                    verdict,
                    format!("{} {}", st, bits.join("；")),
                    Some(basis.anchor(CLAUSE_FOUR_STATES)?),
                )
                .evidence("state", JsonValue::str(st))
                .evidence("param", opt(f.get("param")))
                .evidence("standard", opt(f.get("standard")))
                .evidence("clause", opt(f.get("clause")))
                .evidence("clause_status", opt(f.get("clause_status")))
                .evidence("op", opt(f.get("op")))
                .evidence("limit", opt(f.get("limit")))
                .evidence("unit", opt(f.get("unit")))
                .evidence("observed", opt(f.get("observed")))
                .evidence("reason", opt(f.get("reason")))
                .evidence("severity", opt(f.get("severity"))),
            );
        }
    }
    let counts = counts(&all_findings);
    let c = |k: &str| counts.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    let dims_summary: Vec<JsonValue> = dimensions
        .iter()
        .map(|d| {
            JsonValue::obj(vec![
                ("scope", opt(d.get("scope"))),
                ("standard", opt(d.get("standard"))),
                ("overall", opt(d.get("overall"))),
                ("effective_rule_count", opt(d.get("effective_rule_count"))),
            ])
        })
        .collect();
    findings.push(Finding::new("ebike.result", PASS,
        format!("三维核查完成：{}——不符合 {} / 未提供 {} / 不适用 {} / 符合 {}；门控排除 {} 条（pending 不参与判定）",
            overall, c("non_compliant"), c("not_provided"), c("not_applicable"), c("compliant"), excluded_all.len()),
        Some(basis.anchor(CLAUSE_NOT_PROVIDED)?))
        .evidence("profile_id", JsonValue::str(profile_id))
        .evidence("version_key", JsonValue::str(version_key))
        .evidence("overall", JsonValue::str(overall))
        .evidence("counts", counts)
        .evidence("excluded", JsonValue::Int(excluded_all.len() as i64))
        .evidence("dimensions", JsonValue::Array(dims_summary)));
    to_records(findings)
}
fn obj(v: Option<&JsonValue>) -> &JsonValue {
    v.unwrap_or(&JsonValue::Null)
}
fn arr_rules(v: &JsonValue) -> &[JsonValue] {
    v.get("rules").and_then(|x| x.as_array()).unwrap_or(&[])
}
