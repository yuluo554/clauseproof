//! Organ `extreme-terms` — 1:1 port of legacy `src/clauseproof/packs/extreme-terms/`.
//!
//! Wordlist gating + Aho-Corasick leftmost-longest non-overlapping scan.
//! Uses a single-pass byte automaton over normalized text (byte-exact
//! equivalent of the legacy char trie, with char-index context mapping).

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::is_int;
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, JsonValue};
use organ_core::ledger::Record;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const VERSION: &str = "2026-10-15";
const CONTEXT_WINDOW: usize = 10;
const CLAUSE_WORDLIST: &str = "contract:wordlist";
const WORDLIST_FILES: &[&str] = &["absolute-terms", "health-food", "industry", "medical"];

#[derive(Clone)]
struct WordEntry {
    word: String,
    category: String,
    risk: String,
    suggestion: String,
    clause_id: String,
    basis: String,
}

fn all_words() -> &'static Vec<WordEntry> {
    static WORDS: OnceLock<Vec<WordEntry>> = OnceLock::new();
    WORDS.get_or_init(|| {
        let doc = data::json_static("extreme-terms", "wordlists.json");
        let lists = doc
            .get("wordlists")
            .and_then(|v| v.as_object())
            .expect("wordlists");
        let mut out = Vec::new();
        for name in WORDLIST_FILES {
            let list = lists
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v)
                .expect("wordlist");
            let entries = list
                .get("entries")
                .and_then(|v| v.as_array())
                .expect("entries");
            for e in entries {
                let anchor = e.get("anchor").expect("anchor");
                let doc = anchor.get("doc").and_then(|v| v.as_str()).unwrap_or("");
                let clause = anchor.get("clause").and_then(|v| v.as_str()).unwrap_or("");
                out.push(WordEntry {
                    word: e
                        .get("word")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    category: e
                        .get("category")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    risk: e
                        .get("risk")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    suggestion: e
                        .get("suggestion")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    clause_id: format!("{}:{}", doc, clause),
                    basis: anchor
                        .get("basis")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        out
    })
}

fn require_basis_version(basis: &Basis) -> Result<(), OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据词表坐标 {} 核对，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    Ok(())
}

fn load_entries(basis: &Basis) -> (Vec<WordEntry>, Vec<(String, String)>) {
    let mut active = Vec::new();
    let mut inactive = Vec::new();
    for entry in all_words() {
        let clause = match basis.clause(&entry.clause_id) {
            Some(c) => c,
            None => {
                inactive.push((
                    entry.word.clone(),
                    format!("锚点条款不在条文库（{}）", entry.clause_id),
                ));
                continue;
            }
        };
        if entry.basis != "literal" && entry.basis != "variant" {
            inactive.push((
                entry.word.clone(),
                format!("锚点依据类型未登记（{}）", py_repr_str(&entry.basis)),
            ));
            continue;
        }
        if entry.basis == "literal" && !clause.text.contains(&entry.word) {
            inactive.push((
                entry.word.clone(),
                format!("literal 词面未见于条款原文（{}）", entry.clause_id),
            ));
            continue;
        }
        active.push(entry.clone());
    }
    (active, inactive)
}

struct Auto {
    ac: AhoCorasick,
    slot_map: Vec<usize>,
}

fn automaton(active: &[WordEntry]) -> std::sync::Arc<Auto> {
    static CACHE: OnceLock<std::sync::Mutex<BTreeMap<String, std::sync::Arc<Auto>>>> =
        OnceLock::new();
    let mut key = String::new();
    for e in active {
        key.push_str(&e.word);
        key.push('\u{1f}');
        key.push_str(&e.category);
        key.push('\u{1e}');
    }
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let patterns: Vec<&str> = active.iter().map(|e| e.word.as_str()).collect();
    let ac = AhoCorasickBuilder::new()
        .match_kind(MatchKind::LeftmostLongest)
        .build(patterns)
        .expect("extreme-terms automaton");
    let mut map = Vec::with_capacity(active.len());
    let mut slot: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (i, e) in active.iter().enumerate() {
        let key = (e.word.as_str(), e.category.as_str());
        let idx = *slot.entry(key).or_insert(i);
        map.push(idx);
    }
    let auto = std::sync::Arc::new(Auto { ac, slot_map: map });
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, auto.clone());
    }
    auto
}

#[derive(Clone)]
struct Hit {
    word: String,
    category: String,
    risk: String,
    line: usize,
    col: usize,
    context: String,
    suggestion: String,
}

/// byte offset for each char index of `line` (plus final length).
fn char_prefix(line: &str) -> Vec<usize> {
    let mut v = Vec::with_capacity(line.chars().count() + 1);
    for (b, _) in line.char_indices() {
        v.push(b);
    }
    v.push(line.len());
    v
}

fn make_hit(
    entry: &WordEntry,
    line: &str,
    col0: usize,
    line_no: usize,
    window: usize,
    char_index: &[usize],
) -> Hit {
    let chars = char_index.len() - 1;
    let start = col0.saturating_sub(window);
    let wchars = entry.word.chars().count();
    let end = chars.min(col0 + wchars + window);
    Hit {
        word: entry.word.clone(),
        category: entry.category.clone(),
        risk: entry.risk.clone(),
        line: line_no,
        col: col0 + 1,
        context: line[char_index[start]..char_index[end]].to_string(),
        suggestion: entry.suggestion.clone(),
    }
}

fn scan_text(text: &str, active: &[WordEntry], window: usize) -> Vec<Hit> {
    let auto = automaton(active);
    let ac = &auto.ac;
    let slot_map = &auto.slot_map;
    let mut hits = Vec::new();
    for (line_idx, line) in text.split('\n').enumerate() {
        let line_no = line_idx + 1;
        if line.is_empty() {
            continue;
        }
        let mut char_index: Option<Vec<usize>> = None;
        let mut seen: Vec<(String, String)> = Vec::new();
        let mut cursor = 0usize;
        for m in ac.find_iter(line.as_bytes()) {
            if m.start() < cursor {
                continue;
            }
            let col0 = line[..m.start()].chars().count();
            let base = slot_map[m.pattern().as_usize()];
            let entry = &active[base];
            let word_len = entry.word.len();
            if char_index.is_none() {
                char_index = Some(char_prefix(line));
            }
            let ci = char_index.as_ref().unwrap();
            for cand in &active[base..] {
                if cand.word != entry.word {
                    break;
                }
                let key = (cand.word.clone(), cand.category.clone());
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                hits.push(make_hit(cand, line, col0, line_no, window, ci));
            }
            cursor = m.start() + word_len;
        }
    }
    hits.sort_by(|a, b| {
        (a.line, a.col, a.category.as_str(), a.word.as_str()).cmp(&(
            b.line,
            b.col,
            b.category.as_str(),
            b.word.as_str(),
        ))
    });
    hits
}

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(OrganError::value_error(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    let text = match subject.get("text") {
        None => return Err(OrganError::value_error("缺少 text（待扫描文案）")),
        Some(t) => t,
    };
    if !matches!(text, JsonValue::Str(_)) {
        return Err(OrganError::value_error("text 必须是字符串"));
    }
    if let Some(w) = subject.get("context_window") {
        if !w.is_null() && (!is_int(w) || w.as_i64().unwrap_or(-1) < 0) {
            return Err(OrganError::value_error("context_window 必须为非负整数"));
        }
    }
    Ok(())
}

fn normalize_text(raw: &str) -> String {
    let s = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s.to_string()
    }
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    require_basis_version(basis)?;
    validate_subject(subject)?;
    let (active, inactive) = load_entries(basis);

    let raw_text = subject.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let text = normalize_text(raw_text);
    let window = subject
        .get("context_window")
        .and_then(|v| v.as_i64())
        .map(|v| v as usize)
        .unwrap_or(CONTEXT_WINDOW);

    let hits = scan_text(&text, &active, window);

    let mut clause_by_term: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for entry in &active {
        clause_by_term.insert(
            (entry.word.as_str(), entry.category.as_str()),
            entry.clause_id.as_str(),
        );
    }

    let mut findings: Vec<Finding> = Vec::new();
    for hit in &hits {
        let clause_id = clause_by_term
            .get(&(hit.word.as_str(), hit.category.as_str()))
            .copied()
            .unwrap_or("");
        let anchor: &Clause = basis.anchor(clause_id)?;
        let rule_id = format!(
            "term:{}:{}:L{}C{}",
            hit.category, hit.word, hit.line, hit.col
        );
        let message = format!(
            "命中极限/违禁用语「{}」（类别 {}，风险 {}；上下文：{}）——{}",
            hit.word, hit.category, hit.risk, hit.context, hit.suggestion
        );
        findings.push(
            Finding::new(rule_id, FAIL, message, Some(anchor))
                .evidence("word", JsonValue::str(hit.word.clone()))
                .evidence("category", JsonValue::str(hit.category.clone()))
                .evidence("risk", JsonValue::str(hit.risk.clone()))
                .evidence("line", JsonValue::Int(hit.line as i64))
                .evidence("col", JsonValue::Int(hit.col as i64))
                .evidence("context", JsonValue::str(hit.context.clone()))
                .evidence("suggestion", JsonValue::str(hit.suggestion.clone())),
        );
    }
    for (word, reason) in &inactive {
        findings.push(
            Finding::new(
                format!("term.inactive:{}", word),
                NOT_APPLICABLE,
                format!(
                    "词条「{}」未生效（{}）——不进扫描路径，也不静默放宽",
                    word, reason
                ),
                None,
            )
            .evidence("word", JsonValue::str(word.clone()))
            .evidence("reason", JsonValue::str(reason.clone()))
            .evidence("status", JsonValue::str("inactive")),
        );
    }

    let mut risks: Vec<(String, i64)> = Vec::new();
    for hit in &hits {
        if let Some((_, n)) = risks.iter_mut().find(|(k, _)| k == &hit.risk) {
            *n += 1;
        } else {
            risks.push((hit.risk.clone(), 1));
        }
    }
    let mut sorted_risks = risks.clone();
    sorted_risks.sort_by(|a, b| a.0.cmp(&b.0));
    let risk_counts = JsonValue::obj_owned(
        risks
            .iter()
            .map(|(k, v)| (k.clone(), JsonValue::Int(*v)))
            .collect(),
    );
    let risk_text = sorted_risks
        .iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("、");
    let message = if !hits.is_empty() {
        format!(
            "命中 {} 条（生效词条 {} 条；风险分布 {}）",
            hits.len(),
            active.len(),
            risk_text
        )
    } else {
        format!(
            "未命中（生效词条 {} 条；未生效 {} 条）",
            active.len(),
            inactive.len()
        )
    };
    let anchor = basis.anchor(CLAUSE_WORDLIST)?;
    findings.push(
        Finding::new(
            "scan.result",
            if hits.is_empty() { PASS } else { FAIL },
            message,
            Some(anchor),
        )
        .evidence("hits", JsonValue::Int(hits.len() as i64))
        .evidence("active", JsonValue::Int(active.len() as i64))
        .evidence("inactive", JsonValue::Int(inactive.len() as i64))
        .evidence("risk_counts", risk_counts),
    );
    to_records(findings)
}
