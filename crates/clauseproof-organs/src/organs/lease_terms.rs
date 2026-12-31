//! Organ `lease-terms` — 1:1 port of legacy `src/clauseproof/packs/lease-terms/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use std::collections::BTreeMap;

const CLAUSES_VERSION: &str = "cn-2021.01+bj-2024.10+sh-2023.02";
const CITIES: &[&str] = &["全国", "北京", "上海"];
const PARTIES: &[&str] = &["enterprise", "individual", "unknown"];
const LEASE_KINDS: &[&str] = &["ordinary", "affordable"];
const REFERENCE_REASON: &str = "该条为监管裁量/提示性条款，不构成相对人的无条件义务，仅作提示";

type ElemSpec = (
    &'static str,
    &'static [(&'static str, &'static [&'static str])],
);
const ELEMENTS: &[ElemSpec] = &[
    (
        "CN-ELEMENT-COMPLETENESS",
        &[
            (
                "租赁物的名称",
                &["房屋", "住房", "坐落", "位于", "地址", "房产"],
            ),
            ("数量", &["面积", "套", "间", "室", "平方米"]),
            ("用途", &["用途", "居住", "使用"]),
            ("租赁期限", &["租赁期限", "租期", "期限"]),
            ("租金及其支付期限和方式", &["租金", "支付", "付款"]),
            ("租赁物维修", &["维修", "修缮", "维护"]),
        ],
    ),
    (
        "CN-WRITTEN-FORM-6M",
        &[
            (
                "书面签署主体（出租人、承租人）",
                &["出租人", "甲方", "出租方"],
            ),
            ("书面约定的租赁期限", &["租赁期限", "租期", "期限"]),
        ],
    ),
    (
        "BJ-CONTRACT-ELEMENT-DEPOSIT",
        &[
            ("押金数额", &["押金", "保证金"]),
            ("支付期限和方式", &["支付", "付款", "交付方式"]),
        ],
    ),
    (
        "BJ-ESCROW-DEPOSIT-TERMS",
        &[
            ("押金支付时间与金额", &["押金", "保证金"]),
            ("押金退还时间与方式", &["退还", "返还", "退回"]),
        ],
    ),
];

fn get_s<'a>(v: &'a JsonValue, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn s(v: &JsonValue) -> String {
    py_str(v)
}
fn has(v: Option<&JsonValue>) -> bool {
    v.map(|x| x.truthy()).unwrap_or(false)
}
fn opt_j(v: Option<&JsonValue>) -> JsonValue {
    v.cloned().unwrap_or(JsonValue::Null)
}

fn rulesets() -> &'static JsonValue {
    data::json_static("lease-terms", "rulesets.json")
}

fn rules_for_city(city: &str) -> Vec<JsonValue> {
    let mut out = Vec::new();
    let rs = rulesets()
        .get("rulesets")
        .and_then(|v| v.get(city))
        .expect("city ruleset");
    let source_map: BTreeMap<String, String> = rs
        .get("sources")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|x| {
                    (
                        get_s(x, "source_id").to_string(),
                        get_s(x, "title").to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let prefix_of = |src: &str| -> &'static str {
        match src {
            "SRC-CN-CIVIL-CODE" => "civil-code",
            "SRC-BJ-HOUSING-RENTAL" => "bj-rental",
            "SRC-BJ-DEPOSIT-ESCROW" => "bj-escrow",
            "SRC-SH-HOUSING-RENTAL" => "sh-rental",
            _ => "",
        }
    };
    let mut total_counts: BTreeMap<String, usize> = BTreeMap::new();
    for city in CITIES {
        let rs = rulesets()
            .get("rulesets")
            .and_then(|v| v.get(city))
            .unwrap();
        for r in rs
            .get("rules")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let base = format!(
                "{}:{}",
                prefix_of(get_s(r, "source_id")),
                get_s(r, "clause")
            );
            *total_counts.entry(base).or_insert(0) += 1;
        }
    }
    let mut base_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut collect = |rs: &JsonValue| {
        for r in rs
            .get("rules")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let mut r = r.clone();
            let src = get_s(&r, "source_id").to_string();
            let base = format!("{}:{}", prefix_of(&src), get_s(&r, "clause"));
            let n = base_counts.entry(base.clone()).or_insert(0);
            *n += 1;
            let cid = if *total_counts.get(&base).unwrap_or(&0) > 1 {
                format!("{}#{}", base, n)
            } else {
                base
            };
            r.set("clause_id", JsonValue::str(cid));
            r.set(
                "source_title",
                source_map
                    .get(&src)
                    .map(|t| JsonValue::str(t.clone()))
                    .unwrap_or(JsonValue::Null),
            );
            let els = ELEMENTS
                .iter()
                .find(|(rid, _)| *rid == get_s(&r, "rule_id"))
                .map(|(_, e)| {
                    JsonValue::Array(
                        e.iter()
                            .map(|(name, aliases)| {
                                JsonValue::Array(vec![
                                    JsonValue::str(*name),
                                    JsonValue::Array(
                                        aliases.iter().map(|a| JsonValue::str(*a)).collect(),
                                    ),
                                ])
                            })
                            .collect(),
                    )
                });
            if let Some(e) = els {
                r.set("elements", e);
            }
            out.push(r);
        }
    };
    collect(rs);
    if city != "全国" {
        let seen: std::collections::BTreeSet<String> = out
            .iter()
            .map(|r| get_s(r, "rule_id").to_string())
            .collect();
        let cn = rulesets()
            .get("rulesets")
            .and_then(|v| v.get("全国"))
            .expect("cn ruleset");
        for r in cn
            .get("rules")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            if !seen.contains(get_s(r, "rule_id")) {
                let mut r = r.clone();
                let base = format!("civil-code:{}", get_s(&r, "clause"));
                let n = base_counts.entry(base.clone()).or_insert(0);
                *n += 1;
                let cid = if *n > 1 {
                    format!("{}#{}", base, n)
                } else {
                    base
                };
                r.set("clause_id", JsonValue::str(cid));
                r.set("source_title", JsonValue::str("《中华人民共和国民法典》"));
                let els = ELEMENTS
                    .iter()
                    .find(|(rid, _)| *rid == get_s(&r, "rule_id"))
                    .map(|(_, e)| {
                        JsonValue::Array(
                            e.iter()
                                .map(|(name, aliases)| {
                                    JsonValue::Array(vec![
                                        JsonValue::str(*name),
                                        JsonValue::Array(
                                            aliases.iter().map(|a| JsonValue::str(*a)).collect(),
                                        ),
                                    ])
                                })
                                .collect(),
                        )
                    });
                if let Some(e) = els {
                    r.set("elements", e);
                }
                out.push(r);
            }
        }
    }
    out
}

fn validate_card(card: &JsonValue) -> Result<(), OrganError> {
    if card.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "卡片必须是 JSON 对象，得到 {}",
            card.type_name()
        )));
    }
    let city = get_s(card, "city");
    if !CITIES.contains(&city) {
        return Err(OrganError::value_error(format!(
            "未登记的城市: {}（可选：{}）",
            JsonValue::str(city).py_repr(),
            CITIES.join("、")
        )));
    }
    let party = get_s(card, "party");
    if !party.is_empty() && !PARTIES.contains(&party) {
        return Err(OrganError::value_error(format!(
            "未知合同主体: {}（可选：{}）",
            JsonValue::str(party).py_repr(),
            PARTIES.join("、")
        )));
    }
    let lk = get_s(card, "lease_kind");
    if !lk.is_empty() && !LEASE_KINDS.contains(&lk) {
        return Err(OrganError::value_error(format!(
            "未知租赁类型: {}（可选：{}）",
            JsonValue::str(lk).py_repr(),
            LEASE_KINDS.join("、")
        )));
    }
    if let Some(f) = card.get("fields") {
        if f.as_object().is_none() {
            return Err(OrganError::value_error(
                "fields 必须是对象（要素名 → 取值）",
            ));
        }
    }
    if let Some(t) = card.get("contract_text") {
        if t.as_str().is_none() {
            return Err(OrganError::value_error("contract_text 必须是字符串"));
        }
    }
    if let Some(clauses) = card.get("clauses") {
        let Some(arr) = clauses.as_array() else {
            return Err(OrganError::value_error("clauses 必须是数组"));
        };
        for c in arr {
            if c.as_object().is_none() || !has(c.get("number")) {
                return Err(OrganError::value_error("clauses 的每一条都必须有 number"));
            }
        }
    }
    Ok(())
}

fn gate_rules(rules: &[JsonValue]) -> (Vec<JsonValue>, Vec<JsonValue>, Vec<JsonValue>) {
    let mut kept = Vec::new();
    let mut reference = Vec::new();
    let mut disabled = Vec::new();
    for rule in rules {
        let mut missing = Vec::new();
        if !has(rule.get("clause")) {
            missing.push("条款号");
        }
        if !has(rule.get("clause_id")) {
            missing.push("条文锚点");
        }
        if !has(rule.get("source_id")) {
            missing.push("来源");
        }
        let anchored = missing.is_empty();
        let scope = get_s(rule, "scope");
        if get_s(rule, "status") != "verified" {
            if scope == "calc" || scope == "check" || scope == "quota" {
                disabled.push(JsonValue::obj(vec![
                    ("rule_id", opt_j(rule.get("rule_id"))),
                    ("title", opt_j(rule.get("title"))),
                    ("status", opt_j(rule.get("status"))),
                    (
                        "reason",
                        JsonValue::str("数值核对状态非 verified，不参与判定"),
                    ),
                ]));
            }
            continue;
        }
        if !anchored {
            if scope == "calc" || scope == "check" || scope == "quota" {
                disabled.push(JsonValue::obj(vec![
                    ("rule_id", opt_j(rule.get("rule_id"))),
                    ("title", opt_j(rule.get("title"))),
                    ("status", opt_j(rule.get("status"))),
                    (
                        "reason",
                        JsonValue::str(format!("缺锚点（{}），不参与判定", missing.join("、"))),
                    ),
                ]));
            }
            continue;
        }
        if scope == "quota" {
            reference.push(rule.clone());
            continue;
        }
        if scope == "calc" || scope == "check" {
            kept.push(rule.clone());
        }
    }
    (kept, reference, disabled)
}

fn str_arr(v: Option<&JsonValue>) -> Vec<String> {
    v.and_then(|x| x.as_array())
        .map(|a| a.iter().map(s).collect())
        .unwrap_or_default()
}

fn applicability(rule: &JsonValue, card: &JsonValue) -> &'static str {
    let cond = rule.get("applies_if");
    let party = cond.and_then(|c| c.get("party"));
    if let Some(p) = party {
        let arr = str_arr(Some(p));
        if !arr.is_empty() && !arr.contains(&"any".to_string()) {
            if get_s(card, "party").is_empty() || get_s(card, "party") == "unknown" {
                return "indeterminate";
            }
            if !arr.contains(&get_s(card, "party").to_string()) {
                return "not_applies";
            }
        }
    }
    let kinds = cond.and_then(|c| c.get("lease_kind"));
    if let Some(k) = kinds {
        let arr = str_arr(Some(k));
        if !arr.is_empty() && !arr.contains(&"any".to_string()) {
            let lk = if get_s(card, "lease_kind").is_empty() {
                "ordinary"
            } else {
                get_s(card, "lease_kind")
            };
            if !arr.contains(&lk.to_string()) {
                return "not_applies";
            }
        }
    }
    "applies"
}

fn base_finding(
    rule: &JsonValue,
    status: &str,
    reason: String,
    extra: Vec<(&str, JsonValue)>,
) -> JsonValue {
    let mut pairs: Vec<(String, JsonValue)> = vec![
        ("rule_id".into(), opt_j(rule.get("rule_id"))),
        ("title".into(), opt_j(rule.get("title"))),
        ("status".into(), JsonValue::str(status)),
        ("check_type".into(), opt_j(rule.get("check_type"))),
        ("effect".into(), opt_j(rule.get("effect"))),
        ("severity".into(), opt_j(rule.get("severity"))),
        ("scope".into(), opt_j(rule.get("scope"))),
        ("reason".into(), JsonValue::str(reason)),
        ("param".into(), opt_j(rule.get("param"))),
        ("observed".into(), JsonValue::Null),
        ("limit".into(), JsonValue::Null),
        ("op".into(), opt_j(rule.get("op"))),
        ("unit".into(), opt_j(rule.get("unit"))),
        ("clause".into(), opt_j(rule.get("clause"))),
        ("clause_id".into(), opt_j(rule.get("clause_id"))),
        ("source_id".into(), opt_j(rule.get("source_id"))),
    ];
    for (k, v) in extra {
        if let Some(slot) = pairs.iter_mut().find(|(ek, _)| ek == k) {
            slot.1 = v;
        } else {
            pairs.push((k.to_string(), v));
        }
    }
    JsonValue::obj_owned(pairs)
}

fn as_dec(v: &JsonValue) -> Option<f64> {
    match v {
        JsonValue::Int(i) => Some(*i as f64),
        JsonValue::BigInt(s) => s.parse().ok(),
        JsonValue::Float(f) => Some(*f),
        JsonValue::Str(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn check_numeric(rule: &JsonValue, card: &JsonValue) -> JsonValue {
    let op = get_s(rule, "op");
    let val = rule.get("value").filter(|v| !v.is_null());
    let Some(val) = val else {
        return base_finding(
            rule,
            "unknown",
            "该条无明确数值阈值，无法作数值判定".into(),
            vec![],
        );
    };
    let param = get_s(rule, "param");
    let obs = card
        .get("fields")
        .and_then(|f| f.get(param))
        .filter(|v| !v.is_null());
    let Some(obs) = obs else {
        return base_finding(
            rule,
            "unknown",
            format!(
                "合同未载明或无法抽取「{}」，无法判定",
                if param.is_empty() {
                    get_s(rule, "title")
                } else {
                    param
                }
            ),
            vec![("limit", val.clone())],
        );
    };
    let (Some(o), Some(l)) = (as_dec(obs), as_dec(val)) else {
        return base_finding(
            rule,
            "unknown",
            format!("约定值不是数值（{}），无法作数值判定", obs.py_repr()),
            vec![("limit", val.clone())],
        );
    };
    let ok = match op {
        "<=" => o <= l,
        "<" => o < l,
        ">=" => o >= l,
        ">" => o > l,
        "==" => o == l,
        _ => {
            return base_finding(
                rule,
                "unknown",
                format!("未知运算符 {}，无法判定", op),
                vec![],
            )
        }
    };
    let (ok_words, bad_words) = if op == ">=" || op == ">" {
        ("不低于规则下限", "低于规则下限")
    } else {
        ("未超过规则上限", "超过规则上限")
    };
    let unit = get_s(rule, "unit");
    let reason = format!(
        "约定 {}{}，{} {}{}",
        s(obs),
        unit,
        if ok { ok_words } else { bad_words },
        s(val),
        unit
    );
    base_finding(
        rule,
        if ok { "compliant" } else { "noncompliant" },
        reason,
        vec![("observed", obs.clone()), ("limit", val.clone())],
    )
}

fn check_deadline(rule: &JsonValue, card: &JsonValue) -> JsonValue {
    let op = get_s(rule, "op");
    let val = rule.get("value").filter(|v| !v.is_null());
    if op.is_empty() || val.is_none() {
        let param = get_s(rule, "param");
        let obs = card
            .get("fields")
            .and_then(|f| f.get(param))
            .filter(|v| !v.is_null());
        if let Some(declared) = obs {
            match declared {
                JsonValue::Bool(true) => {
                    return base_finding(rule, "compliant", "合同已约定该项期限".into(), vec![])
                }
                JsonValue::Bool(false) => {
                    return base_finding(
                        rule,
                        "unknown",
                        "合同未约定该项，依本条法定补充规则处理（非法定违反，仅提示）".into(),
                        vec![],
                    )
                }
                _ => {}
            }
        }
        return base_finding(
            rule,
            "unknown",
            "该条为程序性补充规则，无数值阈值，无法作数值判定".into(),
            vec![],
        );
    }
    check_numeric(rule, card)
}

fn looks_like_lease_contract(card: &JsonValue) -> bool {
    let text = get_s(card, "contract_text");
    if text.is_empty() {
        return false;
    }
    let kw = ["租赁", "出租", "承租", "租金", "押金"];
    kw.iter().any(|k| text.contains(k)) && has(card.get("clauses"))
}

fn check_elements(rule: &JsonValue, card: &JsonValue) -> JsonValue {
    let els = rule.get("elements").and_then(|v| v.as_array());
    let Some(els) = els else {
        return base_finding(
            rule,
            "unknown",
            "规则未登记要素清单，无法判定".into(),
            vec![],
        );
    };
    let text = get_s(card, "contract_text");
    if text.is_empty() {
        return base_finding(
            rule,
            "unknown",
            "无合同文本，无法判定要素完整性".into(),
            vec![],
        );
    }
    if !looks_like_lease_contract(card) {
        return base_finding(
            rule,
            "unknown",
            "输入文本不构成可识别的租赁合同，无法评估要素完整性（未观测，非缺失）".into(),
            vec![],
        );
    }
    let mut missing = Vec::new();
    for entry in els {
        let Some(arr) = entry.as_array() else {
            continue;
        };
        let name = s(&arr[0]);
        let aliases = arr
            .get(1)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(s).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut candidates = vec![name.clone()];
        candidates.extend(aliases);
        if !candidates
            .iter()
            .any(|c| !c.is_empty() && text.contains(c.as_str()))
        {
            missing.push(name);
        }
    }
    if missing.is_empty() {
        base_finding(
            rule,
            "compliant",
            format!("法定要素全部载明（{} 项）", els.len()),
            vec![],
        )
    } else {
        base_finding(
            rule,
            "noncompliant",
            format!(
                "缺失法定要素 {} 项：{}（建议补充）",
                missing.len(),
                missing.join("、")
            ),
            vec![],
        )
    }
}

fn judge_rule(rule: &JsonValue, card: &JsonValue) -> JsonValue {
    let state = applicability(rule, card);
    if state == "not_applies" {
        let cond = rule.get("applies_if");
        let mut bits = Vec::new();
        if let Some(p) = cond.and_then(|c| c.get("party")) {
            let arr = str_arr(Some(p));
            if !arr.is_empty() && !arr.contains(&"any".to_string()) {
                bits.push(format!(
                    "适用主体限于 {}（本合同主体判定为 {}）",
                    arr.join("/"),
                    get_s(card, "party")
                ));
            }
        }
        if let Some(k) = cond.and_then(|c| c.get("lease_kind")) {
            let arr = str_arr(Some(k));
            if !arr.is_empty() && !arr.contains(&"any".to_string()) {
                let lk = if get_s(card, "lease_kind").is_empty() {
                    "ordinary"
                } else {
                    get_s(card, "lease_kind")
                };
                bits.push(format!(
                    "适用房屋类型限于 {}（本合同为 {}）",
                    arr.join("/"),
                    lk
                ));
            }
        }
        let reason = if bits.is_empty() {
            "适用条件不满足".to_string()
        } else {
            bits.join("；")
        };
        return base_finding(rule, "skipped", reason, vec![]);
    }
    if state == "indeterminate" {
        let party = rule
            .get("applies_if")
            .and_then(|c| c.get("party"))
            .map(|p| str_arr(Some(p)))
            .unwrap_or_default();
        return base_finding(rule, "unknown", format!("无法确定合同主体（合同未载明出租人为{}），本规则是否适用存疑，需人工确认主体性质后重新判定", party.join("/")), vec![]);
    }
    match get_s(rule, "check_type") {
        "numeric_limit" => check_numeric(rule, card),
        "deadline_obligation" => check_deadline(rule, card),
        "element_completeness" => check_elements(rule, card),
        "text_prohibition" => base_finding(
            rule,
            "skipped",
            "该条为监管裁量/提示性条款，不针对本合同判定".into(),
            vec![],
        ),
        ct => base_finding(
            rule,
            "unknown",
            format!("未知判定类型 {}，无法判定", ct),
            vec![],
        ),
    }
}

fn to_finding(f: &JsonValue, basis: &Basis) -> Result<Finding, OrganError> {
    let status = get_s(f, "status");
    let verdict = match status {
        "compliant" => PASS,
        "noncompliant" => FAIL,
        _ => NOT_APPLICABLE,
    };
    let title = get_s(f, "title");
    let rid = get_s(f, "rule_id");
    let title = if title.is_empty() { rid } else { title };
    let reason = get_s(f, "reason");
    let cid = get_s(f, "clause_id");
    let anchor = if cid.is_empty() {
        None
    } else {
        Some(basis.anchor(cid)?)
    };
    let source_id = get_s(f, "source_id");
    let rs = rulesets()
        .get("rulesets")
        .and_then(|v| v.get("全国"))
        .unwrap();
    let mut src_title = None;
    let mut doc_no = None;
    for city in CITIES {
        if let Some(sources) = rulesets()
            .get("rulesets")
            .and_then(|v| v.get(city))
            .and_then(|r| r.get("sources"))
            .and_then(|v| v.as_array())
        {
            for src in sources {
                if get_s(src, "source_id") == source_id {
                    src_title = Some(get_s(src, "title").to_string());
                    doc_no = Some(get_s(src, "doc_no").to_string());
                }
            }
        }
    }
    let _ = rs;
    let ev = vec![
        ("status".to_string(), JsonValue::str(status)),
        ("check_type".into(), opt_j(f.get("check_type"))),
        ("effect".into(), opt_j(f.get("effect"))),
        ("severity".into(), opt_j(f.get("severity"))),
        ("scope".into(), opt_j(f.get("scope"))),
        ("param".into(), opt_j(f.get("param"))),
        ("observed".into(), opt_j(f.get("observed"))),
        ("limit".into(), opt_j(f.get("limit"))),
        ("op".into(), opt_j(f.get("op"))),
        ("unit".into(), opt_j(f.get("unit"))),
        ("clause".into(), opt_j(f.get("clause"))),
        ("source_id".into(), opt_j(f.get("source_id"))),
        (
            "source_title".into(),
            src_title.map(JsonValue::str).unwrap_or(JsonValue::Null),
        ),
        (
            "doc_no".into(),
            doc_no.map(JsonValue::str).unwrap_or(JsonValue::Null),
        ),
    ];
    Ok(Finding::new(rid, verdict, format!("{} — {}", title, reason), anchor).evidence_entries(ev))
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != CLAUSES_VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包坐标 {} 核对，条文库实为 {}",
            CLAUSES_VERSION,
            basis.version()
        )));
    }
    validate_card(subject)?;
    let city = get_s(subject, "city");
    let raw = rules_for_city(city);
    let (kept, reference, disabled) = gate_rules(&raw);
    let mut findings = Vec::new();
    for r in &kept {
        findings.push(to_finding(&judge_rule(r, subject), basis)?);
    }
    for r in &reference {
        findings.push(to_finding(
            &base_finding(r, "reference", REFERENCE_REASON.into(), vec![]),
            basis,
        )?);
    }
    for entry in &disabled {
        findings.push(
            Finding::new(
                get_s(entry, "rule_id"),
                NOT_APPLICABLE,
                format!(
                    "规则未启用（{}）— {}",
                    get_s(entry, "reason"),
                    get_s(entry, "title")
                ),
                None,
            )
            .evidence("status", opt_j(entry.get("status")))
            .evidence("scope", JsonValue::str("gate"))
            .evidence("disabled", JsonValue::Bool(true))
            .evidence("reason", opt_j(entry.get("reason"))),
        );
    }
    to_records(findings)
}
