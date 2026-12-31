//! R2 decision: per-coordinate organ runs, contract decision assembly (port of r2/decision.py).

use crate::canon::{
    artifact_sha256, content_sha256, facts_sha256, is_amount_string, is_safe_id, is_safe_id_str,
    money_delta,
};
use crate::domains::{resolve_adapter, shared_pack_id, Domain};
use crate::matter::{open_blocking_pending, safe_path, write_json, SUPPORTED_PACK};
use crate::schema::validate_document;
use crate::{r2_contract, r2_input};
use clauseproof_core::basis::Basis;
use clauseproof_core::packs::Registry;
use organ_core::exit::OrganError;
use organ_core::json::{py_str, JsonValue};
use organ_core::ledger::Record;
use std::path::PathBuf;

pub const PRODUCT: &str = "clauseproof";
pub const EXIT_OK: i32 = 0;
pub const EXIT_BLOCKED: i32 = 1;
pub const PASS: &str = "pass";
pub const FAIL: &str = "fail";
pub const NOT_APPLICABLE: &str = "not_applicable";

pub struct Report {
    pub findings: Vec<Record>,
}

fn registry() -> Registry {
    clauseproof_organs::registry::load()
}

pub fn load_basis(path: Option<&str>, pack_id: Option<&str>) -> Result<Basis, OrganError> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Err(r2_input("缺少 --basis（条文库路径必须显式给出）"));
    };
    let basis = match Basis::from_json(path) {
        Ok(b) => b,
        Err(e) => return Err(r2_input(format!("条文库不合法：{}", e.message))),
    };
    let adapter = match pack_id {
        Some(pid) if !pid.is_empty() => {
            crate::domains::get_domain(Some(&JsonValue::str(pid.to_string())))?
        }
        _ => crate::domains::get_domain(Some(&JsonValue::str(SUPPORTED_PACK.to_string())))?,
    };
    let snapshot = adapter.basis_version();
    if basis.version() != snapshot {
        return Err(r2_contract(format!(
            "条文库版本 {} 与规则包快照 {} 不符",
            crate::canon::py_repr_quote(basis.version()),
            crate::canon::py_repr_quote(snapshot)
        )));
    }
    adapter.check_basis(&basis)?;
    Ok(basis)
}

pub fn run_coordinate(
    matter: &JsonValue,
    basis: &Basis,
    coordinate: &JsonValue,
    adapter: Domain,
) -> Result<Report, OrganError> {
    let facts = matter
        .get("facts")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let subject = adapter.build_subject(&facts, coordinate);
    let reg = registry();
    let pack = reg.get(adapter.organ())?;
    let mut findings = (pack.evaluate)(&subject, basis)?;
    findings.sort_by(organ_core::ledger::sort_clauseproof);
    Ok(Report { findings })
}

pub fn run_coordinates(
    matter: &JsonValue,
    basis: &Basis,
) -> Result<(Domain, Vec<Report>), OrganError> {
    let adapter = resolve_adapter(matter)?;
    let facts = matter
        .get("facts")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    adapter.require_fact_values(&facts)?;
    let coords = matter
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    adapter.verify_identities(&coords)?;
    adapter.assert_same_facts(&facts, &coords)?;
    adapter.check_basis(basis)?;
    let mut reports = Vec::new();
    for coordinate in &coords {
        reports.push(run_coordinate(matter, basis, coordinate, adapter)?);
    }
    Ok((adapter, reports))
}

pub fn report_verdict(findings: &[Record]) -> String {
    let verdicts: Vec<&str> = findings.iter().map(|f| f.verdict.as_str()).collect();
    if verdicts.contains(&FAIL) {
        return FAIL.to_string();
    }
    if verdicts.is_empty() {
        return NOT_APPLICABLE.to_string();
    }
    if verdicts.iter().all(|v| *v == NOT_APPLICABLE) {
        return NOT_APPLICABLE.to_string();
    }
    PASS.to_string()
}

fn summary(findings: &[Record], masked: bool) -> JsonValue {
    let total = findings.len() as i64;
    if masked {
        return JsonValue::obj(vec![
            ("record_count", JsonValue::Int(total)),
            ("pass_count", JsonValue::Int(0)),
            ("fail_count", JsonValue::Int(0)),
            ("not_applicable_count", JsonValue::Int(0)),
            ("blocked_count", JsonValue::Int(total)),
        ]);
    }
    let pass_count = findings.iter().filter(|f| f.verdict == PASS).count() as i64;
    let fail_count = findings.iter().filter(|f| f.verdict == FAIL).count() as i64;
    let na_count = findings
        .iter()
        .filter(|f| f.verdict == NOT_APPLICABLE)
        .count() as i64;
    JsonValue::obj(vec![
        ("record_count", JsonValue::Int(total)),
        ("pass_count", JsonValue::Int(pass_count)),
        ("fail_count", JsonValue::Int(fail_count)),
        ("not_applicable_count", JsonValue::Int(na_count)),
        ("blocked_count", JsonValue::Int(0)),
    ])
}

fn applicability(matter: &JsonValue, adapter: Domain) -> JsonValue {
    adapter.applicability(matter)
}

pub fn decide(matter: &JsonValue, basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    let (_adapter, reports) = run_coordinates(matter, basis)?;
    let blocking = open_blocking_pending(matter);
    let masked = !blocking.is_empty();
    let coords = matter
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut results: Vec<JsonValue> = Vec::new();
    for (index, (coordinate, report)) in coords.iter().zip(reports.iter()).enumerate() {
        let summ = summary(&report.findings, masked);
        let verdict = if masked {
            "blocked".to_string()
        } else {
            report_verdict(&report.findings)
        };
        results.push(JsonValue::obj(vec![
            ("coordinate_index", JsonValue::Int(index as i64)),
            (
                "coordinate_role",
                JsonValue::str(if index == 0 { "primary" } else { "contrast" }),
            ),
            (
                "year",
                coordinate.get("year").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "region",
                coordinate.get("region").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "record_count",
                summ.get("record_count")
                    .cloned()
                    .unwrap_or(JsonValue::Int(0)),
            ),
            ("summary", summ),
            ("verdict", JsonValue::str(verdict)),
        ]));
    }
    let overall: String = if masked {
        "blocked".to_string()
    } else if results
        .iter()
        .any(|r| r.get("verdict").and_then(|v| v.as_str()) == Some(FAIL))
    {
        FAIL.to_string()
    } else if results
        .iter()
        .any(|r| r.get("verdict").and_then(|v| v.as_str()) == Some("blocked"))
    {
        "blocked".to_string()
    } else if !results.is_empty()
        && results
            .iter()
            .all(|r| r.get("verdict").and_then(|v| v.as_str()) == Some(NOT_APPLICABLE))
    {
        NOT_APPLICABLE.to_string()
    } else {
        PASS.to_string()
    };
    let stale = matter
        .get("stale")
        .and_then(|s| s.get("is_stale"))
        .is_some_and(|v| v.truthy());
    let exit_code = if masked || overall == FAIL || stale {
        EXIT_BLOCKED
    } else {
        EXIT_OK
    };
    let payload = JsonValue::obj(vec![
        ("schema_version", JsonValue::str("r2.0")),
        ("command", JsonValue::str("matter decide")),
        (
            "matter_id",
            matter.get("matter_id").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "matter_sha256",
            matter
                .get("content_sha256")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "event",
            matter.get("event").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "status",
            JsonValue::str(if masked { "blocked" } else { "staged" }),
        ),
        ("coordinates", JsonValue::Array(coords.clone())),
        (
            "applicability",
            applicability(
                matter,
                crate::domains::get_domain(Some(&JsonValue::str(SUPPORTED_PACK.to_string())))?,
            ),
        ),
        ("results", JsonValue::Array(results)),
        ("verdict", JsonValue::str(overall)),
        ("stale", JsonValue::Bool(stale)),
        ("exit_code", JsonValue::Int(exit_code as i64)),
    ]);
    Ok((payload, exit_code))
}

fn basis_ref(finding: &Record) -> Result<JsonValue, OrganError> {
    let Some(fields) = &finding.basis_ref else {
        return Err(r2_contract(format!(
            "器官记录 {} 缺少条款锚点，不能组装判定书",
            finding.id
        )));
    };
    let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let clause_id = py_str(get("clause_id").unwrap_or(&JsonValue::Null));
    let path = py_str(get("path").unwrap_or(&JsonValue::Null));
    let version = py_str(get("version").unwrap_or(&JsonValue::Null));
    let mut pairs: Vec<(String, JsonValue)> = vec![
        ("clause_id".to_string(), JsonValue::str(clause_id)),
        ("path".to_string(), JsonValue::str(path)),
        ("version".to_string(), JsonValue::str(version)),
        ("status".to_string(), JsonValue::str("verified")),
    ];
    if let Some(q) = get("quote") {
        if q.truthy() {
            pairs.push(("quote".to_string(), q.clone()));
        }
    }
    Ok(JsonValue::Object(pairs))
}

pub fn unique_keys_public(findings: &[Record], adapter: Domain) -> Vec<String> {
    unique_keys(findings, adapter)
}

fn unique_keys(findings: &[Record], adapter: Domain) -> Vec<String> {
    let mut keys: Vec<String> = vec![String::new(); findings.len()];
    let mut seen: Vec<(String, usize)> = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        let base = adapter.record_key(&finding.key);
        let mut key = base.clone();
        let mut number = seen
            .iter()
            .find(|(k, _)| k == &base)
            .map(|(_, idx)| *idx)
            .unwrap_or(0);
        while seen.iter().any(|(k, _)| k == &key) {
            number += 1;
            key = format!("{}-{}", base, number);
        }
        seen.push((key.clone(), index));
        keys[index] = key;
    }
    keys
}

fn build_records(
    report: &Report,
    masked: bool,
    adapter: Domain,
) -> Result<Vec<JsonValue>, OrganError> {
    let keys = unique_keys(&report.findings, adapter);
    let mut records: Vec<JsonValue> = Vec::new();
    for (index, finding) in report.findings.iter().enumerate() {
        let bref = basis_ref(finding)?;
        if masked {
            records.push(JsonValue::obj(vec![
                ("record_key", JsonValue::str(keys[index].clone())),
                ("organ_record_id", JsonValue::str(finding.id.clone())),
                ("verdict", JsonValue::str("blocked")),
                (
                    "message",
                    JsonValue::str(
                        "因 open blocking pending，判定未出确定结论（只保留记录身份与条款锚点）",
                    ),
                ),
                ("basis_ref", bref),
                (
                    "calculation",
                    JsonValue::obj(vec![
                        ("formula", JsonValue::str("不计算")),
                        (
                            "substitution",
                            JsonValue::str("阻断 pending：未执行金额比较"),
                        ),
                        ("result", JsonValue::str("未出确定结论")),
                        ("rounding", JsonValue::str("none")),
                    ]),
                ),
            ]));
            continue;
        }
        let amount = adapter.record_amount(&finding.key, &finding.evidence);
        let message = if finding.message.is_empty() {
            "见器官记录".to_string()
        } else {
            finding.message.clone()
        };
        let calc = adapter.calculation(
            &finding.key,
            &finding.message,
            &finding.evidence,
            amount.as_deref(),
        );
        let mut pairs: Vec<(String, JsonValue)> = vec![
            (
                "record_key".to_string(),
                JsonValue::str(keys[index].clone()),
            ),
            (
                "organ_record_id".to_string(),
                JsonValue::str(finding.id.clone()),
            ),
            (
                "verdict".to_string(),
                JsonValue::str(finding.verdict.clone()),
            ),
            ("message".to_string(), JsonValue::str(message)),
            ("basis_ref".to_string(), bref),
            ("calculation".to_string(), calc),
        ];
        if let Some(a) = &amount {
            pairs.push(("amount".to_string(), JsonValue::str(a.clone())));
        }
        pairs.push((
            "evidence".to_string(),
            JsonValue::Object(finding.evidence.clone()),
        ));
        records.push(JsonValue::Object(pairs));
    }
    Ok(records)
}

fn build_result(
    report: &Report,
    coordinate: &JsonValue,
    index: usize,
    digest: &str,
    masked: bool,
    adapter: Domain,
) -> Result<JsonValue, OrganError> {
    let records = build_records(report, masked, adapter)?;
    if records.is_empty() {
        return Err(r2_contract("器官未产出任何记录，不能组装判定书"));
    }
    let verdict = if masked {
        "blocked".to_string()
    } else {
        report_verdict(&report.findings)
    };
    Ok(JsonValue::obj(vec![
        ("coordinate_index", JsonValue::Int(index as i64)),
        (
            "coordinate_role",
            JsonValue::str(if index == 0 { "primary" } else { "contrast" }),
        ),
        (
            "ruleset",
            coordinate
                .get("ruleset")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        ("facts_sha256", JsonValue::str(digest)),
        ("verdict", JsonValue::str(verdict)),
        ("records", JsonValue::Array(records)),
        ("summary", summary(&report.findings, masked)),
    ]))
}

fn difference_side(record: &JsonValue) -> JsonValue {
    let mut pairs: Vec<(String, JsonValue)> = vec![(
        "verdict".to_string(),
        record.get("verdict").cloned().unwrap_or(JsonValue::Null),
    )];
    if let Some(a) = record.get("amount") {
        if !a.is_null() {
            pairs.push(("amount".to_string(), a.clone()));
        }
    }
    JsonValue::Object(pairs)
}

fn build_differences(
    primary: &JsonValue,
    contrast: &JsonValue,
    masked: bool,
    adapter: Domain,
    coordinates: &[JsonValue],
    basis: Option<&Basis>,
) -> Result<Vec<JsonValue>, OrganError> {
    let primary_records = primary
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let contrast_records = contrast
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let left_keys: Vec<String> = primary_records
        .iter()
        .map(|r| {
            r.get("record_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let right_keys: Vec<String> = contrast_records
        .iter()
        .map(|r| {
            r.get("record_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    if left_keys != right_keys {
        return Err(r2_contract("主/对照记录无法按 record_key 对齐"));
    }
    let mut differences: Vec<JsonValue> = Vec::new();
    for (index, key) in left_keys.iter().enumerate() {
        let left = &primary_records[index];
        let right = &contrast_records[index];
        let (classification, cause_kind, explanation) = adapter.classify(left, right, masked);
        let basis_at = |idx: usize| -> Result<JsonValue, OrganError> {
            let coordinate = coordinates
                .get(idx)
                .cloned()
                .unwrap_or_else(|| JsonValue::Object(vec![]));
            let b = basis.ok_or_else(|| r2_contract("差异依据缺失：缺少条文库"))?;
            adapter.difference_basis(if idx == 0 { left } else { right }, &coordinate, b)
        };
        let pb = basis_at(0)?;
        let cb = basis_at(1)?;
        let mut diff_pairs: Vec<(String, JsonValue)> = vec![
            (
                "difference_id".to_string(),
                JsonValue::str(format!("DIFF-{:03}", index + 1)),
            ),
            ("record_key".to_string(), JsonValue::str(key.clone())),
            ("classification".to_string(), JsonValue::str(classification)),
            ("primary".to_string(), difference_side(left)),
            ("contrast".to_string(), difference_side(right)),
            (
                "cause".to_string(),
                JsonValue::obj(vec![
                    ("kind", JsonValue::str(cause_kind)),
                    ("explanation", JsonValue::str(explanation)),
                    ("primary_basis", pb),
                    ("contrast_basis", cb),
                ]),
            ),
        ];
        let delta = money_delta(left.get("amount"), right.get("amount"));
        if let Some(d) = delta {
            diff_pairs.push(("delta".to_string(), JsonValue::str(d)));
        }
        differences.push(JsonValue::Object(diff_pairs));
    }
    Ok(differences)
}

fn decision_id(matter_id: &str) -> Result<String, OrganError> {
    let suffix = "-D1";
    let max = 64 - suffix.len();
    let base: String = matter_id.chars().take(max).collect();
    let candidate = format!("{}{}", base, suffix);
    if !is_safe_id_str(&candidate) {
        return Err(r2_contract("decision_id 不能由 matter_id 派生为 safeId"));
    }
    Ok(candidate)
}

fn seal(decision: &mut JsonValue) -> Result<(), OrganError> {
    let art = artifact_sha256(decision);
    if let Some(integrity) = decision.get("integrity").cloned() {
        let mut integ = integrity;
        integ.set("artifact_sha256", JsonValue::str(art));
        decision.set("integrity", integ);
    }
    let c = content_sha256(decision);
    decision.set("content_sha256", JsonValue::str(c));
    Ok(())
}

pub fn build_decision(
    matter: &JsonValue,
    reports: &[Report],
    basis: Option<&Basis>,
) -> Result<JsonValue, OrganError> {
    let adapter = resolve_adapter(matter)?;
    let blocking = open_blocking_pending(matter);
    let masked = !blocking.is_empty();
    let facts = matter.get("facts").cloned().unwrap_or(JsonValue::Null);
    let digest = facts_sha256(&facts);
    let coords = matter
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut results: Vec<JsonValue> = Vec::new();
    for (index, (coordinate, report)) in coords.iter().zip(reports.iter()).enumerate() {
        results.push(build_result(
            report, coordinate, index, &digest, masked, adapter,
        )?);
    }
    if results.len() < 2 {
        return Err(r2_contract("主/对照记录无法按 record_key 对齐"));
    }
    let differences = build_differences(&results[0], &results[1], masked, adapter, &coords, basis)?;
    let stale_matter = matter
        .get("stale")
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let mut stale_pairs: Vec<(String, JsonValue)> = vec![
        (
            "is_stale".to_string(),
            JsonValue::Bool(stale_matter.get("is_stale").is_some_and(|v| v.truthy())),
        ),
        (
            "based_on_matter_sha256".to_string(),
            matter
                .get("content_sha256")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
    ];
    if let Some(reason) = stale_matter.get("reason") {
        if reason.truthy() {
            stale_pairs.push(("reason".to_string(), reason.clone()));
        }
    }
    let stale = JsonValue::Object(stale_pairs);
    let provenance = matter
        .get("provenance")
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let disclaimer = if provenance.get("purpose").and_then(|v| v.as_str())
        == Some("contract-example")
    {
        "本判定书为合成契约示例，由确定性规则引擎按事项事实与已核对规则包生成；不构成法律或税务意见，不替代官方申报或审查。"
    } else {
        "本判定书由确定性规则引擎按事项事实与已核对规则包生成；不构成法律或税务意见，不替代官方申报或审查。"
    };
    let matter_id = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let did = decision_id(&matter_id)?;
    let pending = matter
        .get("pending")
        .cloned()
        .unwrap_or_else(|| JsonValue::Array(vec![]));
    let decision = JsonValue::obj(vec![
        ("schema_version", JsonValue::str("r2.0")),
        ("decision_id", JsonValue::str(did)),
        ("matter_id", JsonValue::str(matter_id.clone())),
        (
            "matter_sha256",
            matter
                .get("content_sha256")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "status",
            JsonValue::str(if masked { "blocked" } else { "staged" }),
        ),
        ("coordinates", JsonValue::Array(coords.clone())),
        ("facts", facts.clone()),
        ("facts_sha256", JsonValue::str(digest.clone())),
        ("applicability", applicability(matter, adapter)),
        ("results", JsonValue::Array(results)),
        ("differences", JsonValue::Array(differences)),
        ("pending", pending),
        (
            "integrity",
            JsonValue::obj(vec![
                ("scope", JsonValue::str("artifact_bytes_only")),
                ("artifact_sha256", JsonValue::str("0".repeat(64))),
                ("asserts_correctness", JsonValue::Bool(false)),
            ]),
        ),
        (
            "recompute",
            JsonValue::obj(vec![
                ("scope", JsonValue::str("independent_rerun")),
                ("status", JsonValue::str("not_run")),
            ]),
        ),
        ("stale", stale),
        ("disclaimer", JsonValue::str(disclaimer)),
        (
            "storage",
            JsonValue::obj(vec![
                ("staging_dir", JsonValue::str(".staging")),
                (
                    "file_name",
                    JsonValue::str(format!("{}.decision.json", matter_id)),
                ),
            ]),
        ),
    ]);
    let mut decision = decision;
    seal(&mut decision)?;
    validate_decision(&decision, matter)?;
    Ok(decision)
}

pub fn assemble(matter: &JsonValue, basis: &Basis) -> Result<(JsonValue, i32), OrganError> {
    let (_adapter, reports) = run_coordinates(matter, basis)?;
    let decision = build_decision(matter, &reports, Some(basis))?;
    let stale = decision
        .get("stale")
        .is_some_and(|s| s.get("is_stale").is_some_and(|v| v.truthy()));
    let any_fail = decision
        .get("results")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| {
            arr.iter()
                .any(|r| r.get("verdict").and_then(|v| v.as_str()) == Some(FAIL))
        });
    let status_blocked = decision.get("status").and_then(|v| v.as_str()) == Some("blocked");
    let exit_code = if status_blocked || stale || any_fail {
        EXIT_BLOCKED
    } else {
        EXIT_OK
    };
    Ok((decision, exit_code))
}

pub fn write_decision(decision: &JsonValue, out_dir: &str) -> Result<PathBuf, OrganError> {
    let staging_str = std::path::Path::new(out_dir).join(".staging");
    let staging = safe_path(&staging_str.to_string_lossy(), None)?;
    std::fs::create_dir_all(&staging).map_err(|e| r2_input(format!("无法创建目录：{}", e)))?;
    let file_name = decision
        .get("storage")
        .and_then(|s| s.get("file_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let target = safe_path(
        &staging.join(&file_name).to_string_lossy(),
        Some(&staging.to_string_lossy()),
    )?;
    write_json(&target, decision, Some(&staging))
}

fn req(cond: bool, message: impl Into<String>) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(message.into())
    }
}

pub fn validate_decision(decision: &JsonValue, matter: &JsonValue) -> Result<(), OrganError> {
    let check = |cond: bool, msg: &str| -> Result<(), OrganError> {
        if cond {
            Ok(())
        } else {
            Err(r2_contract(msg))
        }
    };
    check(decision.as_object().is_some(), "decision 必须是对象")?;
    let adapter = resolve_adapter(matter)?;
    let errors = validate_document("decision", decision);
    if let Some(first) = errors.first() {
        return Err(r2_contract(format!("decision schema 违约：{}", first)));
    }
    check(
        decision.get("schema_version").and_then(|v| v.as_str()) == Some("r2.0"),
        "schema_version 非法",
    )?;
    check(
        is_safe_id(decision.get("decision_id")),
        "decision_id 不是 safeId",
    )?;
    check(
        is_safe_id(decision.get("matter_id")),
        "matter_id 不是 safeId",
    )?;
    check(
        decision.get("matter_id") == matter.get("matter_id"),
        "matter_id 不一致",
    )?;
    check(
        decision.get("matter_sha256") == matter.get("content_sha256"),
        "matter_sha256 不一致",
    )?;
    let status = decision
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    check(
        status != "accepted" && status != "final",
        "decision 不得出现 accepted/final",
    )?;
    check(
        ["draft", "staged", "blocked", "incomplete", "rejected"].contains(&status),
        "status 非法",
    )?;
    check(
        decision.get("coordinates") == matter.get("coordinates"),
        "coordinates 与 matter 不一致",
    )?;
    check(
        decision.get("facts") == matter.get("facts"),
        "decision facts 与 matter 不一致",
    )?;
    check(
        decision.get("facts_sha256").and_then(|v| v.as_str())
            == Some(facts_sha256(decision.get("facts").unwrap_or(&JsonValue::Null)).as_str()),
        "facts_sha256 与 facts 不符",
    )?;
    let app = decision
        .get("applicability")
        .cloned()
        .unwrap_or(JsonValue::Null);
    check(app.as_object().is_some(), "applicability 缺失")?;
    let primary = app
        .get("primary")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    let contrast = app
        .get("contrast")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    check(
        matches!(primary.get("adopted"), Some(JsonValue::Bool(true))),
        "primary.adopted 必须为 true",
    )?;
    check(
        matches!(contrast.get("adopted"), Some(JsonValue::Bool(false))),
        "contrast.adopted 必须为 false",
    )?;
    check(
        primary.get("selection_reason").is_some_and(|v| v.truthy()),
        "primary.selection_reason 为空",
    )?;
    check(
        !primary.contains_key("not_adopted_reason"),
        "primary 不得带 not_adopted_reason",
    )?;
    check(
        contrast.get("selection_reason").is_some_and(|v| v.truthy()),
        "contrast.selection_reason 为空",
    )?;
    check(
        contrast
            .get("not_adopted_reason")
            .is_some_and(|v| v.truthy()),
        "contrast.not_adopted_reason 为空",
    )?;
    let results = match decision.get("results") {
        Some(JsonValue::Array(items)) if items.len() == 2 => items.clone(),
        _ => return Err(r2_contract("results 必须恰好 2 项")),
    };
    let coords = decision
        .get("coordinates")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for (index, result) in results.iter().enumerate() {
        check(
            result.get("coordinate_index").and_then(|v| v.as_i64()) == Some(index as i64),
            &format!("results[{}].coordinate_index 顺序错误", index),
        )?;
        let expected_role = if index == 0 { "primary" } else { "contrast" };
        check(
            result.get("coordinate_role").and_then(|v| v.as_str()) == Some(expected_role),
            &format!("results[{}].coordinate_role 错误", index),
        )?;
        let coord_ruleset = coords.get(index).and_then(|c| c.get("ruleset"));
        check(
            result.get("ruleset") == coord_ruleset,
            &format!("results[{}].ruleset 与坐标不一致", index),
        )?;
        check(
            result.get("facts_sha256") == decision.get("facts_sha256"),
            &format!("results[{}].facts_sha256 不一致", index),
        )?;
        let records = result
            .get("records")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        check(
            !records.is_empty(),
            &format!("results[{}] 无 records", index),
        )?;
        let keys: Vec<&str> = records
            .iter()
            .map(|r| r.get("record_key").and_then(|v| v.as_str()).unwrap_or(""))
            .collect();
        let unique: std::collections::BTreeSet<&str> = keys.iter().cloned().collect();
        check(
            keys.len() == unique.len(),
            &format!("results[{}] record_key 重复", index),
        )?;
        let summ = result
            .get("summary")
            .cloned()
            .unwrap_or_else(|| JsonValue::Object(vec![]));
        check(
            summ.get("record_count").and_then(|v| v.as_i64()) == Some(records.len() as i64),
            &format!("results[{}].summary.record_count 不符", index),
        )?;
        let count_of = |verdict: &str| {
            records
                .iter()
                .filter(|r| r.get("verdict").and_then(|v| v.as_str()) == Some(verdict))
                .count() as i64
        };
        for (name, value) in [
            ("pass_count", count_of(PASS)),
            ("fail_count", count_of(FAIL)),
            ("not_applicable_count", count_of(NOT_APPLICABLE)),
            ("blocked_count", count_of("blocked")),
        ] {
            check(
                summ.get(name).and_then(|v| v.as_i64()) == Some(value),
                &format!("results[{}].summary.{} 不符", index, name),
            )?;
        }
        for record in &records {
            let verdict = record.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
            check(
                [PASS, FAIL, NOT_APPLICABLE, "blocked"].contains(&verdict),
                &format!(
                    "record verdict 非法：{}",
                    py_repr_string_opt(record.get("verdict"))
                ),
            )?;
            check(
                adapter.owns_record(record.get("organ_record_id")),
                &format!(
                    "跨域记录：{} 不属于 {}（两域不得混算）",
                    py_repr_string_opt(record.get("organ_record_id")),
                    adapter.pack_id()
                ),
            )?;
            let bref = record
                .get("basis_ref")
                .cloned()
                .unwrap_or_else(|| JsonValue::Object(vec![]));
            if bref.get("status").and_then(|v| v.as_str()) == Some("pending") {
                check(
                    verdict == "blocked" || verdict == NOT_APPLICABLE,
                    &format!(
                        "unverified 记录不得给确定结论：{}",
                        record.get("record_key").map(py_str).unwrap_or_default()
                    ),
                )?;
            }
            if let Some(amount) = record.get("amount") {
                if !amount.is_null() {
                    check(
                        is_amount_string(Some(amount)),
                        &format!(
                            "record amount 必须是两位小数：{}",
                            record.get("record_key").map(py_str).unwrap_or_default()
                        ),
                    )?;
                }
            }
        }
    }
    let left_keys: Vec<&str> = results[0]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|r| r.get("record_key").and_then(|v| v.as_str()).unwrap_or(""))
                .collect()
        })
        .unwrap_or_default();
    let right_keys: Vec<&str> = results[1]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|r| r.get("record_key").and_then(|v| v.as_str()).unwrap_or(""))
                .collect()
        })
        .unwrap_or_default();
    check(left_keys == right_keys, "主/对照 record_key 未对齐")?;
    let differences = decision
        .get("differences")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    check(!differences.is_empty(), "differences 必须非空")?;
    let primary_records = results[0]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let contrast_records = results[1]
        .get("records")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for difference in &differences {
        let key = difference
            .get("record_key")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Some(idx) = primary_records
            .iter()
            .position(|r| r.get("record_key").and_then(|v| v.as_str()) == Some(key))
        else {
            return Err(r2_contract(format!(
                "difference 引用未知 record_key：{}",
                py_repr_string_opt(difference.get("record_key"))
            )));
        };
        if let Some(delta) = difference.get("delta") {
            if !delta.is_null() {
                let expected = money_delta(
                    primary_records[idx].get("amount"),
                    contrast_records[idx].get("amount"),
                );
                check(
                    delta.as_str() == expected.as_deref(),
                    &format!("difference {} delta 算术不符", key),
                )?;
            }
        }
        let cause = difference
            .get("cause")
            .cloned()
            .unwrap_or_else(|| JsonValue::Object(vec![]));
        check(
            cause.get("explanation").is_some_and(|v| v.truthy()),
            "difference cause.explanation 为空",
        )?;
        check(
            cause.get("primary_basis").is_some_and(|v| v.truthy()),
            "difference primary_basis 缺失",
        )?;
        check(
            cause.get("contrast_basis").is_some_and(|v| v.truthy()),
            "difference contrast_basis 缺失",
        )?;
    }
    let integrity = decision
        .get("integrity")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    check(
        integrity.get("scope").and_then(|v| v.as_str()) == Some("artifact_bytes_only"),
        "integrity.scope 必须是 artifact_bytes_only",
    )?;
    check(
        matches!(
            integrity.get("asserts_correctness"),
            Some(JsonValue::Bool(false))
        ),
        "integrity.asserts_correctness 必须为 false",
    )?;
    check(
        integrity.get("artifact_sha256").and_then(|v| v.as_str())
            == Some(artifact_sha256(decision).as_str()),
        "artifact_sha256 与工件不符",
    )?;
    let recompute = decision
        .get("recompute")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    check(
        recompute.get("scope").and_then(|v| v.as_str()) == Some("independent_rerun"),
        "recompute.scope 必须是 independent_rerun",
    )?;
    check(
        recompute.get("status").and_then(|v| v.as_str()) == Some("not_run"),
        "decision.recompute.status 只允许 not_run",
    )?;
    let stale = decision
        .get("stale")
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(vec![]));
    check(
        stale.get("based_on_matter_sha256") == matter.get("content_sha256"),
        "stale.based_on_matter_sha256 未对齐 matter",
    )?;
    let matter_stale = matter
        .get("stale")
        .and_then(|s| s.get("is_stale"))
        .is_some_and(|v| v.truthy());
    check(
        stale.get("is_stale").is_some_and(|v| v.truthy()) == matter_stale,
        "stale.is_stale 未对齐 matter",
    )?;
    check(
        decision.get("disclaimer").is_some_and(|v| v.truthy()),
        "disclaimer 为空",
    )?;
    let matter_id = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let expected_storage = JsonValue::obj(vec![
        ("staging_dir", JsonValue::str(".staging")),
        (
            "file_name",
            JsonValue::str(format!("{}.decision.json", matter_id)),
        ),
    ]);
    check(
        decision.get("storage") == Some(&expected_storage),
        "decision.storage 与契约暂存位不符",
    )?;
    check(
        decision.get("content_sha256").and_then(|v| v.as_str())
            == Some(content_sha256(decision).as_str()),
        "decision.content_sha256 与内容不符",
    )?;
    let _ = req(true, "");
    Ok(())
}

pub fn py_repr_string_opt(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(x) => x.py_repr(),
    }
}

pub fn _unused_shared() {
    let _ = shared_pack_id;
}
