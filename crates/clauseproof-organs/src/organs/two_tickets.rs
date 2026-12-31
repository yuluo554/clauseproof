//! Organ `two-tickets` — 1:1 port of legacy `src/clauseproof/packs/two-tickets/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const VERSION: &str = "2026-10-02";
const CLAUSE_RULES: &str = "contract.rules";
const CLAUSE_GATE: &str = "contract.gate";
const CLAUSE_SUMMARY: &str = "contract.summary";
const CLAUSE_MANUAL: &str = "contract.manual";
const VERDICT_COMPLIANT: &str = "合规";
const VERDICT_VIOLATION: &str = "不合规";
const VERDICT_MANUAL: &str = "待人工确认";

const TICKET_TYPES: &[(&str, &str)] = &[
    ("operating", "变电站倒闸操作票"),
    ("line_operating", "电力线路倒闸操作票"),
    ("work_first", "变电站（发电厂）第一种工作票"),
    ("work_second", "变电站（发电厂）第二种工作票"),
    ("line_work_first", "电力线路第一种工作票"),
    ("line_work_second", "电力线路第二种工作票"),
    ("emergency_repair", "事故紧急抢修单"),
];
const FIELD_LABELS: &[(&str, &str)] = &[
    ("ticket_no", "编号"),
    ("work_unit", "工作单位"),
    ("work_head", "工作负责人"),
    ("crew", "工作班成员"),
    ("location", "工作地点及设备双重名称"),
    ("task", "工作任务"),
    ("plan_start", "计划开始工作时间"),
    ("plan_end", "计划结束工作时间"),
    ("permit_start", "许可开始工作时间"),
    ("permitor", "工作许可人"),
    ("issuer", "工作票签发人"),
    ("end_time", "工作终结时间"),
    ("start_time", "操作/抢修开始时间"),
    ("dispatcher", "发令人"),
    ("guardian", "监护人"),
    ("operator", "操作人"),
];
fn label(f: &str) -> &str {
    FIELD_LABELS
        .iter()
        .find(|(k, _)| *k == f)
        .map(|(_, v)| *v)
        .unwrap_or(f)
}
fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn opt(v: Option<&JsonValue>) -> JsonValue {
    v.cloned().unwrap_or(JsonValue::Null)
}
fn strs(v: Option<&JsonValue>) -> Vec<String> {
    v.and_then(|x| x.as_array())
        .map(|a| a.iter().map(s).collect())
        .unwrap_or_default()
}

struct Step {
    no: i64,
    action: String,
}
struct Measure {
    no: i64,
    text: String,
}
struct FieldVal {
    value: JsonValue,
}
struct TicketCard {
    ticket_type: String,
    fields: BTreeMap<String, FieldVal>,
    operation_sequence: Vec<Step>,
    safety_measures: Vec<Measure>,
}

fn library_rules() -> &'static Vec<JsonValue> {
    static RULES: OnceLock<Vec<JsonValue>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut out = Vec::new();
        for name in ["rules-content.json", "rules-form.json", "rules-time.json"] {
            let doc = data::json_static("two-tickets", name);
            if let Some(arr) = doc.get("rules").and_then(|v| v.as_array()) {
                out.extend(arr.iter().cloned());
            }
        }
        out
    })
}

fn build_card(raw: &JsonValue) -> Result<TicketCard, OrganError> {
    if raw.as_object().is_none() {
        return Err(OrganError::value_error("ticket 必须是对象"));
    }
    let mut unknown: Vec<&str> = Vec::new();
    for (k, _) in raw.as_object().unwrap() {
        if !matches!(
            k.as_str(),
            "ticket_type" | "fields" | "operation_sequence" | "safety_measures" | "note"
        ) {
            unknown.push(k.as_str());
        }
    }
    unknown.sort();
    if !unknown.is_empty() {
        return Err(OrganError::value_error(format!(
            "ticket 含未知字段：{}",
            unknown.join(", ")
        )));
    }
    let tt = get_s(raw, "ticket_type");
    if !TICKET_TYPES.iter().any(|(k, _)| *k == tt) {
        let mut avail: Vec<&str> = TICKET_TYPES.iter().map(|(k, _)| *k).collect();
        avail.sort();
        return Err(OrganError::value_error(format!(
            "未知票种：{}（可用：{}）",
            JsonValue::str(tt).py_repr(),
            avail.join(", ")
        )));
    }
    let fields_raw = raw
        .get("fields")
        .filter(|v| v.as_object().is_some())
        .ok_or_else(|| OrganError::value_error("ticket.fields 必须是对象"))?;
    let mut fields = BTreeMap::new();
    for (name, value) in fields_raw.as_object().unwrap() {
        if name.is_empty() {
            return Err(OrganError::value_error(
                "ticket.fields 的键必须是非空字符串",
            ));
        }
        let where_s = format!("fields.{}", name);
        let fv = if let Some(obj) = value.as_object() {
            let mut unk: Vec<&str> = Vec::new();
            for (k, _) in obj {
                if !matches!(k.as_str(), "value" | "confidence" | "evidence") {
                    unk.push(k.as_str());
                }
            }
            unk.sort();
            if !unk.is_empty() {
                return Err(OrganError::value_error(format!(
                    "{} 含未知字段：{}",
                    where_s,
                    unk.join(", ")
                )));
            }
            let val = obj
                .iter()
                .find(|(k, _)| k == "value")
                .map(|(_, v)| v)
                .ok_or_else(|| {
                    OrganError::value_error(format!("{} 是对象时必须含 value", where_s))
                })?;
            let conf = obj
                .iter()
                .find(|(k, _)| k == "confidence")
                .map(|(_, v)| v)
                .unwrap_or(&JsonValue::Float(1.0));
            if !matches!(
                conf,
                JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Float(_)
            ) {
                return Err(OrganError::value_error(format!(
                    "{}.confidence 必须是数值",
                    where_s
                )));
            }
            if let Some(ev) = obj
                .iter()
                .find(|(k, _)| k == "evidence")
                .map(|(_, v)| v)
                .filter(|v| !v.is_null())
            {
                if ev.as_object().is_none() {
                    return Err(OrganError::value_error(format!(
                        "{}.evidence 必须是对象 {{region, quote}}",
                        where_s
                    )));
                }
            }
            FieldVal { value: val.clone() }
        } else {
            FieldVal {
                value: value.clone(),
            }
        };
        fields.insert(name.clone(), fv);
    }
    let mut operation_sequence = Vec::new();
    if let Some(seq) = raw.get("operation_sequence") {
        if seq.is_null() {
        } else {
            let arr = seq
                .as_array()
                .ok_or_else(|| OrganError::value_error("ticket.operation_sequence 必须是数组"))?;
            for (i, item) in arr.iter().enumerate() {
                if let Some(action) = item.as_str() {
                    operation_sequence.push(Step {
                        no: (i + 1) as i64,
                        action: action.to_string(),
                    });
                    continue;
                }
                if item.as_object().is_none() {
                    return Err(OrganError::value_error(format!(
                        "operation_sequence[{}] 必须是对象或字符串",
                        i
                    )));
                }
                let action = item
                    .get("action")
                    .and_then(|v| v.as_str())
                    .filter(|a| !a.trim().is_empty())
                    .ok_or_else(|| {
                        OrganError::value_error(format!(
                            "operation_sequence[{}].action 必须是非空字符串",
                            i
                        ))
                    })?;
                let no = match item.get("no") {
                    None => (i + 1) as i64,
                    Some(JsonValue::Int(n)) => *n,
                    _ => {
                        return Err(OrganError::value_error(format!(
                            "operation_sequence[{}].no 必须是整数",
                            i
                        )))
                    }
                };
                if let Some(ev) = item.get("evidence").filter(|v| !v.is_null()) {
                    if ev.as_object().is_none() {
                        return Err(OrganError::value_error(format!(
                            "operation_sequence[{}].evidence 必须是对象 {{region, quote}}",
                            i
                        )));
                    }
                }
                operation_sequence.push(Step {
                    no,
                    action: action.to_string(),
                });
            }
        }
    }
    let mut safety_measures = Vec::new();
    if let Some(ms) = raw.get("safety_measures") {
        if ms.is_null() {
        } else {
            let arr = ms
                .as_array()
                .ok_or_else(|| OrganError::value_error("ticket.safety_measures 必须是数组"))?;
            for (i, item) in arr.iter().enumerate() {
                if let Some(text) = item.as_str() {
                    safety_measures.push(Measure {
                        no: (i + 1) as i64,
                        text: text.to_string(),
                    });
                    continue;
                }
                if item.as_object().is_none() {
                    return Err(OrganError::value_error(format!(
                        "safety_measures[{}] 必须是对象或字符串",
                        i
                    )));
                }
                let text = item
                    .get("text")
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.trim().is_empty())
                    .ok_or_else(|| {
                        OrganError::value_error(format!(
                            "safety_measures[{}].text 必须是非空字符串",
                            i
                        ))
                    })?;
                let no = match item.get("no") {
                    None => (i + 1) as i64,
                    Some(JsonValue::Int(n)) => *n,
                    _ => {
                        return Err(OrganError::value_error(format!(
                            "safety_measures[{}].no 必须是整数",
                            i
                        )))
                    }
                };
                safety_measures.push(Measure {
                    no,
                    text: text.to_string(),
                });
            }
        }
    }
    Ok(TicketCard {
        ticket_type: tt.to_string(),
        fields,
        operation_sequence,
        safety_measures,
    })
}

#[derive(Clone)]
struct Conclusion {
    rule_id: String,
    name: String,
    check_type: String,
    verdict: String,
    risk: JsonValue,
    basis: JsonValue,
    evidence: Vec<String>,
    suggestion: String,
    downgraded: bool,
}
impl Conclusion {
    fn as_dict(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("rule_id", JsonValue::str(self.rule_id.clone())),
            ("name", JsonValue::str(self.name.clone())),
            ("check_type", JsonValue::str(self.check_type.clone())),
            ("verdict", JsonValue::str(self.verdict.clone())),
            ("risk", self.risk.clone()),
            ("basis", self.basis.clone()),
            (
                "evidence",
                JsonValue::Array(
                    self.evidence
                        .iter()
                        .map(|e| JsonValue::str(e.clone()))
                        .collect(),
                ),
            ),
            ("suggestion", JsonValue::str(self.suggestion.clone())),
            ("downgraded", JsonValue::Bool(self.downgraded)),
        ])
    }
}

fn mk(rule: &JsonValue, verdict: &str, evidence: Vec<String>) -> Conclusion {
    let basis = rule
        .get("basis")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    Conclusion {
        rule_id: get_s(rule, "id").to_string(),
        name: get_s(rule, "name").to_string(),
        check_type: get_s(rule, "check_type").to_string(),
        verdict: verdict.to_string(),
        risk: if verdict == VERDICT_VIOLATION {
            opt(rule.get("risk"))
        } else {
            JsonValue::Null
        },
        basis: basis.clone(),
        evidence,
        suggestion: get_s(rule, "suggestion").to_string(),
        downgraded: false,
    }
}
fn compliant(rule: &JsonValue, evidence: Vec<String>) -> Conclusion {
    let ev = if evidence.is_empty() {
        let b = rule.get("basis").unwrap();
        vec![format!("{} {}", get_s(b, "standard"), get_s(b, "clause"))
            .trim()
            .to_string()]
    } else {
        evidence
    };
    mk(rule, VERDICT_COMPLIANT, ev)
}
fn violation(rule: &JsonValue, ev: Vec<String>) -> Conclusion {
    mk(rule, VERDICT_VIOLATION, ev)
}
fn manual(rule: &JsonValue, ev: Vec<String>) -> Conclusion {
    mk(rule, VERDICT_MANUAL, ev)
}

fn check(rule: &JsonValue, card: &TicketCard) -> Result<Vec<Conclusion>, OrganError> {
    let ct = get_s(rule, "check_type");
    let params = rule
        .get("params")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    match ct {
        "required_field" | "process_signature" => {
            let fields = strs(params.get("fields"));
            let missing: Vec<String> = fields
                .iter()
                .filter(|n| match card.fields.get(*n) {
                    None => true,
                    Some(fv) => match &fv.value {
                        JsonValue::Str(t) => t.trim().is_empty(),
                        JsonValue::Null => true,
                        other => s(other).trim().is_empty(),
                    },
                })
                .cloned()
                .collect();
            if !missing.is_empty() {
                let ev = if ct == "required_field" {
                    missing
                        .iter()
                        .map(|n| format!("缺失字段: {}（{}）", n, label(n)))
                        .collect()
                } else {
                    missing
                        .iter()
                        .map(|n| format!("签字环节缺失: {}（{}）", label(n), n))
                        .collect()
                };
                return Ok(vec![violation(rule, ev)]);
            }
            if ct == "process_signature" {
                let chain = fields
                    .iter()
                    .map(|n| label(n))
                    .collect::<Vec<_>>()
                    .join(" → ");
                return Ok(vec![compliant(
                    rule,
                    vec![format!("签字链完整: {}", chain)],
                )]);
            }
            Ok(vec![compliant(rule, vec![])])
        }
        "time_order" => {
            if get_s(&params, "mode") == "in_window" {
                let tf = get_s(&params, "target");
                let sf = get_s(&params, "start");
                let ef = get_s(&params, "end");
                let keys = [tf, sf, ef];
                let missing: Vec<&str> = keys
                    .iter()
                    .copied()
                    .filter(|k| !card.fields.contains_key(*k))
                    .collect();
                if !missing.is_empty() {
                    return Ok(vec![manual(
                        rule,
                        missing
                            .iter()
                            .map(|n| format!("字段缺失，无法校核: {}", n))
                            .collect(),
                    )]);
                }
                let (Some(t), Some(st), Some(en)) = (
                    parse_iso(&field_str(card, tf)),
                    parse_iso(&field_str(card, sf)),
                    parse_iso(&field_str(card, ef)),
                ) else {
                    return Ok(vec![manual(rule, vec!["时间值无法解析为合法时刻".into()])]);
                };
                if st <= t && t <= en {
                    return Ok(vec![compliant(rule, vec![])]);
                }
                let detail = format!(
                    "{} {} 落在 {} {} 至 {} {} 区间之外",
                    label(tf),
                    t.iso(),
                    label(sf),
                    st.iso(),
                    label(ef),
                    en.iso()
                );
                if get_s(&params, "on_violation") == "manual" {
                    return Ok(vec![manual(
                        rule,
                        vec![detail + "，超出计划工作时间应办理工作变更/延期手续"],
                    )]);
                }
                Ok(vec![violation(rule, vec![detail])])
            } else {
                let sf = if get_s(&params, "start").is_empty() {
                    "start_time"
                } else {
                    get_s(&params, "start")
                };
                let ef = if get_s(&params, "end").is_empty() {
                    "end_time"
                } else {
                    get_s(&params, "end")
                };
                let missing: Vec<&str> = [sf, ef]
                    .iter()
                    .copied()
                    .filter(|k| !card.fields.contains_key(*k))
                    .collect();
                if !missing.is_empty() {
                    return Ok(vec![manual(
                        rule,
                        missing
                            .iter()
                            .map(|n| format!("字段缺失，无法校核: {}", n))
                            .collect(),
                    )]);
                }
                let (Some(st), Some(en)) = (
                    parse_iso(&field_str(card, sf)),
                    parse_iso(&field_str(card, ef)),
                ) else {
                    return Ok(vec![manual(rule, vec!["时间值无法解析为合法时刻".into()])]);
                };
                if st >= en {
                    return Ok(vec![violation(
                        rule,
                        vec![format!(
                            "{} {} 晚于/等于 {} {}，时间先后逻辑不成立",
                            label(sf),
                            st.iso(),
                            label(ef),
                            en.iso()
                        )],
                    )]);
                }
                Ok(vec![compliant(rule, vec![])])
            }
        }
        "ticket_type_match" => {
            let field = if get_s(&params, "field").is_empty() {
                "task"
            } else {
                get_s(&params, "field")
            };
            let Some(fv) = card.fields.get(field) else {
                return Ok(vec![]);
            };
            let text = s(&fv.value);
            if text.trim().is_empty() {
                return Ok(vec![]);
            }
            let exempt = strs(params.get("exempt_terms"));
            if exempt.iter().any(|t| text.contains(t.as_str())) {
                return Ok(vec![compliant(
                    rule,
                    vec![format!("任务未见停电作业表述: {}", text)],
                )]);
            }
            let forbidden = strs(params.get("forbidden_terms"));
            if let Some(hit) = forbidden.iter().find(|t| text.contains(t.as_str())) {
                return Ok(vec![violation(
                    rule,
                    vec![format!(
                        "任务含『{}』表述，与本票种适用范围（不需停电）冲突: {}",
                        hit, text
                    )],
                )]);
            }
            Ok(vec![compliant(
                rule,
                vec!["任务未发现与本票种适用范围冲突的表述".into()],
            )])
        }
        "measure_coverage" => {
            if card.safety_measures.is_empty() {
                return Ok(vec![violation(
                    rule,
                    vec!["未解析到任何安全措施条目，保证安全的技术措施全部缺失".into()],
                )]);
            }
            let mut missing = Vec::new();
            let mut names = Vec::new();
            if let Some(obj) = params.get("elements").and_then(|v| v.as_object()) {
                for (name, kws) in obj {
                    names.push(name.clone());
                    let kws = strs(Some(kws));
                    if !card
                        .safety_measures
                        .iter()
                        .any(|m| kws.iter().any(|k| m.text.contains(k.as_str())))
                    {
                        missing.push(name.clone());
                    }
                }
            }
            if !missing.is_empty() {
                return Ok(vec![violation(
                    rule,
                    vec![format!(
                        "安全措施缺少技术措施要素: {}（共 {} 条措施）",
                        missing.join("、"),
                        card.safety_measures.len()
                    )],
                )]);
            }
            Ok(vec![compliant(
                rule,
                vec![format!(
                    "技术措施要素覆盖齐全: {}（共 {} 条措施）",
                    names.join("、"),
                    card.safety_measures.len()
                )],
            )])
        }
        "five_prevention" => {
            let variants = strs(params.get("variants"));
            if card.operation_sequence.is_empty() {
                return Ok(vec![manual(
                    rule,
                    vec!["操作序列为空，无法进行五防形式化检查".into()],
                )]);
            }
            let mut issues = Vec::new();
            for v in &variants {
                match v.as_str() {
                    "no_load_disconnector" => {
                        let mut opened = false;
                        for st in &card.operation_sequence {
                            if st.action.contains("断路器") && st.action.contains("断开") {
                                opened = true;
                            }
                            if st.action.starts_with("拉开")
                                && st.action.contains("隔离开关")
                                && !opened
                            {
                                issues.push(format!("第{}步『{}』：拉开隔离开关前未见断开断路器操作（防带负荷拉（合）隔离开关）", st.no, st.action));
                            }
                        }
                    }
                    "no_ground_close" => {
                        let mut ground_at: Option<i64> = None;
                        for st in &card.operation_sequence {
                            let t = &st.action;
                            if t.contains("接地") && (t.contains("拆除") || t.contains("拉开"))
                            {
                                ground_at = None;
                            } else if t.contains("接地")
                                && (t.contains("装设") || t.contains("挂") || t.contains("合上"))
                            {
                                ground_at = Some(st.no);
                            }
                            if let Some(g) = ground_at {
                                if t.contains("合上")
                                    && (t.contains("断路器") || t.contains("隔离开关"))
                                {
                                    issues.push(format!("第{}步『{}』：合闸送电前第{}步所设接地线未见拆除（防带接地线（开关）合闸送电）", st.no, t, g));
                                    ground_at = None;
                                }
                            }
                        }
                    }
                    "grounding_after_test" => {
                        let mut tested = false;
                        for st in &card.operation_sequence {
                            let t = &st.action;
                            if t.contains("验电") {
                                tested = true;
                            }
                            if (t.contains("装设接地")
                                || t.contains("挂接地线")
                                || t.contains("合上接地"))
                                && !tested
                            {
                                issues.push(format!("第{}步『{}』：装设接地线前未见验电操作（防带电挂（合）接地线（接地开关））", st.no, t));
                                tested = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !issues.is_empty() {
                return Ok(vec![violation(rule, issues)]);
            }
            Ok(vec![compliant(
                rule,
                vec![format!(
                    "五防形式化检查通过（共 {} 项操作，覆盖 {} 项防误口径）",
                    card.operation_sequence.len(),
                    variants.len()
                )],
            )])
        }
        "consistency" => {
            let sources = strs(params.get("sources"));
            let sources = if sources.is_empty() {
                vec!["task".into(), "steps".into()]
            } else {
                sources
            };
            let mut texts = Vec::new();
            if sources.iter().any(|x| x == "task") {
                if let Some(f) = card.fields.get("task") {
                    texts.push(s(&f.value));
                }
            }
            if sources.iter().any(|x| x == "steps") {
                for st in &card.operation_sequence {
                    texts.push(st.action.clone());
                }
            }
            let re = Regex::new(
                r"(\d+)kV([一-鿿]{2,8}?线)([0-9\-号杆分段]{1,12}?)(断路器|隔离开关|接地开关)",
            )
            .unwrap();
            let mut markings: BTreeMap<
                (String, String, String),
                std::collections::BTreeSet<String>,
            > = BTreeMap::new();
            for t in &texts {
                for cap in re.captures_iter(t) {
                    let key = (cap[2].to_string(), cap[3].to_string(), cap[4].to_string());
                    markings.entry(key).or_default().insert(cap[1].to_string());
                }
            }
            let mut conflicts: Vec<String> = Vec::new();
            for (identity, kvs) in &markings {
                if kvs.len() > 1 {
                    let mut kv = kvs.iter().cloned().collect::<Vec<_>>();
                    kv.sort();
                    conflicts.push(format!(
                        "设备{}{}{} 电压等级标注不一致: {} kV",
                        identity.0,
                        identity.1,
                        identity.2,
                        kv.join("/")
                    ));
                }
            }
            conflicts.sort();
            if !conflicts.is_empty() {
                return Ok(vec![violation(rule, conflicts)]);
            }
            if markings.is_empty() {
                return Ok(vec![compliant(
                    rule,
                    vec!["未发现可互证的设备电压等级标注，本项未发现冲突".into()],
                )]);
            }
            Ok(vec![compliant(
                rule,
                vec![format!(
                    "设备电压等级标注互证一致（{} 处设备标注）",
                    markings.len()
                )],
            )])
        }
        _ => Err(OrganError::value_error(format!(
            "未知 check_type：{}（规则 {}）",
            ct,
            get_s(rule, "id")
        ))),
    }
}

fn field_str(card: &TicketCard, key: &str) -> String {
    card.fields
        .get(key)
        .map(|f| s(&f.value))
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Iso {
    y: i32,
    m: u32,
    d: u32,
    hh: u32,
    mm: u32,
    ss: u32,
    prec: u8,
}
impl Iso {
    fn iso(&self) -> String {
        let _ = self.prec;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.y, self.m, self.d, self.hh, self.mm, self.ss
        )
    }
}
fn parse_iso(text: &str) -> Option<Iso> {
    let bytes: Vec<u8> = text.bytes().filter(|b| b.is_ascii_digit()).collect();
    if bytes.len() < 8 {
        return None;
    }
    let digit = |a: usize, b: usize| -> Option<u32> {
        std::str::from_utf8(&bytes[a..b]).ok()?.parse().ok()
    };
    let y = digit(0, 4)? as i32;
    let m = digit(4, 6)?;
    let d = digit(6, 8)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (hh, mm, ss, prec) = if bytes.len() >= 14 {
        (digit(8, 10)?, digit(10, 12)?, digit(12, 14)?, 2)
    } else if bytes.len() >= 12 {
        (digit(8, 10)?, digit(10, 12)?, 0, 1)
    } else {
        (0, 0, 0, 0)
    };
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    Some(Iso {
        y,
        m,
        d,
        hh,
        mm,
        ss,
        prec,
    })
}

fn anchor<'a>(basis: &'a Basis, cid: &str) -> Result<&'a clauseproof_core::Clause, OrganError> {
    if basis.clause(cid).is_none() {
        return Err(OrganError::contract_error(format!(
            "条文库缺少本器官的必要条款：{}",
            cid
        )));
    }
    basis.anchor(cid)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则库核对日期 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    if subject.as_object().is_none() {
        return Err(OrganError::value_error("输入必须是 JSON 对象"));
    }
    let mut unknown: Vec<&str> = Vec::new();
    for (k, _) in subject.as_object().unwrap() {
        if !matches!(k.as_str(), "case_id" | "ticket" | "note") {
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
    if subject.get("ticket").and_then(|v| v.as_object()).is_none() {
        return Err(OrganError::value_error(
            "输入缺少 ticket（已解析的票面参数卡对象）",
        ));
    }
    let card = build_card(subject.get("ticket").unwrap())
        .map_err(|e| OrganError::value_error(format!("票面参数卡不可用：{}", e.message)))?;
    let rules = library_rules();
    let mut conclusions: Vec<Conclusion> = Vec::new();
    for rule in rules {
        let applies = rule
            .get("applies_to")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().any(|x| s(x) == card.ticket_type))
            .unwrap_or(false);
        if !applies {
            continue;
        }
        let mut produced = check(rule, &card)?;
        let verified = rule
            .get("basis")
            .and_then(|b| b.get("status"))
            .and_then(|v| v.as_str())
            == Some("已核对");
        if !verified {
            for c in &mut produced {
                if c.verdict == VERDICT_VIOLATION {
                    c.verdict = VERDICT_MANUAL.into();
                    c.downgraded = true;
                }
            }
        }
        conclusions.extend(produced);
    }
    let mut n_compliant = 0;
    let mut n_violation = 0;
    let mut n_manual = 0;
    let mut n_downgraded = 0;
    let mut risks: BTreeMap<String, i64> = BTreeMap::new();
    for c in &conclusions {
        match c.verdict.as_str() {
            VERDICT_COMPLIANT => n_compliant += 1,
            VERDICT_VIOLATION => n_violation += 1,
            _ => n_manual += 1,
        }
        if c.verdict == VERDICT_VIOLATION {
            if let Some(r) = c.risk.as_str() {
                *risks.entry(r.to_string()).or_insert(0) += 1;
            }
        }
        if c.downgraded {
            n_downgraded += 1;
        }
    }
    let tally = JsonValue::obj(vec![
        ("total", JsonValue::Int(conclusions.len() as i64)),
        ("compliant", JsonValue::Int(n_compliant)),
        ("violation", JsonValue::Int(n_violation)),
        ("manual", JsonValue::Int(n_manual)),
        ("downgraded", JsonValue::Int(n_downgraded)),
        (
            "risk",
            JsonValue::obj_owned(
                risks
                    .iter()
                    .map(|(k, v)| (k.clone(), JsonValue::Int(*v)))
                    .collect(),
            ),
        ),
    ]);
    let mut verified = 0;
    let mut pending = 0;
    let mut check_types: BTreeMap<String, i64> = BTreeMap::new();
    let mut pending_rules: Vec<&JsonValue> = Vec::new();
    let mut by_standard: BTreeMap<String, i64> = BTreeMap::new();
    for r in rules {
        let st = get_s(r.get("basis").unwrap(), "status");
        if st == "已核对" {
            verified += 1;
        } else {
            pending += 1;
            pending_rules.push(r);
            *by_standard
                .entry(get_s(r.get("basis").unwrap(), "standard").to_string())
                .or_insert(0) += 1;
        }
        *check_types
            .entry(get_s(r, "check_type").to_string())
            .or_insert(0) += 1;
    }
    let mut findings = Vec::new();
    findings.push(Finding::new("ticket.rules", PASS,
        format!("规则库 {} 条（已核对 {} / 待核对 {}）；7 票种 × 7 类 check_type；无出处的规则不得落库", rules.len(), verified, pending),
        Some(anchor(basis, CLAUSE_RULES)?))
        .evidence_entries(vec![
            ("ruleset_label".into(), JsonValue::str("两票规则库（工作票/操作票 × 7 check_type）")),
            ("rules".into(), JsonValue::Int(rules.len() as i64)),
            ("verified".into(), JsonValue::Int(verified)),
            ("pending".into(), JsonValue::Int(pending)),
            ("check_types".into(), JsonValue::obj_owned(check_types.iter().map(|(k, v)| (k.clone(), JsonValue::Int(*v))).collect())),
            ("files".into(), JsonValue::Array(vec![
                JsonValue::str("rules-content.json"), JsonValue::str("rules-form.json"), JsonValue::str("rules-time.json")
            ])),
        ]));
    if !pending_rules.is_empty() {
        findings.push(Finding::new("ticket.pending", NOT_APPLICABLE,
            format!("依据待核对 {} 条（占 {}%）：其「不合规」结论一律降级为「待人工确认」；可确定性判定的仅 {} 条规则——条款 pending 如实登记，不把待核对写成已核对",
                pending, (100.0 * pending as f64 / rules.len() as f64).round() as i64, rules.len() - pending as usize),
            Some(anchor(basis, CLAUSE_GATE)?))
            .evidence("pending", JsonValue::Int(pending))
            .evidence("total", JsonValue::Int(rules.len() as i64))
            .evidence("by_standard", JsonValue::obj_owned(by_standard.iter().map(|(k, v)| (k.clone(), JsonValue::Int(*v))).collect()))
            .evidence("rule_ids", JsonValue::Array(pending_rules.iter().map(|r| JsonValue::str(get_s(r, "id"))).collect())));
    }
    let mut seen: BTreeMap<String, i64> = BTreeMap::new();
    for c in &conclusions {
        let n = seen.entry(c.rule_id.clone()).or_insert(0);
        *n += 1;
        let suffix = if *n == 1 {
            String::new()
        } else {
            format!("#{}", n)
        };
        let verdict = match c.verdict.as_str() {
            VERDICT_COMPLIANT => PASS,
            VERDICT_VIOLATION => FAIL,
            _ => NOT_APPLICABLE,
        };
        let mut ev = c
            .as_dict()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>();
        let b = c.basis.as_object().map(|p| p.to_vec()).unwrap_or_default();
        let status = b
            .iter()
            .find(|(k, _)| k == "status")
            .map(|(_, v)| s(v))
            .unwrap_or_default();
        let due = b
            .iter()
            .find(|(k, _)| k == "review_due")
            .map(|(_, v)| s(v))
            .unwrap_or_default();
        ev.push(("basis_status".into(), JsonValue::str(status)));
        ev.push(("review_due".into(), JsonValue::str(&due)));
        let detail = c
            .evidence
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("；");
        let cname = &c.name;
        let msg = if c.verdict == VERDICT_COMPLIANT {
            format!("{}：{}", cname, detail)
        } else if c.verdict == VERDICT_VIOLATION {
            let risk = c
                .risk
                .as_str()
                .map(|r| format!("风险 {}；", r))
                .unwrap_or_default();
            format!("{}：{}{}", cname, risk, detail)
        } else {
            let prefix = if c.downgraded {
                let due_txt = if due.is_empty() {
                    String::new()
                } else {
                    format!("，复核到期 {}", due)
                };
                format!(
                    "依据待核对（{} {}{}），「不合规」降级为待人工确认：",
                    get_s(&c.basis, "standard"),
                    get_s(&c.basis, "clause"),
                    due_txt
                )
            } else {
                String::new()
            };
            format!("{}{}：{}", prefix, cname, detail)
        };
        findings.push(
            Finding::new(
                format!("ticket.rule:{}{}", c.rule_id, suffix),
                verdict,
                format!("{} {} :: {}", c.rule_id, c.check_type, msg),
                Some(anchor(basis, &format!("ticket:rule:{}", c.rule_id))?),
            )
            .evidence_entries(ev),
        );
    }
    let mut msg = format!(
        "三级结论：合规 {} / 不合规 {} / 待人工确认 {}（共 {} 条；待核对降级 {} 条）",
        n_compliant,
        n_violation,
        n_manual,
        conclusions.len(),
        n_downgraded
    );
    let (verdict, cid, msg) = if n_violation > 0 {
        let risk_txt = risks
            .iter()
            .map(|(k, v)| format!("{}={}", k, v))
            .collect::<Vec<_>>()
            .join("、");
        msg.push_str(&format!(
            "；检出不合规，风险分布 {}",
            if risk_txt.is_empty() {
                "未分级".into()
            } else {
                risk_txt
            }
        ));
        (FAIL, CLAUSE_SUMMARY, msg)
    } else if n_compliant > 0 {
        msg.push_str("；无不合规结论");
        (PASS, CLAUSE_SUMMARY, msg)
    } else {
        msg.push_str("；全部为待人工确认，无确定性结论");
        (NOT_APPLICABLE, CLAUSE_MANUAL, msg)
    };
    findings.push(
        Finding::new("ticket.summary", verdict, msg, Some(anchor(basis, cid)?))
            .evidence(
                "total",
                tally.get("total").cloned().unwrap_or(JsonValue::Null),
            )
            .evidence(
                "compliant",
                tally.get("compliant").cloned().unwrap_or(JsonValue::Null),
            )
            .evidence(
                "violation",
                tally.get("violation").cloned().unwrap_or(JsonValue::Null),
            )
            .evidence(
                "manual",
                tally.get("manual").cloned().unwrap_or(JsonValue::Null),
            )
            .evidence(
                "downgraded",
                tally.get("downgraded").cloned().unwrap_or(JsonValue::Null),
            )
            .evidence(
                "risk",
                tally.get("risk").cloned().unwrap_or(JsonValue::Null),
            ),
    );
    to_records(findings)
}
