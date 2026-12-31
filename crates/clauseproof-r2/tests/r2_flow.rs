//! R2 chain integration tests: init -> load -> decide -> assemble -> verify -> publish,
//! plus blocking pending and tamper gates (no Python involved).

use clauseproof_r2::{
    assemble, decide, init_matter, load_basis, load_matter, pack_id_of, read_decision,
    verify_and_publish, write_decision,
};
use organ_core::json::{parse, JsonValue};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "clauseproof-r2-test-{}-{}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn basis_path(slug: &str) -> String {
    root()
        .join("src/clauseproof/packs")
        .join(slug)
        .join("data/clauses.json")
        .to_string_lossy()
        .to_string()
}

fn full_chain(
    slug: &str,
    draft: &str,
    tag: &str,
) -> (JsonValue, JsonValue, clauseproof_r2::VerifyOutcome, PathBuf) {
    let out = temp_dir(tag);
    let out_s = out.to_string_lossy().to_string();
    let draft_path = root().join(draft).to_string_lossy().to_string();
    let matter = init_matter(&draft_path, &out_s).expect("init");
    let mid = matter
        .get("matter_id")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    let stored = out.join(".staging").join(format!("{}.matter.json", mid));
    assert!(stored.is_file());
    let loaded = load_matter(&stored.to_string_lossy()).expect("load matter");
    assert_eq!(loaded.get("content_sha256"), matter.get("content_sha256"));
    let pid = pack_id_of(&loaded).expect("pack id");
    assert_eq!(pid, slug);
    let basis = load_basis(Some(&basis_path(slug)), Some(&pid)).expect("basis");
    let (decided, decide_code) = decide(&loaded, &basis).expect("decide");
    assert_eq!(decide_code, 0);
    assert_eq!(
        decided.get("verdict").and_then(|v| v.as_str()),
        Some("pass")
    );
    assert_eq!(
        decided.get("status").and_then(|v| v.as_str()),
        Some("staged")
    );
    let (decision, assemble_code) = assemble(&loaded, &basis).expect("assemble");
    assert_eq!(assemble_code, 0);
    assert!(decision
        .get("differences")
        .and_then(|d| d.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false));
    let staged_decision = out.join(".staging").join(format!("{}.decision.json", mid));
    let (reloaded, _code) = assemble(&loaded, &basis).expect("assemble again");
    assert_eq!(
        decision.get("content_sha256"),
        reloaded.get("content_sha256"),
        "deterministic decision bytes"
    );
    write_decision(&decision, &out_s).expect("write decision");
    assert!(
        staged_decision.is_file(),
        "write_decision wrote staging decision"
    );
    let (dec2, dec_bytes) =
        read_decision(&staged_decision.to_string_lossy()).expect("read decision");
    assert_eq!(dec2.get("content_sha256"), decision.get("content_sha256"));
    let outcome = verify_and_publish(&loaded, &basis, &dec2, &dec_bytes, &out_s).expect("verify");
    (loaded, dec2, outcome, out)
}

#[test]
fn labor_entitlement_chain_matches_and_publishes() {
    let (matter, decision, outcome, out) = full_chain(
        "labor-entitlement",
        "samples/r2-labor/matter.labor.json",
        "labor",
    );
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(
        outcome.verify.get("outcome").and_then(|v| v.as_str()),
        Some("matched")
    );
    assert!(outcome.published);
    assert_eq!(outcome.published_files.len(), 3);
    assert_eq!(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status"))
            .and_then(|v| v.as_str()),
        Some("matched")
    );
    let pub_decision = out.join("M-2026-LAB-001.decision.json");
    assert!(pub_decision.is_file());
    assert!(out.join("M-2026-LAB-001.verify.json").is_file());
    assert!(out.join("M-2026-LAB-001.matter.json").is_file());
    let mid = matter.get("matter_id").and_then(|v| v.as_str()).unwrap();
    assert_eq!(mid, "M-2026-LAB-001");
    assert_eq!(
        decision.get("decision_id").and_then(|v| v.as_str()),
        Some("M-2026-LAB-001-D1")
    );
    assert_eq!(
        decision.get("status").and_then(|v| v.as_str()),
        Some("staged")
    );
    // labor differences cite the 3x social-average cap clause
    let diffs = decision
        .get("differences")
        .and_then(|d| d.as_array())
        .unwrap();
    assert!(!diffs.is_empty());
    let cause = diffs[0].get("cause").unwrap();
    let pb = cause.get("primary_basis").unwrap();
    assert_eq!(pb.get("clause_id").and_then(|v| v.as_str()), Some("LCL-47"));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn income_tax_chain_matches_and_publishes() {
    let (_matter, decision, outcome, out) = full_chain(
        "income-tax",
        "samples/r2-contract/matter.example.json",
        "tax",
    );
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(
        outcome.verify.get("outcome").and_then(|v| v.as_str()),
        Some("matched")
    );
    assert!(outcome.published);
    let records = decision.get("results").and_then(|r| r.as_array()).unwrap()[0]
        .get("records")
        .and_then(|r| r.as_array())
        .unwrap();
    assert_eq!(
        records.len(),
        16,
        "income-tax produces 16 records per coordinate"
    );
    assert_eq!(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("records_compared"))
            .and_then(|v| v.as_i64()),
        Some(32)
    );
    assert_eq!(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("records_matched"))
            .and_then(|v| v.as_i64()),
        Some(32)
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn tampered_amount_with_reseal_is_recompute_mismatch() {
    let out = temp_dir("tamper");
    let out_s = out.to_string_lossy().to_string();
    let draft = root()
        .join("samples/r2-contract/matter.example.json")
        .to_string_lossy()
        .to_string();
    let matter = init_matter(&draft, &out_s).unwrap();
    let loaded = load_matter(
        &out.join(".staging/M-2022-IT-001.matter.json")
            .to_string_lossy(),
    )
    .unwrap();
    let basis = load_basis(Some(&basis_path("income-tax")), Some("income-tax")).unwrap();
    let (decision, _) = assemble(&loaded, &basis).unwrap();
    write_decision(&decision, &out_s).unwrap();
    // mutate first record amount + reseal
    let mut bad = parse(&decision.to_python()).unwrap();
    let mut results = bad.get("results").unwrap().as_array().unwrap().to_vec();
    let mut records = results[0]
        .get("records")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    let mut mutated = false;
    for rec in records.iter_mut() {
        if rec
            .as_object()
            .is_some_and(|p| p.iter().any(|(k, _)| k == "amount"))
        {
            rec.set("amount", JsonValue::str("999999.99"));
            mutated = true;
            break;
        }
    }
    assert!(mutated);
    results[0].set("records", JsonValue::Array(records));
    bad.set("results", JsonValue::Array(results));
    let art = clauseproof_r2::canon::artifact_sha256(&bad);
    let mut integ = bad.get("integrity").unwrap().clone();
    integ.set("artifact_sha256", JsonValue::str(art));
    bad.set("integrity", integ);
    let c = clauseproof_r2::canon::content_sha256(&bad);
    bad.set("content_sha256", JsonValue::str(c));
    let bad_path = out.join(".staging/tampered.json");
    std::fs::write(&bad_path, bad.to_python() + "\n").unwrap();
    let (_obj, bytes) = read_decision(&bad_path.to_string_lossy()).unwrap();
    let outcome = verify_and_publish(&loaded, &basis, &bad, &bytes, &out_s).unwrap();
    assert_eq!(outcome.exit_code, 1);
    assert_eq!(
        outcome.verify.get("outcome").and_then(|v| v.as_str()),
        Some("mismatched")
    );
    assert!(!outcome.published);
    assert_eq!(
        outcome
            .verify
            .get("integrity")
            .and_then(|i| i.get("decision_sha256_matched"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let _ = matter;
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn blocking_pending_matter_is_blocked_and_not_published() {
    let out = temp_dir("pending");
    let out_s = out.to_string_lossy().to_string();
    let draft_src = root().join("samples/r2-labor/matter.labor.json");
    let mut draft = parse(&std::fs::read_to_string(&draft_src).unwrap()).unwrap();
    draft.set(
        "pending",
        JsonValue::Array(vec![JsonValue::obj(vec![
            ("pending_id", JsonValue::str("P-1")),
            ("description", JsonValue::str("待补工资条原件")),
            ("blocking", JsonValue::Bool(true)),
            ("status", JsonValue::str("open")),
        ])]),
    );
    let draft_path = out.join("draft.json");
    std::fs::write(&draft_path, draft.to_python()).unwrap();
    let matter = init_matter(&draft_path.to_string_lossy(), &out_s).unwrap();
    let loaded = load_matter(
        &out.join(".staging/M-2026-LAB-001.matter.json")
            .to_string_lossy(),
    )
    .unwrap();
    let basis = load_basis(
        Some(&basis_path("labor-entitlement")),
        Some("labor-entitlement"),
    )
    .unwrap();
    let (decided, code) = decide(&loaded, &basis).unwrap();
    assert_eq!(code, 1);
    assert_eq!(
        decided.get("status").and_then(|v| v.as_str()),
        Some("blocked")
    );
    assert_eq!(
        decided.get("verdict").and_then(|v| v.as_str()),
        Some("blocked")
    );
    let (decision, acode) = assemble(&loaded, &basis).unwrap();
    assert_eq!(acode, 1);
    assert_eq!(
        decision.get("status").and_then(|v| v.as_str()),
        Some("blocked")
    );
    let results = decision.get("results").and_then(|v| v.as_array()).unwrap();
    for result in results {
        for rec in result.get("records").and_then(|v| v.as_array()).unwrap() {
            assert_eq!(rec.get("verdict").and_then(|v| v.as_str()), Some("blocked"));
            assert!(!rec.contains_key("amount"));
        }
    }
    write_decision(&decision, &out_s).unwrap();
    let (_d, bytes) = read_decision(
        &out.join(".staging/M-2026-LAB-001.decision.json")
            .to_string_lossy(),
    )
    .unwrap();
    let outcome = verify_and_publish(&loaded, &basis, &decision, &bytes, &out_s).unwrap();
    assert_eq!(outcome.exit_code, 1);
    assert!(!outcome.published);
    assert_eq!(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status"))
            .and_then(|v| v.as_str()),
        Some("blocked")
    );
    let _ = matter;
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn negative_gates_return_r2_error_names() {
    let out = temp_dir("neg");
    let out_s = out.to_string_lossy().to_string();
    let draft = root()
        .join("samples/r2-labor/matter.labor.json")
        .to_string_lossy()
        .to_string();
    let _matter = init_matter(&draft, &out_s).unwrap();
    let loaded = load_matter(
        &out.join(".staging/M-2026-LAB-001.matter.json")
            .to_string_lossy(),
    )
    .unwrap();
    // missing basis
    let err = load_basis(None, Some("labor-entitlement")).unwrap_err();
    assert_eq!(err.name, "R2InputError");
    assert_eq!(err.code, 2);
    // wrong basis version
    let err = load_basis(Some(&basis_path("income-tax")), Some("labor-entitlement")).unwrap_err();
    assert_eq!(err.name, "R2ContractError");
    assert_eq!(err.code, 3);
    // unknown pack id
    let err = load_basis(Some(&basis_path("labor-entitlement")), Some("bogus")).unwrap_err();
    assert_eq!(err.name, "R2ContractError");
    let basis = load_basis(
        Some(&basis_path("labor-entitlement")),
        Some("labor-entitlement"),
    )
    .unwrap();
    let (decided, _) = decide(&loaded, &basis).unwrap();
    assert_eq!(
        decided.get("verdict").and_then(|v| v.as_str()),
        Some("pass")
    );
    let _ = std::fs::remove_dir_all(&out);
}
