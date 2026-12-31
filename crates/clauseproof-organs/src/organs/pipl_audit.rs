//! Organ `pipl-audit` — 1:1 port of legacy `src/clauseproof/packs/pipl-audit/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::is_number;
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const VERSION: &str = "2026-10-13";
const DEFAULT_RULESET: &str = "pipl-audit-2025";
const CLAUSE_PACK: &str = "contract.pack";
const CLAUSE_THRESHOLD: &str = "contract.threshold";
const CLAUSE_SUMMARY: &str = "contract.summary";
const CLAUSE_NOT_ASSESSED: &str = "contract.not_assessed";
const FILES: &[&str] = &[
    "ruleset-pipl-audit-2025.json",
    "ruleset-pipl-audit-demo.json",
];

fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn opt(v: Option<&JsonValue>) -> JsonValue {
    v.cloned().unwrap_or(JsonValue::Null)
}

fn packs() -> &'static BTreeMap<String, &'static JsonValue> {
    static P: OnceLock<BTreeMap<String, &'static JsonValue>> = OnceLock::new();
    P.get_or_init(|| {
        let mut m = BTreeMap::new();
        for name in FILES {
            let doc = data::json_static("pipl-audit", name);
            m.insert(get_s(doc, "ruleset_id").to_string(), doc);
        }
        m
    })
}

fn clause_obj(v: Option<&JsonValue>) -> JsonValue {
    JsonValue::obj(vec![
        (
            "basis",
            JsonValue::str(get_s(v.unwrap_or(&JsonValue::Null), "basis")),
        ),
        (
            "article",
            JsonValue::str(get_s(v.unwrap_or(&JsonValue::Null), "article")),
        ),
        (
            "point",
            JsonValue::str(get_s(v.unwrap_or(&JsonValue::Null), "point")),
        ),
    ])
}

fn op_hit(op: &str, a: f64, b: f64) -> bool {
    match op {
        ">" => a > b,
        ">=" => a >= b,
        "<" => a < b,
        "<=" => a <= b,
        "==" => a == b,
        "!=" => a != b,
        _ => false,
    }
}
fn effect_rank(e: &str) -> usize {
    match e {
        "periodic_obligation" => 0,
        "standing_obligation" => 1,
        "conditional_institution" => 2,
        _ => 3,
    }
}
fn effect_label(e: &str) -> &'static str {
    match e {
        "periodic_obligation" => "无条件义务（周期性）",
        "standing_obligation" => "无条件义务（持续性）",
        "conditional_institution" => "条件触发（保护部门可以要求）",
        _ => "",
    }
}
fn outcome_label(o: &str) -> &'static str {
    match o {
        "hit" => "命中",
        "miss" => "未触发",
        "no_input" => "输入未提供参数，未判定",
        "type_mismatch" => "输入类型不可比，未判定",
        _ => "",
    }
}
fn state_label(st: &str) -> &'static str {
    match st {
        "compliant" => "符合",
        "partial" => "部分符合",
        "noncompliant" => "不符合",
        "not_applicable" => "不适用",
        "unknown" => "未观测（待人工确认）",
        _ => "",
    }
}
fn auto_note(st: &str) -> &'static str {
    match st {
        "compliant" => "自动核查通过",
        "partial" => "自动核查部分符合",
        "noncompliant" => "自动核查未通过",
        "not_applicable" => "自动核查判定为不适用",
        "unknown" => "自动核查未能判定",
        _ => "自动核查",
    }
}
fn is_empty_value(v: &JsonValue) -> bool {
    v.is_null()
        || matches!(v, JsonValue::Bool(false))
        || matches!(v, JsonValue::Str(s) if s.trim().is_empty())
}
fn match_rule(m: &JsonValue, value: &JsonValue) -> bool {
    if truthy(m.get("default")) {
        return true;
    }
    if let Some(empty) = m.get("empty") {
        if empty.truthy() != is_empty_value(value) {
            return false;
        }
    }
    if let Some(nonempty) = m.get("nonempty") {
        if nonempty.truthy() == is_empty_value(value) {
            return false;
        }
    }
    if let Some(eq) = m.get("equals") {
        if !json_eq(value, eq) {
            return false;
        }
    }
    if let Some(one_of) = m.get("one_of").and_then(|v| v.as_array()) {
        if !one_of.iter().any(|x| json_eq(value, x)) {
            return false;
        }
    }
    true
}
fn truthy(v: Option<&JsonValue>) -> bool {
    v.map(|x| x.truthy()).unwrap_or(false)
}
fn json_eq(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (JsonValue::Int(i), JsonValue::Float(f)) | (JsonValue::Float(f), JsonValue::Int(i)) => {
            (*i as f64) == *f
        }
        _ => a == b,
    }
}

fn gated_out(item: &JsonValue, card: &JsonValue) -> bool {
    let Some(gate) = item.get("only_if").and_then(|v| v.as_object()) else {
        return false;
    };
    if gate.is_empty() {
        return false;
    }
    for (k, allowed) in gate {
        let v = card.get(k).cloned().unwrap_or(JsonValue::Null);
        let ok = allowed
            .as_array()
            .map(|arr| arr.iter().any(|x| json_eq(&v, x)))
            .unwrap_or(false);
        if !ok {
            return true;
        }
    }
    false
}

fn map_auto(item: &JsonValue, value: &JsonValue) -> String {
    let rules = item
        .get("auto_mapping")
        .and_then(|v| {
            if let Some(arr) = v.as_array() {
                Some(arr)
            } else {
                v.get("rules").and_then(|r| r.as_array())
            }
        })
        .unwrap_or(&[]);
    for rule in rules {
        if match_rule(rule.get("match").unwrap_or(&JsonValue::Null), value) {
            let st = get_s(rule, "state");
            if matches!(
                st,
                "compliant" | "partial" | "noncompliant" | "not_applicable" | "unknown"
            ) {
                return st.to_string();
            }
        }
    }
    let present = matches!(value, JsonValue::Bool(true))
        || matches!(value, JsonValue::Str(t) if !t.trim().is_empty());
    if present {
        "compliant".into()
    } else {
        "noncompliant".into()
    }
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
            "case_id" | "ruleset" | "input_card" | "manual_results" | "audit_scope"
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
    let card = subject
        .get("input_card")
        .filter(|v| v.as_object().is_some())
        .ok_or_else(|| OrganError::value_error("输入缺少 input_card（已填好的审计参数卡对象）"))?;
    for key in ["manual_results", "audit_scope"] {
        if let Some(v) = subject.get(key) {
            if v.as_object().is_none() {
                return Err(OrganError::value_error(format!("{} 必须是对象", key)));
            }
        }
    }
    if let Some(r) = subject.get("ruleset") {
        if r.as_str().is_none() {
            return Err(OrganError::value_error("ruleset 必须是字符串（规则包 id）"));
        }
    }
    let rid = get_s(subject, "ruleset");
    let rid = if rid.is_empty() { DEFAULT_RULESET } else { rid };
    let all_packs = packs();
    let Some(pack) = all_packs.get(rid) else {
        let mut names: Vec<&str> = all_packs.keys().map(|s| s.as_str()).collect();
        names.sort();
        return Err(OrganError::value_error(format!(
            "未知规则包：{}（随包可选：{}）",
            rid,
            names.join(", ")
        )));
    };
    let synthetic = rid.contains("demo");
    let counts = [
        (
            "basis",
            pack.get("basis")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0),
        ),
        (
            "thresholds",
            pack.get("thresholds")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0),
        ),
        (
            "checklist",
            pack.get("checklist")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0),
        ),
    ];
    let coordinate = JsonValue::obj(vec![
        ("ruleset_id", JsonValue::str(rid)),
        ("ruleset_version", JsonValue::str(get_s(pack, "version"))),
        (
            "schema_version",
            JsonValue::str(get_s(pack, "schema_version")),
        ),
        ("generated_at", JsonValue::str(get_s(pack, "generated_at"))),
        ("synthetic", JsonValue::Bool(synthetic)),
    ]);
    let mut findings: Vec<Finding> = Vec::new();
    if synthetic {
        findings.push(Finding::new("audit.pack.synthetic", NOT_APPLICABLE,
            format!("当前使用合成示例规则包 {}：门槛值为合成示例值、非法规门槛，不得据以作出任何合规结论", rid), None,
        ).evidence("ruleset_id", JsonValue::str(rid)).evidence("synthetic", JsonValue::Bool(true)));
    }
    let synth_txt = if synthetic {
        "；合成示例包（门槛值为合成示例值，不得据以作出合规结论）"
    } else {
        ""
    };
    let mut pack_ev = coordinate
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<Vec<_>>();
    pack_ev.extend(
        counts
            .iter()
            .map(|(k, v)| (k.to_string(), JsonValue::Int(*v as i64))),
    );
    findings.push(Finding::new("audit.pack", PASS,
        format!("规则包 {} 版本 {}：依据 {} 份 / 门槛 {} 条 / 检查项 {} 条（全部 verified 且出处齐全）{}",
            rid, get_s(pack, "version"), counts[0].1, counts[1].1, counts[2].1, synth_txt),
        Some(anchor(basis, CLAUSE_PACK)?)).evidence_entries(pack_ev));

    let thresholds = pack
        .get("thresholds")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    let mut outcomes: Vec<JsonValue> = Vec::new();
    let mut matched: Vec<&JsonValue> = Vec::new();
    for th in thresholds {
        let tid = get_s(th, "id");
        let param = get_s(th, "param");
        let op = get_s(th, "op");
        let bound = th.get("value").cloned().unwrap_or(JsonValue::Null);
        let conclusion = get_s(th, "conclusion");
        let effect = get_s(th, "effect");
        let frequency = get_s(th, "frequency");
        let severity = th.get("severity").and_then(|v| v.as_i64()).unwrap_or(0);
        let entry = |outcome: &str, actual: JsonValue| -> JsonValue {
            JsonValue::obj(vec![
                ("threshold_id", JsonValue::str(tid)),
                ("param", JsonValue::str(param)),
                ("op", JsonValue::str(op)),
                ("value", bound.clone()),
                ("actual", actual),
                ("outcome", JsonValue::str(outcome)),
                ("conclusion", JsonValue::str(conclusion)),
                ("effect", JsonValue::str(effect)),
                ("frequency", JsonValue::str(frequency)),
                ("severity", JsonValue::Int(severity)),
                ("clause", clause_obj(th.get("clause"))),
            ])
        };
        let Some(actual) = card.get(param) else {
            outcomes.push(entry("no_input", JsonValue::Null));
            continue;
        };
        if !is_number(actual) {
            outcomes.push(entry("type_mismatch", actual.clone()));
            continue;
        }
        let hit = op_hit(
            op,
            actual.as_f64().unwrap_or(0.0),
            bound.as_f64().unwrap_or(0.0),
        );
        outcomes.push(entry(if hit { "hit" } else { "miss" }, actual.clone()));
        if hit {
            matched.push(th);
        }
    }
    matched.sort_by(|a, b| {
        let sa = a.get("severity").and_then(|v| v.as_i64()).unwrap_or(0);
        let sb = b.get("severity").and_then(|v| v.as_i64()).unwrap_or(0);
        (-sa, effect_rank(get_s(a, "effect"))).cmp(&(-sb, effect_rank(get_s(b, "effect"))))
    });
    let obligations: Vec<&JsonValue> = matched
        .iter()
        .copied()
        .filter(|t| get_s(t, "effect") != "conditional_institution")
        .collect();
    let conditional: Vec<&JsonValue> = matched
        .iter()
        .copied()
        .filter(|t| get_s(t, "effect") == "conditional_institution")
        .collect();
    let frequency = obligations
        .iter()
        .find_map(|t| {
            let f = get_s(t, "frequency");
            if f.is_empty() {
                None
            } else {
                Some(f)
            }
        })
        .unwrap_or("");
    let mut conclusions: Vec<String> = Vec::new();
    for th in &matched {
        let c = get_s(th, "conclusion").to_string();
        if !conclusions.contains(&c) {
            conclusions.push(c);
        }
    }
    let triggered = matched
        .iter()
        .any(|t| t.get("severity").and_then(|v| v.as_i64()).unwrap_or(0) > 0);
    let threshold_result = JsonValue::obj(vec![
        ("triggered", JsonValue::Bool(triggered)),
        (
            "conclusions",
            JsonValue::Array(
                conclusions
                    .iter()
                    .map(|c| JsonValue::str(c.clone()))
                    .collect(),
            ),
        ),
        ("frequency", JsonValue::str(frequency)),
        (
            "obligations",
            JsonValue::Array(
                obligations
                    .iter()
                    .map(|t| JsonValue::str(get_s(t, "conclusion")))
                    .collect(),
            ),
        ),
        (
            "conditional_triggers",
            JsonValue::Array(
                conditional
                    .iter()
                    .map(|t| JsonValue::str(get_s(t, "conclusion")))
                    .collect(),
            ),
        ),
        ("outcomes", JsonValue::Array(outcomes.clone())),
    ]);
    for out in &outcomes {
        let tid = get_s(out, "threshold_id");
        let eff = get_s(out, "effect");
        let el = effect_label(eff);
        let hit = get_s(out, "outcome") == "hit";
        let msg = if hit {
            let freq = get_s(out, "frequency");
            format!(
                "命中门槛 {}（{}）：{}{}",
                tid,
                el,
                get_s(out, "conclusion"),
                if freq.is_empty() {
                    String::new()
                } else {
                    format!("；频次：{}", freq)
                }
            )
        } else {
            format!(
                "{}（{}：{} {} {}）",
                outcome_label(get_s(out, "outcome")),
                tid,
                get_s(out, "param"),
                get_s(out, "op"),
                s(out.get("value").unwrap())
            )
        };
        let mut ev = out
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>();
        ev.push(("effect_label".into(), JsonValue::str(el)));
        ev.push((
            "condition".into(),
            JsonValue::str(format!(
                "{} {} {}",
                get_s(out, "param"),
                get_s(out, "op"),
                s(out.get("value").unwrap())
            )),
        ));
        findings.push(
            Finding::new(
                format!("audit.threshold:{}", tid),
                if hit { PASS } else { NOT_APPLICABLE },
                msg,
                Some(anchor(basis, &format!("pipl:th:{}", tid))?),
            )
            .evidence_entries(ev),
        );
    }
    let obligations_text = format!("{} 条", obligations.len());
    let frequency_text = if frequency.is_empty() {
        String::new()
    } else {
        format!("（频次：{}）", frequency)
    };
    let mut msg = format!(
        "门槛结论：{}；无条件义务 {}{}；条件触发 {} 条（分栏呈现，结论不混同）",
        if triggered { "触发" } else { "未触发" },
        obligations_text,
        frequency_text,
        conditional.len()
    );
    if !conclusions.is_empty() {
        msg.push_str(&format!("；结论码：{}", conclusions.join("、")));
    }
    findings.push(
        Finding::new(
            "audit.threshold.result",
            PASS,
            msg,
            Some(anchor(basis, CLAUSE_THRESHOLD)?),
        )
        .evidence_entries(
            threshold_result
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
    );

    let manual = subject
        .get("manual_results")
        .and_then(|v| v.as_object())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let checklist = pack
        .get("checklist")
        .and_then(|v| v.as_array())
        .unwrap_or(&[]);
    let known: std::collections::BTreeSet<String> = checklist
        .iter()
        .map(|i| get_s(i, "id").to_string())
        .collect();
    for (id, rec) in &manual {
        if !known.contains(id) {
            return Err(OrganError::value_error(format!(
                "输入不可用：manual_results 指向本规则包不存在的检查项：{}（规则包 {} 现有 {} 项）",
                id,
                rid,
                known.len()
            )));
        }
        if rec.as_object().is_none() {
            return Err(OrganError::value_error(format!(
                "输入不可用：manual_results[{}] 必须是对象 {{state, note}}",
                id
            )));
        }
    }
    let mut tally = vec![
        ("compliant", 0i64),
        ("partial", 0),
        ("noncompliant", 0),
        ("not_applicable", 0),
        ("unknown", 0),
        ("total", 0),
        ("applicable", 0),
        ("risk_high", 0),
        ("risk_medium", 0),
    ];
    let mut inc = |name: &str| {
        if let Some((_, v)) = tally.iter_mut().find(|(k, _)| *k == name) {
            *v += 1;
        }
    };
    for item in checklist {
        let iid = get_s(item, "id");
        let (state, note) = if gated_out(item, card) {
            (
                "not_applicable".to_string(),
                "门控不满足，不适用".to_string(),
            )
        } else if get_s(item, "method") == "auto" {
            let field = get_s(item, "auto_field");
            match card.get(field) {
                Some(val) => {
                    let st = map_auto(item, val);
                    (st.clone(), auto_note(&st).to_string())
                }
                None => (
                    "unknown".to_string(),
                    "自动核查字段缺失，未观测".to_string(),
                ),
            }
        } else {
            match manual.iter().find(|(k, _)| k == iid).map(|(_, v)| v) {
                None => ("unknown".to_string(), "未录入，待人工确认".to_string()),
                Some(rec) => {
                    let st = get_s(rec, "state");
                    let st = if matches!(
                        st,
                        "compliant" | "partial" | "noncompliant" | "not_applicable" | "unknown"
                    ) {
                        st
                    } else {
                        "unknown"
                    };
                    (st.to_string(), get_s(rec, "note").to_string())
                }
            }
        };
        let state = state.as_str();
        let risk = match state {
            "noncompliant" => Some("high"),
            "partial" => Some("medium"),
            _ => None,
        };
        inc(state);
        inc("total");
        if matches!(state, "compliant" | "partial" | "noncompliant") {
            inc("applicable");
        }
        if risk == Some("high") {
            inc("risk_high");
        }
        if risk == Some("medium") {
            inc("risk_medium");
        }
        let ev = JsonValue::obj(vec![
            ("item_id", JsonValue::str(iid)),
            ("category", JsonValue::str(get_s(item, "category"))),
            ("title", JsonValue::str(get_s(item, "title"))),
            ("method", JsonValue::str(get_s(item, "method"))),
            ("state", JsonValue::str(state)),
            ("note", JsonValue::str(&note)),
            ("risk", risk.map(JsonValue::str).unwrap_or(JsonValue::Null)),
            (
                "evidence_required",
                item.get("evidence_required")
                    .cloned()
                    .unwrap_or(JsonValue::Bool(true)),
            ),
            ("clause", clause_obj(item.get("clause"))),
        ]);
        let verdict = match state {
            "compliant" => PASS,
            "partial" | "noncompliant" => FAIL,
            _ => NOT_APPLICABLE,
        };
        let suffix = risk
            .map(|r| format!("；问题分级 {}", r))
            .unwrap_or_default();
        let ntext = if note.is_empty() {
            String::new()
        } else {
            format!("（{}）", note)
        };
        let msg = format!(
            "{}【{}】{}：{}{}{}",
            iid,
            get_s(item, "category"),
            get_s(item, "title"),
            state_label(state),
            ntext,
            suffix
        );
        findings.push(
            Finding::new(
                format!("audit.item:{}", iid),
                verdict,
                msg,
                Some(anchor(basis, &format!("pipl:chk:{}", iid))?),
            )
            .evidence_entries(
                ev.as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        );
    }
    let tally_map: BTreeMap<&str, i64> = tally.iter().map(|(k, v)| (*k, *v)).collect();
    let applicable = tally_map["applicable"];
    let summary = if applicable == 0 {
        "not_assessed"
    } else if tally_map["noncompliant"] > 0 {
        "noncompliant"
    } else if tally_map["partial"] > 0 {
        "partial"
    } else {
        "compliant"
    };
    let (cid, message) = if summary == "not_assessed" {
        (CLAUSE_NOT_ASSESSED, format!("未评估：无任何适用项被评（适用项 {} / 检查项 {}；不适用 {}、未观测 {}）——未评估不得冒充合规",
            applicable, tally_map["total"], tally_map["not_applicable"], tally_map["unknown"]))
    } else {
        let label = match summary {
            "compliant" => "符合",
            "partial" => "部分符合",
            "noncompliant" => "不符合",
            _ => summary,
        };
        (
            CLAUSE_SUMMARY,
            format!(
                "汇总 {}：适用项 {}（符合 {} / 部分符合 {} / 不符合 {}）；不适用 {}、未观测 {}",
                label,
                applicable,
                tally_map["compliant"],
                tally_map["partial"],
                tally_map["noncompliant"],
                tally_map["not_applicable"],
                tally_map["unknown"]
            ),
        )
    };
    let verdict = if summary == "compliant" { PASS } else { FAIL };
    let mut ev: Vec<(String, JsonValue)> = tally
        .iter()
        .map(|(k, v)| (k.to_string(), JsonValue::Int(*v)))
        .collect();
    ev.push(("summary".into(), JsonValue::str(summary)));
    ev.push((
        "risk".into(),
        JsonValue::obj(vec![
            ("high", JsonValue::Int(tally_map["risk_high"])),
            ("medium", JsonValue::Int(tally_map["risk_medium"])),
        ]),
    ));
    findings.push(
        Finding::new("audit.summary", verdict, message, Some(anchor(basis, cid)?))
            .evidence_entries(ev),
    );
    to_records(findings)
}
