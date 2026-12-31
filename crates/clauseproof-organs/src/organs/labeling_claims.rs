//! Organ `labeling-claims` — 1:1 port of legacy `src/clauseproof/packs/labeling-claims/`.

use clauseproof_core::basis::Basis;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::is_int;
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use regex::Regex;
use std::sync::OnceLock;

const BASIS_VERSION: &str = "2025-09-01";
const STATUS_PASS: &str = "pass";
const STATUS_FAIL: &str = "fail";
const STATUS_UNKNOWN: &str = "unknown";
const STATUS_SKIPPED: &str = "skipped";
const CARRIERS: &[&str] = &["text", "image", "audio", "video"];
const SOURCES: &[&str] = &["synthetic", "manual", "parsed"];
const SCENARIOS: &[&str] = &["authored", "exported", "propagated"];
const AI_PATTERN: &str = ".*(人工智能|AI).*";
const GEN_PATTERN: &str = ".*(生成|合成).*";
const HEAD_MID_TAIL: &[&str] = &["head", "tail", "middle"];
const EDGE_CORNER: &[&str] = &["edge", "corner"];
const SHA256_RE: &str = "^[0-9a-f]{64}$";

#[derive(Clone)]
struct Rule {
    rule_id: &'static str,
    scope: &'static str,
    carrier: &'static [&'static str],
    target: &'static str,
    check_type: &'static str,
    params_allowed: &'static [&'static str],
    params_regex: &'static str,
    params_expect: &'static str,
    params_min: Option<f64>,
    params_max: Option<f64>,
    severity: &'static str,
    scenarios: &'static [&'static str],
    clause_id: &'static str,
    status: &'static str,
}

const RULES: &[Rule] = &[
    Rule {
        rule_id: "measures:explicit:text.notice.position",
        scope: "explicit",
        carrier: &["text"],
        target: "text_explicit_notice",
        check_type: "position",
        params_allowed: HEAD_MID_TAIL,
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:explicit:image.notice.presence",
        scope: "explicit",
        carrier: &["image"],
        target: "image_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:explicit:audio.notice.presence",
        scope: "explicit",
        carrier: &["audio"],
        target: "audio_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:explicit:video.notice.presence",
        scope: "explicit",
        carrier: &["video"],
        target: "video_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:implicit:content.property.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_property",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "critical",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:implicit:service.provider.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_producer",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:implicit:content.id.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_id",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "",
        status: "pending",
    },
    Rule {
        rule_id: "measures:explicit:export.file.label.presence",
        scope: "explicit",
        carrier: &[],
        target: "exported_file_explicit_label",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &["exported"],
        clause_id: "measures:4-2",
        status: "verified",
    },
    Rule {
        rule_id: "measures:propagation:platform.hint.presence",
        scope: "explicit",
        carrier: &[],
        target: "propagation_platform_hint",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &["propagated"],
        clause_id: "measures:6",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:text.notice.presence",
        scope: "explicit",
        carrier: &["text"],
        target: "text_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.1:a",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:text.notice.position",
        scope: "explicit",
        carrier: &["text"],
        target: "text_explicit_notice",
        check_type: "position",
        params_allowed: HEAD_MID_TAIL,
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:5.1:d",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:text.notice.ai_element",
        scope: "explicit",
        carrier: &["text"],
        target: "text_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: AI_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.1:b1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:text.notice.gen_element",
        scope: "explicit",
        carrier: &["text"],
        target: "text_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: GEN_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.1:b2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:image.notice.presence",
        scope: "explicit",
        carrier: &["image"],
        target: "image_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.2:a",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:image.notice.position",
        scope: "explicit",
        carrier: &["image"],
        target: "image_explicit_notice",
        check_type: "position",
        params_allowed: EDGE_CORNER,
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:5.2:c",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:image.notice.ai_element",
        scope: "explicit",
        carrier: &["image"],
        target: "image_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: AI_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.2:b1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:image.notice.gen_element",
        scope: "explicit",
        carrier: &["image"],
        target: "image_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: GEN_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.2:b2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:audio.notice.presence",
        scope: "explicit",
        carrier: &["audio"],
        target: "audio_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.3:a",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:audio.notice.position",
        scope: "explicit",
        carrier: &["audio"],
        target: "audio_explicit_notice",
        check_type: "position",
        params_allowed: HEAD_MID_TAIL,
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:5.3:d",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:audio.notice.ai_element",
        scope: "explicit",
        carrier: &["audio"],
        target: "audio_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: AI_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.3:b1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:audio.notice.gen_element",
        scope: "explicit",
        carrier: &["audio"],
        target: "audio_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: GEN_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.3:b2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:video.notice.presence",
        scope: "explicit",
        carrier: &["video"],
        target: "video_explicit_notice",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.4:a",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:video.notice.position",
        scope: "explicit",
        carrier: &["video"],
        target: "video_explicit_notice",
        check_type: "position",
        params_allowed: HEAD_MID_TAIL,
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:5.4:c",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:video.notice.ai_element",
        scope: "explicit",
        carrier: &["video"],
        target: "video_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: AI_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.4:b1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:explicit:video.notice.gen_element",
        scope: "explicit",
        carrier: &["video"],
        target: "video_explicit_notice",
        check_type: "pattern",
        params_allowed: &[],
        params_regex: GEN_PATTERN,
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:5.4:b2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_property.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_property",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "critical",
        scenarios: &[],
        clause_id: "gb45438:6.1:a1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_property.enum",
        scope: "implicit",
        carrier: &[],
        target: "content_property",
        check_type: "enum",
        params_allowed: &["1", "2", "3"],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:E:c1",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_producer.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_producer",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:6.1:a2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_producer.type",
        scope: "implicit",
        carrier: &[],
        target: "content_producer",
        check_type: "type",
        params_allowed: &[],
        params_regex: "",
        params_expect: "string",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:E:d2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_id.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_id",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:6.1:a3",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_id.type",
        scope: "implicit",
        carrier: &[],
        target: "content_id",
        check_type: "type",
        params_allowed: &[],
        params_regex: "",
        params_expect: "string",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &[],
        clause_id: "gb45438:E:e2",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:implicit_label.uniqueness",
        scope: "implicit",
        carrier: &[],
        target: "content_property",
        check_type: "unique",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &[],
        clause_id: "gb45438:6.1:c",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:content_propagator.presence",
        scope: "implicit",
        carrier: &[],
        target: "content_propagator",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "major",
        scenarios: &["propagated"],
        clause_id: "gb45438:6.1:a4",
        status: "verified",
    },
    Rule {
        rule_id: "gb45438:implicit:propagate_id.presence",
        scope: "implicit",
        carrier: &[],
        target: "propagate_id",
        check_type: "presence",
        params_allowed: &[],
        params_regex: "",
        params_expect: "",
        params_min: None,
        params_max: None,
        severity: "minor",
        scenarios: &["propagated"],
        clause_id: "gb45438:6.1:a5",
        status: "verified",
    },
];

const FIELDS: &[(&str, &[&str])] = &[
    (
        "content_property",
        &["AIGC:Label", "AIGC.Label", "aigc.label", "Label"],
    ),
    (
        "content_producer",
        &[
            "AIGC:ContentProducer",
            "AIGC.ContentProducer",
            "aigc.contentproducer",
            "ContentProducer",
        ],
    ),
    (
        "content_id",
        &[
            "AIGC:ProduceID",
            "AIGC.ProduceID",
            "aigc.produceid",
            "ProduceID",
        ],
    ),
    (
        "content_propagator",
        &[
            "AIGC:ContentPropagator",
            "AIGC.ContentPropagator",
            "aigc.contentpropagator",
            "ContentPropagator",
            "AIGC:Propagator",
            "AIGC.Propagator",
            "aigc.propagator",
            "Propagator",
        ],
    ),
    (
        "propagate_id",
        &[
            "AIGC:PropagateID",
            "AIGC.PropagateID",
            "aigc.propagateid",
            "PropagateID",
            "AIGC:PropagatorID",
            "AIGC.PropagatorID",
            "aigc.propagatorid",
            "PropagatorID",
        ],
    ),
];

fn pending_rule_ids() -> Vec<&'static str> {
    RULES
        .iter()
        .filter(|r| r.status != "verified")
        .map(|r| r.rule_id)
        .collect()
}

struct Card {
    card_id: String,
    carrier: String,
    content_sha256: String,
    explicit: Vec<JsonValue>,
    implicit: JsonValue,
    scenario: String,
    observed_explicit: bool,
    observed_implicit: bool,
    implicit_duplicate_keys: Vec<String>,
}

fn checked_str<'a>(
    v: &'a JsonValue,
    key: &str,
    card_id: &str,
    msg: &str,
) -> Result<&'a str, OrganError> {
    match v.get(key).and_then(|x| x.as_str()) {
        Some(s) if !s.trim().is_empty() => Ok(s),
        _ => Err(OrganError::value_error(msg.replace("{card_id}", card_id))),
    }
}

fn card_from_subject(data: &JsonValue) -> Result<Card, OrganError> {
    if data.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "标识卡必须是 JSON 对象，得到 {}",
            data.type_name()
        )));
    }
    let card_id = checked_str(
        data,
        "card_id",
        "",
        "标识卡缺少合法 card_id（须为非空字符串）",
    )?
    .to_string();
    let carrier = data
        .get("carrier")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !CARRIERS.contains(&carrier.as_str()) {
        return Err(OrganError::value_error(format!(
            "标识卡 {} 的 carrier 非法：{}（须为 {} 之一）",
            card_id,
            data.get("carrier")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr(),
            CARRIERS.join("/")
        )));
    }
    let content_sha256 = data
        .get("content_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    re_match(SHA256_RE, &content_sha256).ok_or_else(|| {
        OrganError::value_error(format!(
            "标识卡 {} 的 content_sha256 缺失或不合法（须为 64 位小写 hex）",
            card_id
        ))
    })?;
    let source = data
        .get("source")
        .and_then(|v| v.as_str())
        .unwrap_or("manual");
    if !SOURCES.contains(&source) {
        return Err(OrganError::value_error(format!(
            "标识卡 {} 的 source 非法：{}（须为 {} 之一）",
            card_id,
            data.get("source")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr(),
            SOURCES.join("/")
        )));
    }
    let scenario = data
        .get("scenario")
        .and_then(|v| v.as_str())
        .unwrap_or("authored");
    if !SCENARIOS.contains(&scenario) {
        return Err(OrganError::value_error(format!(
            "标识卡 {} 的 scenario 非法：{}（须为 {} 之一）",
            card_id,
            data.get("scenario")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr(),
            SCENARIOS.join("/")
        )));
    }
    let observed = data.get("observed");
    let mut observed_explicit = true;
    let mut observed_implicit = true;
    if let Some(o) = observed {
        if o.as_object().is_none() {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 observed 必须是对象（scope → bool）",
                card_id
            )));
        }
        let pairs = o.as_object().unwrap();
        for (k, _) in pairs {
            if k != "explicit" && k != "implicit" {
                return Err(OrganError::value_error(format!(
                    "标识卡 {} 的 observed 含未知 scope：{}（须为 explicit/implicit）",
                    card_id,
                    JsonValue::str(k.clone()).py_repr()
                )));
            }
        }
        for (k, v) in pairs {
            let b = v.as_bool().ok_or_else(|| {
                OrganError::value_error(format!(
                    "标识卡 {} 的 observed[{}] 必须是布尔值",
                    card_id, k
                ))
            })?;
            if k == "explicit" {
                observed_explicit = b;
            } else {
                observed_implicit = b;
            }
        }
    }
    let explicit = match data.get("explicit") {
        None => Vec::new(),
        Some(JsonValue::Array(a)) => a.clone(),
        Some(_) => {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 explicit 必须是数组",
                card_id
            )))
        }
    };
    for (i, item) in explicit.iter().enumerate() {
        if item.as_object().is_none() {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 explicit[{}] 必须是对象",
                card_id, i
            )));
        }
        if !item
            .get("element")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
        {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 explicit[{}] 缺少合法 element",
                card_id, i
            )));
        }
    }
    let implicit = match data.get("implicit") {
        None => JsonValue::Object(vec![]),
        Some(v @ JsonValue::Object(_)) => v.clone(),
        Some(_) => {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 implicit 必须是对象",
                card_id
            )))
        }
    };
    let duplicate_keys = match data.get("implicit_duplicate_keys") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(JsonValue::Array(arr)) => {
            let mut out = Vec::new();
            for key in arr {
                match key.as_str() {
                    Some(s) if !s.is_empty() => out.push(s.to_string()),
                    _ => {
                        return Err(OrganError::value_error(format!(
                            "标识卡 {} 的 implicit_duplicate_keys 必须是非空字符串数组",
                            card_id
                        )))
                    }
                }
            }
            out
        }
        Some(_) => {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 implicit_duplicate_keys 必须是非空字符串数组",
                card_id
            )))
        }
    };
    let notes = match data.get("notes") {
        None | Some(JsonValue::Null) => "",
        Some(JsonValue::Str(s)) => s.as_str(),
        Some(_) => {
            return Err(OrganError::value_error(format!(
                "标识卡 {} 的 notes 必须是字符串",
                card_id
            )))
        }
    };
    let _ = notes;
    Ok(Card {
        card_id,
        carrier,
        content_sha256,
        explicit,
        implicit,
        scenario: scenario.to_string(),
        observed_explicit,
        observed_implicit,
        implicit_duplicate_keys: duplicate_keys,
    })
}

fn re_match(_pattern: &str, text: &str) -> Option<()> {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(SHA256_RE).unwrap());
    if RE.get().unwrap().is_match(text) {
        Some(())
    } else {
        None
    }
}

struct RawFinding {
    rule_id: &'static str,
    scope: &'static str,
    target: &'static str,
    code: &'static str,
    severity: &'static str,
    scenario: String,
    status: &'static str,
    message: String,
    evidence: Vec<(String, JsonValue)>,
    clause_id: &'static str,
}

fn json_eq(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (JsonValue::Int(i), JsonValue::Float(f)) | (JsonValue::Float(f), JsonValue::Int(i)) => {
            (*i as f64) == *f
        }
        (JsonValue::BigInt(s), JsonValue::Float(f))
        | (JsonValue::Float(f), JsonValue::BigInt(s)) => s.parse::<f64>().ok() == Some(*f),
        _ => a == b,
    }
}

fn py_type_name(v: &JsonValue) -> &'static str {
    match v {
        JsonValue::Bool(_) => "bool",
        JsonValue::Int(_) | JsonValue::BigInt(_) => "int",
        JsonValue::Float(_) => "float",
        JsonValue::Str(_) => "str",
        JsonValue::Array(_) => "list",
        JsonValue::Object(_) => "dict",
        JsonValue::Null => "NoneType",
    }
}

fn type_matches(v: &JsonValue, expect: &str) -> bool {
    match expect {
        "string" => matches!(v, JsonValue::Str(_)),
        "int" => is_int(v),
        "number" => matches!(
            v,
            JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Float(_)
        ),
        "bool" => matches!(v, JsonValue::Bool(_)),
        "list" => matches!(v, JsonValue::Array(_)),
        "object" => matches!(v, JsonValue::Object(_)),
        _ => false,
    }
}

fn str_list(items: &[&str]) -> JsonValue {
    JsonValue::Array(items.iter().map(|s| JsonValue::str(*s)).collect())
}

fn evaluate_check(
    rule: &Rule,
    observed: &JsonValue,
) -> (&'static str, &'static str, String, Vec<(String, JsonValue)>) {
    let ct = rule.check_type;
    if ct == "presence" {
        let absent = matches!(observed, JsonValue::Null)
            || matches!(observed, JsonValue::Str(s) if s.is_empty());
        if absent {
            let code = if rule.scope == "explicit" {
                "element_absent"
            } else {
                "field_absent"
            };
            return (
                STATUS_FAIL,
                code,
                "必需项缺失".into(),
                vec![("observed".into(), JsonValue::Null)],
            );
        }
        return (
            STATUS_PASS,
            "",
            "存在且非空".into(),
            vec![("observed".into(), observed.clone())],
        );
    }
    if matches!(observed, JsonValue::Null) {
        let code = if rule.scope == "explicit" {
            "element_absent_cannot_verify"
        } else {
            "field_absent_cannot_verify"
        };
        return (
            STATUS_UNKNOWN,
            code,
            "缺值，无法核验该项约束".into(),
            vec![("observed".into(), JsonValue::Null)],
        );
    }
    match ct {
        "position" | "enum" => {
            let allowed = str_list(rule.params_allowed);
            let ok = rule
                .params_allowed
                .iter()
                .any(|a| json_eq(observed, &JsonValue::str(*a)));
            if ok {
                let msg = if ct == "position" {
                    "位置在允许集内"
                } else {
                    "取值在枚举内"
                };
                (
                    STATUS_PASS,
                    "",
                    msg.into(),
                    vec![
                        ("observed".into(), observed.clone()),
                        ("expected".into(), allowed),
                    ],
                )
            } else {
                let (code, msg) = if ct == "position" {
                    ("position_not_allowed", "位置不在允许集内")
                } else {
                    ("value_not_allowed", "取值不在枚举内")
                };
                (
                    STATUS_FAIL,
                    code,
                    msg.into(),
                    vec![
                        ("observed".into(), observed.clone()),
                        ("expected".into(), allowed),
                    ],
                )
            }
        }
        "pattern" => {
            let text = py_str(observed);
            let re = Regex::new(rule.params_regex).expect("frozen regex");
            let matched = re
                .find(&text)
                .map(|m| m.start() == 0 && m.end() == text.len())
                .unwrap_or(false);
            if matched {
                (
                    STATUS_PASS,
                    "",
                    "格式匹配".into(),
                    vec![
                        ("observed".into(), JsonValue::str(text)),
                        ("expected".into(), JsonValue::str(rule.params_regex)),
                    ],
                )
            } else {
                (
                    STATUS_FAIL,
                    "format_mismatch",
                    "格式不匹配".into(),
                    vec![
                        ("observed".into(), JsonValue::str(text)),
                        ("expected".into(), JsonValue::str(rule.params_regex)),
                    ],
                )
            }
        }
        "type" => {
            let ok = type_matches(observed, rule.params_expect);
            let ev = vec![
                ("observed".into(), JsonValue::str(py_type_name(observed))),
                ("expected".into(), JsonValue::str(rule.params_expect)),
            ];
            if ok {
                (STATUS_PASS, "", "类型匹配".into(), ev)
            } else {
                (STATUS_FAIL, "type_mismatch", "类型不匹配".into(), ev)
            }
        }
        "range" => {
            let val = observed.as_f64();
            let Some(value) = val else {
                return (
                    STATUS_FAIL,
                    "type_mismatch",
                    "取值范围检查要求数值".into(),
                    vec![("observed".into(), observed.clone())],
                );
            };
            let ok = rule.params_min.map(|lo| value >= lo).unwrap_or(true)
                && rule.params_max.map(|hi| value <= hi).unwrap_or(true);
            let expected = JsonValue::obj(vec![
                (
                    "min",
                    rule.params_min
                        .map(JsonValue::float)
                        .unwrap_or(JsonValue::Null),
                ),
                (
                    "max",
                    rule.params_max
                        .map(JsonValue::float)
                        .unwrap_or(JsonValue::Null),
                ),
            ]);
            let ev = vec![
                ("observed".into(), JsonValue::float(value)),
                ("expected".into(), expected),
            ];
            if ok {
                (STATUS_PASS, "", "取值在范围内".into(), ev)
            } else {
                (STATUS_FAIL, "value_out_of_range", "取值超出范围".into(), ev)
            }
        }
        _ => unreachable!("frozen check_type"),
    }
}

fn rules_for(
    scope: &str,
    carrier: &str,
    scenario: &str,
) -> (Vec<&'static Rule>, Vec<&'static Rule>) {
    let mut applicable = Vec::new();
    let mut skipped = Vec::new();
    for rule in RULES {
        if rule.status != "verified" || rule.scope != scope {
            continue;
        }
        if !rule.carrier.is_empty() && !rule.carrier.contains(&carrier) {
            continue;
        }
        if rule.scenarios.is_empty() || rule.scenarios.contains(&scenario) {
            applicable.push(rule);
        } else {
            skipped.push(rule);
        }
    }
    (applicable, skipped)
}

fn skipped_raw(rule: &'static Rule, scenario: &str) -> RawFinding {
    RawFinding {
        rule_id: rule.rule_id,
        scope: rule.scope,
        target: rule.target,
        code: "scenario_not_applicable",
        severity: rule.severity,
        scenario: scenario.to_string(),
        status: STATUS_SKIPPED,
        message: format!(
            "场景不适用（本条仅适用于 {}）：{}",
            rule.scenarios.join("/"),
            scenario
        ),
        evidence: vec![
            ("scenario".into(), JsonValue::str(scenario)),
            ("applies_to".into(), str_list(rule.scenarios)),
        ],
        clause_id: rule.clause_id,
    }
}

fn check_explicit(card: &Card) -> Vec<RawFinding> {
    let (applicable, skipped) = rules_for("explicit", &card.carrier, &card.scenario);
    let mut out: Vec<RawFinding> = skipped
        .iter()
        .map(|r| skipped_raw(r, &card.scenario))
        .collect();
    for rule in applicable {
        if !card.observed_explicit {
            out.push(RawFinding {
                rule_id: rule.rule_id,
                scope: rule.scope,
                target: rule.target,
                code: "explicit_not_observed",
                severity: rule.severity,
                scenario: card.scenario.clone(),
                status: STATUS_UNKNOWN,
                message:
                    "显式标识作用域未被观测（解析通路无法读取渲染后的文字/语音），不臆测合规性"
                        .into(),
                evidence: vec![("observed".into(), JsonValue::Bool(false))],
                clause_id: rule.clause_id,
            });
            continue;
        }
        let element = card
            .explicit
            .iter()
            .find(|e| e.get("element").and_then(|v| v.as_str()) == Some(rule.target));
        let Some(element) = element else {
            if rule.check_type == "presence" {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "element_absent",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_FAIL,
                    message: format!("显式标识要素缺失：{}", rule.target),
                    evidence: vec![("observed".into(), JsonValue::Null)],
                    clause_id: rule.clause_id,
                });
            } else {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "element_absent_cannot_verify",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_UNKNOWN,
                    message: format!("显式要素缺失，无法核验其{}约束", rule.check_type),
                    evidence: vec![("observed".into(), JsonValue::Null)],
                    clause_id: rule.clause_id,
                });
            }
            continue;
        };
        match element.get("present") {
            Some(JsonValue::Bool(false)) => {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "element_not_present",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_FAIL,
                    message: format!("显式标识要素声明为不存在：{}", rule.target),
                    evidence: vec![("observed".into(), JsonValue::Bool(false))],
                    clause_id: rule.clause_id,
                });
                continue;
            }
            Some(JsonValue::Bool(true)) => {}
            other => {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "element_presence_unknown",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_UNKNOWN,
                    message: format!(
                        "显式要素未声明 present，无法判定是否具备标识：{}",
                        rule.target
                    ),
                    evidence: vec![("observed".into(), other.cloned().unwrap_or(JsonValue::Null))],
                    clause_id: rule.clause_id,
                });
                continue;
            }
        }
        if rule.check_type == "presence" {
            out.push(RawFinding {
                rule_id: rule.rule_id,
                scope: rule.scope,
                target: rule.target,
                code: "",
                severity: rule.severity,
                scenario: card.scenario.clone(),
                status: STATUS_PASS,
                message: "显式标识要素存在".into(),
                evidence: vec![("observed".into(), JsonValue::Bool(true))],
                clause_id: rule.clause_id,
            });
        } else if rule.check_type == "position" {
            match element.get("position") {
                None | Some(JsonValue::Null) => {
                    out.push(RawFinding {
                        rule_id: rule.rule_id,
                        scope: rule.scope,
                        target: rule.target,
                        code: "position_unknown",
                        severity: rule.severity,
                        scenario: card.scenario.clone(),
                        status: STATUS_UNKNOWN,
                        message: format!("要素存在但未记录位置，无法核验位置约束：{}", rule.target),
                        evidence: vec![
                            ("observed".into(), JsonValue::Null),
                            ("expected".into(), str_list(rule.params_allowed)),
                        ],
                        clause_id: rule.clause_id,
                    });
                }
                Some(pos) => {
                    let (status, code, message, evidence) = evaluate_check(rule, pos);
                    out.push(RawFinding {
                        rule_id: rule.rule_id,
                        scope: rule.scope,
                        target: rule.target,
                        code,
                        severity: rule.severity,
                        scenario: card.scenario.clone(),
                        status,
                        message,
                        evidence,
                        clause_id: rule.clause_id,
                    });
                }
            }
        } else {
            let val = element.get("value").cloned().unwrap_or(JsonValue::Null);
            let (status, code, message, evidence) = evaluate_check(rule, &val);
            out.push(RawFinding {
                rule_id: rule.rule_id,
                scope: rule.scope,
                target: rule.target,
                code,
                severity: rule.severity,
                scenario: card.scenario.clone(),
                status,
                message,
                evidence,
                clause_id: rule.clause_id,
            });
        }
    }
    out
}

struct Resolution {
    national_field: &'static str,
    value: JsonValue,
    matched_key: Option<String>,
    alternatives: Vec<String>,
}

impl Resolution {
    fn found(&self) -> bool {
        self.matched_key.is_some()
    }
    fn all_matched_keys(&self) -> Vec<String> {
        if let Some(k) = &self.matched_key {
            let mut v = vec![k.clone()];
            v.extend(self.alternatives.iter().cloned());
            v
        } else {
            Vec::new()
        }
    }
}

fn resolve_fields(implicit: &JsonValue) -> Vec<Resolution> {
    let mut out = Vec::new();
    for (national_field, keys) in FIELDS {
        let mut matched_key = None;
        let mut alternatives = Vec::new();
        for key in *keys {
            if implicit.contains_key(key) {
                if matched_key.is_none() {
                    matched_key = Some((*key).to_string());
                } else {
                    alternatives.push((*key).to_string());
                }
            }
        }
        let value = matched_key
            .as_ref()
            .and_then(|k| implicit.get(k))
            .cloned()
            .unwrap_or(JsonValue::Null);
        out.push(Resolution {
            national_field,
            value,
            matched_key,
            alternatives,
        });
    }
    out
}

fn check_unique(rule: &'static Rule, resolutions: &[Resolution], card: &Card) -> RawFinding {
    let mut duplicated: Vec<JsonValue> = Vec::new();
    for res in resolutions {
        let keys = res.all_matched_keys();
        let repeated: Vec<String> = card
            .implicit_duplicate_keys
            .iter()
            .filter(|k| keys.contains(k))
            .cloned()
            .collect();
        if keys.len() + repeated.len() > 1 {
            duplicated.push(JsonValue::obj(vec![
                ("national_field", JsonValue::str(res.national_field)),
                (
                    "keys",
                    JsonValue::Array(keys.iter().map(|s| JsonValue::str(s.clone())).collect()),
                ),
                (
                    "repeated_keys",
                    JsonValue::Array(repeated.iter().map(|s| JsonValue::str(s.clone())).collect()),
                ),
            ]));
        }
    }
    let mut observed_keys = Vec::new();
    for res in resolutions {
        observed_keys.extend(res.all_matched_keys());
    }
    let evidence = vec![
        (
            "observed_keys".into(),
            JsonValue::Array(
                observed_keys
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        ("duplicated".into(), JsonValue::Array(duplicated.clone())),
    ];
    if observed_keys.is_empty() {
        RawFinding {
            rule_id: rule.rule_id,
            scope: rule.scope,
            target: rule.target,
            code: "field_absent_cannot_verify",
            severity: rule.severity,
            scenario: card.scenario.clone(),
            status: STATUS_UNKNOWN,
            message: "未观测到任何隐式标识要素，无法核验唯一性约束".into(),
            evidence,
            clause_id: rule.clause_id,
        }
    } else if duplicated.is_empty() {
        RawFinding {
            rule_id: rule.rule_id,
            scope: rule.scope,
            target: rule.target,
            code: "",
            severity: rule.severity,
            scenario: card.scenario.clone(),
            status: STATUS_PASS,
            message: "文件元数据隐式标识仅保留一份".into(),
            evidence,
            clause_id: rule.clause_id,
        }
    } else {
        RawFinding {
            rule_id: rule.rule_id,
            scope: rule.scope,
            target: rule.target,
            code: "duplicate_implicit_label",
            severity: rule.severity,
            scenario: card.scenario.clone(),
            status: STATUS_FAIL,
            message: format!(
                "文件元数据隐式标识被重复保留（{} 个要素存在多份）：同一标识应仅保留一份",
                duplicated.len()
            ),
            evidence,
            clause_id: rule.clause_id,
        }
    }
}

fn check_implicit(card: &Card) -> Vec<RawFinding> {
    let resolutions = resolve_fields(&card.implicit);
    let (applicable, skipped) = rules_for("implicit", &card.carrier, &card.scenario);
    let mut out: Vec<RawFinding> = skipped
        .iter()
        .map(|r| skipped_raw(r, &card.scenario))
        .collect();
    for rule in applicable {
        if !card.observed_implicit {
            out.push(RawFinding {
                rule_id: rule.rule_id,
                scope: rule.scope,
                target: rule.target,
                code: "implicit_not_observed",
                severity: rule.severity,
                scenario: card.scenario.clone(),
                status: STATUS_UNKNOWN,
                message: "隐式标识作用域未被观测（无元数据来源），不臆测合规性".into(),
                evidence: vec![("observed".into(), JsonValue::Bool(false))],
                clause_id: rule.clause_id,
            });
            continue;
        }
        if rule.check_type == "unique" {
            out.push(check_unique(rule, &resolutions, card));
            continue;
        }
        let Some(res) = resolutions.iter().find(|r| r.national_field == rule.target) else {
            out.push(RawFinding {
                rule_id: rule.rule_id,
                scope: rule.scope,
                target: rule.target,
                code: "field_not_in_mapping",
                severity: rule.severity,
                scenario: card.scenario.clone(),
                status: STATUS_UNKNOWN,
                message: format!("规则引用的国标字段不在映射表中：{}", rule.target),
                evidence: vec![("observed".into(), JsonValue::Null)],
                clause_id: rule.clause_id,
            });
            continue;
        };
        let mut ev: Vec<(String, JsonValue)> = vec![(
            "observed_key".into(),
            res.matched_key
                .clone()
                .map(JsonValue::str)
                .unwrap_or(JsonValue::Null),
        )];
        if !res.alternatives.is_empty() {
            ev.push((
                "alternatives".into(),
                JsonValue::Array(
                    res.alternatives
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ));
        }
        if !res.found() {
            if rule.check_type == "presence" {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "field_absent",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_FAIL,
                    message: format!("隐式标识字段缺失：{}", rule.target),
                    evidence: ev,
                    clause_id: rule.clause_id,
                });
            } else {
                out.push(RawFinding {
                    rule_id: rule.rule_id,
                    scope: rule.scope,
                    target: rule.target,
                    code: "field_absent_cannot_verify",
                    severity: rule.severity,
                    scenario: card.scenario.clone(),
                    status: STATUS_UNKNOWN,
                    message: format!(
                        "隐式字段缺失，无法核验其{}约束：{}",
                        rule.check_type, rule.target
                    ),
                    evidence: ev,
                    clause_id: rule.clause_id,
                });
            }
            continue;
        }
        let (status, code, message, extra) = evaluate_check(rule, &res.value);
        ev.extend(extra);
        out.push(RawFinding {
            rule_id: rule.rule_id,
            scope: rule.scope,
            target: rule.target,
            code,
            severity: rule.severity,
            scenario: card.scenario.clone(),
            status,
            message,
            evidence: ev,
            clause_id: rule.clause_id,
        });
    }
    out
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    let card = card_from_subject(subject)?;
    if basis.version() != BASIS_VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据 {} 核对，条文库实为 {}",
            BASIS_VERSION,
            basis.version()
        )));
    }
    let mut raws = check_explicit(&card);
    raws.extend(check_implicit(&card));
    let mut findings = Vec::new();
    for raw in raws {
        let anchor = basis.anchor(raw.clause_id)?;
        let verdict = match raw.status {
            STATUS_PASS => PASS,
            STATUS_FAIL => FAIL,
            _ => NOT_APPLICABLE,
        };
        let message = if raw.status == STATUS_PASS || raw.status == STATUS_FAIL {
            raw.message
        } else {
            format!(
                "未判定（{}）：{}",
                if raw.code.is_empty() {
                    raw.status
                } else {
                    raw.code
                },
                raw.message
            )
        };
        let mut ev: Vec<(String, JsonValue)> = vec![
            ("scope".into(), JsonValue::str(raw.scope)),
            ("target".into(), JsonValue::str(raw.target)),
            ("code".into(), JsonValue::str(raw.code)),
            ("severity".into(), JsonValue::str(raw.severity)),
            ("scenario".into(), JsonValue::str(raw.scenario)),
        ];
        for (k, v) in raw.evidence {
            if let Some(slot) = ev.iter_mut().find(|(ek, _)| *ek == k) {
                slot.1 = v;
            } else {
                ev.push((k, v));
            }
        }
        findings
            .push(Finding::new(raw.rule_id, verdict, message, Some(anchor)).evidence_entries(ev));
    }
    let pending = pending_rule_ids();
    findings.push(
        Finding::new(
            "ruleset.pending",
            NOT_APPLICABLE,
            format!(
                "{} 条待核对（status=pending）条目未进入判定路径：{}",
                pending.len(),
                pending.join("、")
            ),
            None,
        )
        .evidence("pending_rules", JsonValue::Int(pending.len() as i64))
        .evidence(
            "rule_ids",
            JsonValue::Array(pending.iter().map(|s| JsonValue::str(*s)).collect()),
        ),
    );
    to_records(findings)
}
