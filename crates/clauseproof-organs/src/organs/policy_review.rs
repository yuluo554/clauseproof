//! Organ `policy-review` — 1:1 port of legacy `src/clauseproof/packs/policy-review/`.
//!
//! Split → shadow-normalize → deterministic regex match → anchor map → grade.
//! Regexes are compiled once and each clause's shadow string is built once
//! (legacy rebuilt it per pattern), giving the >100× long-text speedup.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;
use regex::{Regex, RegexSet};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const VERSION: &str = "2026-10-18";
const CLAUSE_RULES: &str = "contract.rules";
const CLAUSE_SPLIT: &str = "contract.split";
const CLAUSE_GRADING: &str = "contract.grading";
const CLAUSE_NOTICE: &str = "contract.notice";
const CLAUSE_SUMMARY: &str = "contract.summary";
const EXCERPT_MAX_CHARS: usize = 120;
const BACKGROUND_PREFIX: &str = "CIVIL-";
const LEVEL_RANK: &[(&str, usize)] = &[("high", 0), ("medium", 1), ("notice", 2)];

fn rank(level: &str) -> usize {
    LEVEL_RANK
        .iter()
        .find(|(k, _)| *k == level)
        .map(|(_, r)| *r)
        .unwrap_or(3)
}

fn level_label(level: &str) -> &'static str {
    match level {
        "high" => "高",
        "medium" => "中",
        "notice" => "提示",
        _ => "",
    }
}

#[derive(Clone)]
struct FeatureRule {
    feature_id: String,
    regex: Regex,
    global_index: usize,
    pattern_src: String,
}

#[derive(Clone)]
struct Escalation {
    level: String,
    refs: Vec<String>,
}

#[derive(Clone)]
struct PatternRule {
    pattern_id: String,
    name_zh: String,
    severity_base: String,
    needs_semantic: bool,
    trigger_features: Vec<FeatureRule>,
    negation: Vec<FeatureRule>,
    neutralizers: Vec<FeatureRule>,
    escalation: Vec<Escalation>,
    statute_anchors: Vec<String>,
    background_anchors: Vec<String>,
}

struct Library {
    manifest: &'static JsonValue,
    patterns: Vec<PatternRule>,
    pattern_map: BTreeMap<String, usize>,
    anchors: BTreeMap<String, JsonValue>,
    coordinate: JsonValue,
    feature_set: RegexSet,
}

fn compile_features(raw: Option<&JsonValue>) -> Vec<FeatureRule> {
    let Some(items) = raw.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let fid = item
            .get("feature_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let value = item.get("value").and_then(|v| v.as_str()).unwrap_or("");
        if let Ok(regex) = Regex::new(value) {
            out.push(FeatureRule {
                feature_id: fid,
                regex,
                global_index: 0,
                pattern_src: value.to_string(),
            });
        }
    }
    out
}

fn load_library() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| {
        let manifest = data::json_static("policy-review", "manifest.json");
        let mut anchors: BTreeMap<String, JsonValue> = BTreeMap::new();
        for sid in manifest
            .get("statutes")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let name = format!("statute-{}.json", sid.as_str().unwrap_or(""));
            let statute = data::json_static("policy-review", &name);
            let source_url = statute
                .get("source_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let verified_on = statute
                .get("verified_on")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let sid_str = statute
                .get("statute_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            for article in statute
                .get("articles")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let anchor_id = article
                    .get("anchor_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let text = article
                    .get("anchor_text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let status = article.get("status").and_then(|v| v.as_str()).unwrap_or("");
                let eligible = status == "verified"
                    && !text.trim().is_empty()
                    && !source_url.is_empty()
                    && !verified_on.is_empty();
                anchors.insert(
                    anchor_id.clone(),
                    JsonValue::obj(vec![
                        ("anchor_id", JsonValue::str(anchor_id)),
                        ("statute_id", JsonValue::str(sid_str.clone())),
                        (
                            "article",
                            article.get("article").cloned().unwrap_or(JsonValue::Null),
                        ),
                        ("anchor_text", JsonValue::str(text)),
                        ("source_url", JsonValue::str(source_url.clone())),
                        ("verified_on", JsonValue::str(verified_on.clone())),
                        ("status", JsonValue::str(status)),
                        ("eligible", JsonValue::Bool(eligible)),
                    ]),
                );
            }
        }
        let mut patterns = Vec::new();
        let mut pattern_map = BTreeMap::new();
        for pid in manifest
            .get("patterns")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let pid = pid.as_str().unwrap_or("");
            let name = format!("pattern-{}.json", pid.to_lowercase());
            let p = data::json_static("policy-review", &name);
            let escalation = p
                .get("escalation")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let level = item.get("level")?.as_str()?.to_string();
                            let mut refs = Vec::new();
                            if let Some(s) = item.get("pattern_id").and_then(|v| v.as_str()) {
                                refs.push(s.to_string());
                            }
                            if let Some(arr) = item.get("pattern_ids").and_then(|v| v.as_array()) {
                                for x in arr {
                                    if let Some(s) = x.as_str() {
                                        refs.push(s.to_string());
                                    }
                                }
                            }
                            Some(Escalation { level, refs })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let str_list = |key: &str| -> Vec<String> {
                p.get(key)
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let rule = PatternRule {
                pattern_id: pid.to_string(),
                name_zh: p
                    .get("name_zh")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                severity_base: p
                    .get("severity_base")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                needs_semantic: p
                    .get("needs_semantic")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                trigger_features: compile_features(p.get("trigger_features")),
                negation: compile_features(p.get("negation")),
                neutralizers: compile_features(p.get("neutralizers")),
                escalation,
                statute_anchors: str_list("statute_anchors"),
                background_anchors: str_list("background_anchors"),
            };
            pattern_map.insert(pid.to_string(), patterns.len());
            patterns.push(rule);
        }
        let hard = anchors
            .values()
            .filter(|a| a.get("eligible").and_then(|v| v.as_bool()).unwrap_or(false))
            .count();
        let statutes: BTreeSet<String> = anchors
            .values()
            .filter_map(|a| {
                a.get("statute_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();
        let coordinate = JsonValue::obj(vec![
            (
                "ruleset_version",
                JsonValue::str(
                    manifest
                        .get("ruleset_version")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                ),
            ),
            (
                "generated_on",
                JsonValue::str(
                    manifest
                        .get("generated_on")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                ),
            ),
            ("patterns", JsonValue::Int(patterns.len() as i64)),
            ("statutes", JsonValue::Int(statutes.len() as i64)),
            ("anchors", JsonValue::Int(anchors.len() as i64)),
            ("hard_anchors", JsonValue::Int(hard as i64)),
            (
                "pending_anchors",
                JsonValue::Int((anchors.len() - hard) as i64),
            ),
        ]);
        let mut feature_sources: Vec<String> = Vec::new();
        for rule in patterns.iter_mut() {
            for feat in rule.trigger_features.iter_mut() {
                feat.global_index = feature_sources.len();
                feature_sources.push(feat.pattern_src.clone());
            }
        }
        let feature_set = RegexSet::new(&feature_sources).expect("policy-review feature set");
        Library {
            manifest,
            patterns,
            pattern_map,
            anchors,
            coordinate,
            feature_set,
        }
    })
}

fn template_for(pid: &str) -> (&'static str, &'static str) {
    match pid {
        "P01" => ("你的个人信息可能被提供给第三方，接收方、用途与后续流转由对方掌握，你对信息的控制力会明显下降。", "要求逐项列明接收方名称、共享目的、信息种类与保存期限，并把共享建立在你的单独同意之上，同时提供撤回与退出渠道。"),
        "P02" => ("对方可以单方面修改规则并立即生效，你可能在不知情的情况下接受新条款。", "要求重大变更提前以显著方式通知并重新取得同意；未同意的用户有权终止使用，且不影响已有权益。"),
        "P03" => ("你的授权被设为不可撤销或永久有效，之后想收回授权会缺乏合同依据。", "要求把授权改为可随时撤回，并明确撤回后对方停止处理、删除或匿名化已收集的信息。"),
        "P04" => ("争议解决被限定在特定仲裁机构或法院，你的维权成本和地点选择可能受到限制。", "要求保留你向被告住所地或合同履行地法院起诉的权利，并明确仲裁条款不免除对方的法定责任。"),
        "P05" => ("涉及人脸、生物识别、医疗健康等敏感信息，一旦泄露对你有较高风险，处理条件应更严格。", "要求说明处理的必要性、单独同意的方式与保存期限，并提供拒绝或撤回后不影响基本服务的替代方案。"),
        "P06" => ("你的个人信息可能被传输到境外，境外接收方的保护水平与维权路径都更难确认。", "要求列明境外接收方、目的、信息种类与保护措施，并说明履行出境法定条件以及告知、单独同意的方式。"),
        "P07" => ("你的信息可能被用于算法推荐、画像或自动化决策，你可能难以知道规则并拒绝。", "要求提供关闭个性化推荐或自动化决策的便捷选项，并对重大影响决策给出说明与拒绝渠道。"),
        "P08" => ("条款涉及未成年人信息，若未取得监护人同意或未设专门规则，未成年人权益容易受损。", "要求明确未成年人专门规则、监护人同意的取得方式，并在无法确认同意时停止处理。"),
        "P09" => ("账号注销后信息仍被保留或继续使用，你可能无法真正退出并删除自己的数据。", "要求注销后及时删除或匿名化个人信息，并明确法定留存范围、期限与查询方式。"),
        "P10" => ("对方试图免除或限制自己的责任，发生信息泄露等损害时你可能难以获得赔偿。", "要求删除概括性免责表述，至少保留因故意或重大过失造成损害时的法定责任。"),
        _ => ("该条款可能影响你对个人信息的控制与救济，请结合原文核实具体范围。", "要求对方明确条款的适用条件、信息范围与你的退出渠道，并保留法定责任。"),
    }
}

// ------------------------------------------------------------------ shadow
fn is_fullwidth_preserved(c: char) -> bool {
    matches!(
        c,
        '\u{ff0c}' | '\u{ff1b}' | '\u{ff1a}' | '\u{ff01}' | '\u{ff1f}'
    )
}

fn fold_char(c: char) -> char {
    let code = c as u32;
    let ch = if (0xff01..=0xff5e).contains(&code) && !is_fullwidth_preserved(c) {
        char::from_u32(code - 0xff01 + 0x21).unwrap_or(c)
    } else {
        c
    };
    if ch.is_ascii_uppercase() {
        char::from_u32(ch as u32 + 32).unwrap_or(ch)
    } else {
        ch
    }
}

struct Shadow {
    text: String,
    /// byte offset of each shadow char start (for O(log n) byte -> shadow char index)
    starts: Vec<u32>,
    /// collapsed whitespace runs (shadow char index -> raw char range)
    events: Vec<Collapse>,
}

struct Collapse {
    shadow_idx: usize,
    raw_start: usize,
    raw_len: usize,
    extra_after: usize,
}

impl Shadow {
    fn char_at_byte(&self, byte: usize) -> usize {
        self.starts.partition_point(|&s| (s as usize) < byte)
    }
    fn raw_range(&self, shadow_idx: usize) -> (usize, usize) {
        let pos = self.events.partition_point(|e| e.shadow_idx < shadow_idx);
        if let Some(ev) = self.events.get(pos) {
            if ev.shadow_idx == shadow_idx {
                return (ev.raw_start, ev.raw_start + ev.raw_len);
            }
        }
        let extra_before = if pos > 0 {
            self.events[pos - 1].extra_after
        } else {
            0
        };
        let r = shadow_idx + extra_before;
        (r, r + 1)
    }
}

fn is_shadow_space(c: char) -> bool {
    c.is_whitespace() || matches!(c as u32, 0x1c..=0x1f)
}

fn build_shadow(raw: &str) -> Shadow {
    let mut text = String::with_capacity(raw.len());
    let mut starts: Vec<u32> = Vec::with_capacity(raw.len() / 2 + 1);
    let mut events: Vec<Collapse> = Vec::new();
    let mut it = raw.char_indices().peekable();
    let mut raw_idx = 0usize;
    while let Some((_, c)) = it.next() {
        let shadow_idx = starts.len();
        starts.push(text.len() as u32);
        if is_shadow_space(c) {
            let raw_start = raw_idx;
            let mut run_len = 1usize;
            while let Some(&(_, nc)) = it.peek() {
                if is_shadow_space(nc) {
                    it.next();
                    run_len += 1;
                } else {
                    break;
                }
            }
            text.push(' ');
            raw_idx += run_len;
            if run_len > 1 {
                events.push(Collapse {
                    shadow_idx,
                    raw_start,
                    raw_len: run_len,
                    extra_after: raw_idx - (shadow_idx + 1),
                });
            }
        } else {
            text.push(fold_char(c));
            raw_idx += 1;
        }
    }
    Shadow {
        text,
        starts,
        events,
    }
}

// ------------------------------------------------------------------ splitter
fn py_splitlines_keepends(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    while i < chars.len() {
        let (b, c) = chars[i];
        let brk = matches!(
            c,
            '\n' | '\r'
                | '\u{000b}'
                | '\u{000c}'
                | '\u{001c}'
                | '\u{001d}'
                | '\u{001e}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if brk {
            let mut end = b + c.len_utf8();
            if c == '\r' && bytes.get(end) == Some(&b'\n') {
                end += 1;
                i += 1;
            }
            out.push(&text[start..end]);
            start = end;
            i += 1;
        } else {
            i += 1;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c as u32, 0x1c..=0x1f))
}

fn py_lstrip_len(s: &str) -> usize {
    let trimmed =
        s.trim_start_matches(|c: char| c.is_whitespace() || matches!(c as u32, 0x1c..=0x1f));
    s.chars().count() - trimmed.chars().count()
}
fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(|c: char| c.is_whitespace() || matches!(c as u32, 0x1c..=0x1f))
}

#[derive(Clone)]
struct Clause {
    clause_id: String,
    char_start: usize,
    char_end: usize,
    heading_path: Vec<String>,
    kind: String,
    raw_text: String,
    compound: bool,
}

struct SplitDoc {
    document: JsonValue,
    clauses: Vec<Clause>,
}

fn heading_match(line: &str, rules: &[Regex]) -> Option<(usize, String)> {
    let stripped = py_strip(line);
    if stripped.is_empty() || stripped.chars().count() > 60 {
        return None;
    }
    let levels = [3usize, 2, 1, 1, 2];
    for (i, re) in rules.iter().enumerate() {
        if re.is_match(line) {
            return Some((levels[i], stripped.to_string()));
        }
    }
    None
}

fn split_text(text: &str) -> Result<SplitDoc, OrganError> {
    if text.trim().is_empty() {
        return Err(OrganError::value_error("输入文本为空，无法切分"));
    }
    let digest = Sha256::digest(text.as_bytes());
    let doc_sha256 = digest
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();
    let doc_fp = &doc_sha256[..12];
    let lines = py_splitlines_keepends(text);
    let heading_rules = [
        Regex::new(r"^\s*\d+\.\d+(?:\.\d+)*\s+").unwrap(),
        Regex::new(r"^\s*[（(][一二三四五六七八九十百千零〇0-9]+[）)]").unwrap(),
        Regex::new(r"^\s*第[一二三四五六七八九十百千零〇0-9]+条(?:\s|　|[:：、.．]|$)").unwrap(),
        Regex::new(r"^\s*[一二三四五六七八九十百千]+、").unwrap(),
        Regex::new(r"^\s*\d+[.、)．]\s*").unwrap(),
    ];
    let bullet_re = Regex::new(r"^\s*(?:[-*•·]|[（(]\d+[）)]|\d+[）)])\s+").unwrap();
    let appendix_re = Regex::new(r"\S\s*\|\s*\S").unwrap();
    let marks = ['。', '！', '？', '!', '?', '；', ';', '，', ','];
    let char_len = text.chars().count();
    let mut clauses: Vec<Clause> = Vec::new();
    let mut heading_stack: Vec<(usize, String)> = Vec::new();
    let mut para_start: Option<usize> = None;
    let mut para_end: usize = 0;
    let mut offset: usize = 0;

    let make_clause = |index: usize,
                       start: usize,
                       end: usize,
                       heading_path: Vec<String>,
                       kind: &str,
                       raw_text: String,
                       compound: bool|
     -> Clause {
        Clause {
            clause_id: format!("c-{}-{:04}", doc_fp, index),
            char_start: start,
            char_end: end,
            heading_path,
            kind: kind.to_string(),
            raw_text,
            compound,
        }
    };
    type MakeClause<'a> =
        dyn Fn(usize, usize, usize, Vec<String>, &str, String, bool) -> Clause + 'a;
    let text_chars: Vec<char> = text.chars().collect();
    let flush = |clauses: &mut Vec<Clause>,
                 para_start: &mut Option<usize>,
                 para_end: usize,
                 heading_stack: &[(usize, String)],
                 chars: &[char],
                 _doc_fp: &str,
                 make_clause: &MakeClause<'_>| {
        if let Some(ps) = *para_start {
            let raw: String = chars[ps..para_end].iter().collect();
            let compound = raw.contains('；') || raw.contains(';');
            let path: Vec<String> = heading_stack.iter().map(|(_, t)| t.clone()).collect();
            clauses.push(make_clause(
                clauses.len() + 1,
                ps,
                para_end,
                path,
                "paragraph",
                raw,
                compound,
            ));
            *para_start = None;
        }
    };

    for (index, line) in lines.iter().enumerate() {
        let content = line.trim_end_matches(['\r', '\n']);
        let line_start = offset;
        offset += line.chars().count();
        if py_strip(content).is_empty() {
            flush(
                &mut clauses,
                &mut para_start,
                para_end,
                &heading_stack,
                &text_chars,
                doc_fp,
                &make_clause,
            );
            continue;
        }
        let leading = py_lstrip_len(content);
        let start = line_start + leading;
        let end = line_start + py_rstrip(content).chars().count();
        let mut heading = heading_match(content, &heading_rules);
        if heading.is_none() {
            let stripped = py_strip(content);
            let next_line = lines.get(index + 1).copied().unwrap_or("");
            if !stripped.is_empty()
                && stripped.chars().count() <= 30
                && !marks.iter().any(|m| stripped.contains(*m))
                && appendix_re.find(stripped).is_none()
                && !bullet_re.is_match(stripped)
            {
                let _ = next_line;
                heading = Some((1, stripped.to_string()));
            }
        }
        if let Some((level, title)) = heading {
            flush(
                &mut clauses,
                &mut para_start,
                para_end,
                &heading_stack,
                &text_chars,
                doc_fp,
                &make_clause,
            );
            while heading_stack
                .last()
                .map(|(l, _)| *l >= level)
                .unwrap_or(false)
            {
                heading_stack.pop();
            }
            heading_stack.push((level, title));
            let path: Vec<String> = heading_stack.iter().map(|(_, t)| t.clone()).collect();
            let raw: String = text_chars[start..end].iter().collect();
            clauses.push(make_clause(
                clauses.len() + 1,
                start,
                end,
                path,
                "heading",
                raw,
                false,
            ));
            continue;
        }
        let kind = if bullet_re.is_match(content) {
            "list_item"
        } else if appendix_re.find(content).is_some() {
            "appendix_row"
        } else {
            "paragraph"
        };
        if kind != "paragraph" {
            flush(
                &mut clauses,
                &mut para_start,
                para_end,
                &heading_stack,
                &text_chars,
                doc_fp,
                &make_clause,
            );
            let path: Vec<String> = heading_stack.iter().map(|(_, t)| t.clone()).collect();
            let raw: String = text_chars[start..end].iter().collect();
            clauses.push(make_clause(
                clauses.len() + 1,
                start,
                end,
                path,
                kind,
                raw,
                false,
            ));
            continue;
        }
        if para_start.is_none() {
            para_start = Some(start);
        }
        para_end = end;
    }
    flush(
        &mut clauses,
        &mut para_start,
        para_end,
        &heading_stack,
        &text_chars,
        doc_fp,
        &make_clause,
    );
    if clauses.is_empty() {
        return Err(OrganError::value_error("未识别到任何条款，请检查输入文本"));
    }
    let document = JsonValue::obj(vec![
        ("sha256", JsonValue::str(doc_sha256)),
        ("char_count", JsonValue::Int(char_len as i64)),
        ("clause_count", JsonValue::Int(clauses.len() as i64)),
    ]);
    Ok(SplitDoc { document, clauses })
}

// ------------------------------------------------------------------ matcher
#[derive(Clone)]
struct FeatureHit {
    feature_id: String,
    matched_text: String,
    char_start: usize,
    char_end: usize,
}

struct Hit {
    clause_id: String,
    pattern_id: String,
    pattern_idx: usize,
    level: String,
    char_start: usize,
    char_end: usize,
    excerpt: String,
    explanation: String,
    suggestion: String,
    anchor_ids: Vec<String>,
    pending_anchor_ids: Vec<String>,
    background_anchor_ids: Vec<String>,
}

fn match_and_grade(
    text: &str,
    split: &SplitDoc,
    library: &Library,
) -> (Vec<Hit>, BTreeMap<String, i64>, Vec<String>, Vec<String>) {
    let text_chars: Vec<char> = text.chars().collect();
    let mut hits = Vec::new();
    let mut kinds: BTreeMap<String, i64> = BTreeMap::new();
    let mut document_patterns: BTreeSet<String> = BTreeSet::new();

    let total_features = library.feature_set.len();
    for clause in &split.clauses {
        if clause.kind == "heading" {
            continue;
        }
        *kinds.entry(clause.kind.clone()).or_insert(0) += 1;
        let shadow = build_shadow(&clause.raw_text);
        let mut feature_matched = vec![false; total_features];
        for idx in library.feature_set.matches(&shadow.text) {
            feature_matched[idx] = true;
        }
        let clause_excerpt: String = if clause.raw_text.chars().count() <= EXCERPT_MAX_CHARS {
            clause.raw_text.clone()
        } else {
            let prefix: String = clause
                .raw_text
                .chars()
                .take(EXCERPT_MAX_CHARS - 1)
                .collect();
            format!("{}…", prefix)
        };
        for (p_idx, pattern) in library.patterns.iter().enumerate() {
            let mut feature_hits: Vec<FeatureHit> = Vec::new();
            let mut seen: std::collections::HashSet<(String, usize, usize)> =
                std::collections::HashSet::new();
            for feat in &pattern.trigger_features {
                if !feature_matched[feat.global_index] {
                    continue;
                }
                for m in feat.regex.find_iter(&shadow.text) {
                    if m.start() == m.end() {
                        continue;
                    }
                    let s_start = shadow.char_at_byte(m.start());
                    let s_end = shadow.char_at_byte(m.end());
                    let (raw_start, _) = shadow.raw_range(s_start);
                    let (_, raw_end) = shadow.raw_range(s_end - 1);
                    let start = clause.char_start + raw_start;
                    let end = clause.char_start + raw_end;
                    let matched: String = text_chars[start..end].iter().collect();
                    let key = (feat.feature_id.clone(), start, end);
                    if !seen.insert(key) {
                        continue;
                    }
                    feature_hits.push(FeatureHit {
                        feature_id: feat.feature_id.clone(),
                        matched_text: matched,
                        char_start: start,
                        char_end: end,
                    });
                }
            }
            if feature_hits.is_empty() {
                continue;
            }
            if pattern
                .negation
                .iter()
                .any(|f| f.regex.is_match(&shadow.text))
                || pattern
                    .neutralizers
                    .iter()
                    .any(|f| f.regex.is_match(&shadow.text))
            {
                continue;
            }
            feature_hits.sort_by(|a, b| {
                (a.char_start, a.char_end, a.feature_id.as_str()).cmp(&(
                    b.char_start,
                    b.char_end,
                    b.feature_id.as_str(),
                ))
            });
            let mut anchor_ids = Vec::new();
            let mut pending = Vec::new();
            let mut background = Vec::new();
            for aid in &pattern.statute_anchors {
                let eligible = library
                    .anchors
                    .get(aid)
                    .and_then(|a| a.get("eligible"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if eligible {
                    anchor_ids.push(aid.clone());
                } else {
                    pending.push(aid.clone());
                }
            }
            for aid in &pattern.background_anchors {
                if aid.starts_with(BACKGROUND_PREFIX) {
                    background.push(aid.clone());
                }
            }
            let hard_anchor_ids: Vec<String> = anchor_ids
                .iter()
                .filter(|id| !id.starts_with(BACKGROUND_PREFIX))
                .cloned()
                .collect();
            document_patterns.insert(pattern.pattern_id.clone());
            let level = pattern.severity_base.clone();
            let (explanation, suggestion) = template_for(&pattern.pattern_id);
            let excerpt: String = clause_excerpt.clone();
            hits.push(Hit {
                clause_id: clause.clause_id.clone(),
                pattern_id: pattern.pattern_id.clone(),
                pattern_idx: p_idx,
                level,
                char_start: clause.char_start,
                char_end: clause.char_end,
                excerpt,
                explanation: explanation.to_string(),
                suggestion: suggestion.to_string(),
                anchor_ids: hard_anchor_ids,
                pending_anchor_ids: pending,
                background_anchor_ids: background,
            });
        }
    }
    for hit in &mut hits {
        let pattern = &library.patterns[hit.pattern_idx];
        for esc in &pattern.escalation {
            if esc.refs.iter().all(|r| document_patterns.contains(r))
                && rank(&esc.level) < rank(&hit.level)
            {
                hit.level = esc.level.clone();
            }
        }
        if hit.level == "high" && hit.anchor_ids.is_empty() {
            hit.level = "medium".to_string();
        }
    }
    hits.sort_by(|a, b| {
        (
            rank(&a.level),
            a.char_start,
            a.clause_id.as_str(),
            a.pattern_id.as_str(),
        )
            .cmp(&(
                rank(&b.level),
                b.char_start,
                b.clause_id.as_str(),
                b.pattern_id.as_str(),
            ))
    });

    let mut pending_all: Vec<String> = Vec::new();
    let mut background_all: Vec<String> = Vec::new();
    for hit in &hits {
        for id in &hit.pending_anchor_ids {
            if !pending_all.contains(id) {
                pending_all.push(id.clone());
            }
        }
        for id in &hit.background_anchor_ids {
            if !background_all.contains(id) {
                background_all.push(id.clone());
            }
        }
    }
    (hits, kinds, pending_all, background_all)
}

fn require_basis_version(basis: &Basis) -> Result<(), OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据条文包生成日 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    Ok(())
}

fn anchor_of<'a>(
    basis: &'a Basis,
    clause_id: &str,
) -> Result<&'a clauseproof_core::Clause, OrganError> {
    if basis.clause(clause_id).is_none() {
        return Err(OrganError::contract_error(format!(
            "条文库缺少本器官的必要条款：{}",
            clause_id
        )));
    }
    basis.anchor(clause_id)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    require_basis_version(basis)?;
    if subject.as_object().is_none() {
        return Err(OrganError::value_error("输入必须是 JSON 对象"));
    }
    let mut unknown: Vec<&str> = Vec::new();
    for (k, _) in subject.as_object().expect("object") {
        if !matches!(k.as_str(), "case_id" | "text" | "note") {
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
    let case_id = subject
        .get("case_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if py_strip(case_id).is_empty() {
        return Err(OrganError::value_error(
            "输入缺少 case_id（一次判定运行的稳定标识）",
        ));
    }
    let text = match subject.get("text") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => {
            return Err(OrganError::value_error(
                "输入缺少 text（隐私政策/用户协议全文）",
            ))
        }
    };
    if text.trim().is_empty() {
        return Err(OrganError::value_error("text 为空，无法切分"));
    }
    let library = load_library();
    let split = split_text(text)?;
    let (hits, _kinds, pending_all, background_all) = match_and_grade(text, &split, library);
    let mut kinds: BTreeMap<String, i64> = BTreeMap::new();
    for clause in &split.clauses {
        *kinds.entry(clause.kind.clone()).or_insert(0) += 1;
    }

    let mut findings: Vec<Finding> = Vec::new();
    let mut levels = [0i64; 3];
    for hit in &hits {
        let ri = rank(&hit.level);
        if ri < 3 {
            levels[ri] += 1;
        }
    }

    findings.push(
        Finding::new(
            "policy.rules",
            PASS,
            format!(
                "规则库 {}：{} 类模式 / {} 部依据 / {} 条锚点（硬锚点 {} / 待核 {}）；生成日 {}",
                library
                    .coordinate
                    .get("ruleset_version")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
                library
                    .coordinate
                    .get("patterns")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                library
                    .coordinate
                    .get("statutes")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                library
                    .coordinate
                    .get("anchors")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                library
                    .coordinate
                    .get("hard_anchors")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                library
                    .coordinate
                    .get("pending_anchors")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                library
                    .coordinate
                    .get("generated_on")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
            Some(anchor_of(basis, CLAUSE_RULES)?),
        )
        .evidence_entries(
            library
                .coordinate
                .as_object()
                .expect("coordinate object")
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
    );

    let kinds_text = kinds
        .iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("、");
    let mut split_evidence = vec![
        (
            "sha256".to_string(),
            split
                .document
                .get("sha256")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "char_count".to_string(),
            split
                .document
                .get("char_count")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "clause_count".to_string(),
            split
                .document
                .get("clause_count")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "kinds".to_string(),
            JsonValue::obj_owned(
                kinds
                    .iter()
                    .map(|(k, v)| (k.clone(), JsonValue::Int(*v)))
                    .collect(),
            ),
        ),
    ];
    let _ = &mut split_evidence;
    findings.push(
        Finding::new(
            "policy.split",
            PASS,
            format!(
                "条款切分：{} 条（字符 {}；{}）",
                split
                    .document
                    .get("clause_count")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                split
                    .document
                    .get("char_count")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                kinds_text
            ),
            Some(anchor_of(basis, CLAUSE_SPLIT)?),
        )
        .evidence_entries(split_evidence),
    );

    for hit in &hits {
        let pid = library
            .pattern_map
            .get(&hit.pattern_id)
            .map(|i| library.patterns[*i].name_zh.as_str())
            .unwrap_or(hit.pattern_id.as_str());
        let anchor_id =
            hit.anchor_ids
                .first()
                .map(|s| s.as_str())
                .unwrap_or(if hit.level == "notice" {
                    CLAUSE_NOTICE
                } else {
                    CLAUSE_GRADING
                });
        let mut ev: Vec<(String, JsonValue)> = vec![
            (
                "clause_id".to_string(),
                JsonValue::str(hit.clause_id.clone()),
            ),
            (
                "pattern_id".to_string(),
                JsonValue::str(hit.pattern_id.clone()),
            ),
            ("level".to_string(), JsonValue::str(hit.level.clone())),
            (
                "char_start".to_string(),
                JsonValue::Int(hit.char_start as i64),
            ),
            ("char_end".to_string(), JsonValue::Int(hit.char_end as i64)),
            ("excerpt".to_string(), JsonValue::str(hit.excerpt.clone())),
            (
                "explanation".to_string(),
                JsonValue::str(hit.explanation.clone()),
            ),
            (
                "suggestion".to_string(),
                JsonValue::str(hit.suggestion.clone()),
            ),
            (
                "anchor_ids".to_string(),
                JsonValue::Array(
                    hit.anchor_ids
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
        ];
        let _ = &mut ev;
        findings.push(
            Finding::new(
                format!("policy.finding:{}:{}", hit.clause_id, hit.pattern_id),
                if hit.level == "high" { FAIL } else { PASS },
                format!(
                    "{}级发现：{}——{}（原文 {}-{}）",
                    level_label(&hit.level),
                    pid,
                    hit.excerpt,
                    hit.char_start,
                    hit.char_end
                ),
                Some(anchor_of(basis, anchor_id)?),
            )
            .evidence_entries(ev),
        );
    }
    for id in &pending_all {
        findings.push(
            Finding::new(
                format!("policy.anchor.pending:{}", id),
                NOT_APPLICABLE,
                format!("锚点待核对（未参与分级）：{}", id),
                None,
            )
            .evidence("anchor_id", JsonValue::str(id.clone()))
            .evidence("status", JsonValue::str("pending")),
        );
    }
    for id in &background_all {
        findings.push(
            Finding::new(
                format!("policy.anchor.background:{}", id),
                NOT_APPLICABLE,
                format!("背景引用（CIVIL-* 不参与分级、不进 anchor_ids）：{}", id),
                None,
            )
            .evidence("anchor_id", JsonValue::str(id.clone()))
            .evidence("strength", JsonValue::str("background")),
        );
    }
    let total = levels.iter().sum::<i64>();
    let mut message = format!(
        "三级发现：高 {} / 中 {} / 提示 {}（共 {} 条；切分 {} 条条款）",
        levels[0],
        levels[1],
        levels[2],
        total,
        split
            .document
            .get("clause_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
    );
    let verdict = if levels[0] > 0 {
        message.push_str("；存在高级发现（阻断）");
        FAIL
    } else {
        message.push_str("；无高级发现");
        PASS
    };
    findings.push(
        Finding::new(
            "policy.summary",
            verdict,
            message,
            Some(anchor_of(basis, CLAUSE_SUMMARY)?),
        )
        .evidence("high", JsonValue::Int(levels[0]))
        .evidence("medium", JsonValue::Int(levels[1]))
        .evidence("notice", JsonValue::Int(levels[2]))
        .evidence("total", JsonValue::Int(total)),
    );
    to_records(findings)
}
