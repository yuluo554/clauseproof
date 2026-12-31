//! Golden assertions harvested from the legacy Python suite (key conclusions,
//! record identities and messages for all 16 organs) + input/contract gates.

use clauseproof_core::basis::Basis;
use clauseproof_organs::registry;
use organ_core::io::read_json;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sample(slug: &str, name: &str) -> PathBuf {
    repo_root().join("samples").join(slug).join(name)
}

fn basis_of(slug: &str) -> Basis {
    Basis::from_json(
        &repo_root()
            .join("src/clauseproof/packs")
            .join(slug)
            .join("data/clauses.json")
            .to_string_lossy(),
    )
    .expect("basis")
}

fn evaluate(slug: &str, subject: &JsonValue) -> Result<Vec<Record>, organ_core::exit::OrganError> {
    let reg = registry::load();
    let pack = reg.get(slug).expect("pack");
    let basis = basis_of(slug);
    let mut records = (pack.evaluate)(subject, &basis)?;
    records.sort_by(organ_core::ledger::sort_clauseproof);
    Ok(records)
}

fn count(records: &[Record], verdict: &str) -> usize {
    records.iter().filter(|r| r.verdict == verdict).count()
}

struct Golden {
    slug: &'static str,
    sample: &'static str,
    total: usize,
    pass: usize,
    fail: usize,
    na: usize,
    first_key: &'static str,
    first_verdict: &'static str,
    last_key: &'static str,
    last_verdict: &'static str,
    first_msg: &'static str,
    last_msg: &'static str,
}

const GOLDENS: &[Golden] = &[
    Golden {
        slug: "bid-conformity",
        sample: "subject-demo-goods-1.json",
        total: 4,
        pass: 0,
        fail: 4,
        na: 0,
        first_key: "CHK-DT-02#1",
        first_verdict: "fail",
        last_key: "review.result",
        last_verdict: "fail",
        first_msg: "开标时间 2026-10-19 09:00 早于投标文件递交截止时间 2026-10-19 09:30",
        last_msg: "校核完成",
    },
    Golden {
        slug: "ebike-limits",
        sample: "profile-readme.json",
        total: 16,
        pass: 6,
        fail: 0,
        na: 10,
        first_key: "ebike.excluded:GB42296-2022-charger-protection",
        first_verdict: "not_applicable",
        last_key: "ebike.result",
        last_verdict: "pass",
        first_msg: "GB 42296-2022",
        last_msg: "三维核查完成：not_provided",
    },
    Golden {
        slug: "extreme-terms",
        sample: "readme-example.json",
        total: 2,
        pass: 0,
        fail: 2,
        na: 0,
        first_key: "scan.result",
        first_verdict: "fail",
        last_key: "term:绝对化用语:销量第一:L1C11",
        last_verdict: "fail",
        first_msg: "命中 1 条",
        last_msg: "命中极限/违禁用语「销量第一」",
    },
    Golden {
        slug: "food-label",
        sample: "label-clean.json",
        total: 47,
        pass: 47,
        fail: 0,
        na: 0,
        first_key: "label.dual_diff",
        first_verdict: "pass",
        last_key: "label.result",
        last_verdict: "pass",
        first_msg: "双标尺对照：gb7718-2011 → gb7718-2025",
        last_msg: "双标尺审查完成：不合规 0 条",
    },
    Golden {
        slug: "ghg-ledger",
        sample: "profile-power-2024.json",
        total: 7,
        pass: 4,
        fail: 0,
        na: 3,
        first_key: "ghg.boundary_diff",
        first_verdict: "pass",
        last_key: "ghg.source:stationary_combustion",
        last_verdict: "pass",
        first_msg: "双标尺边界差异：gbt32150-2015/2024/power → gbt32150-2025/2024/power",
        last_msg: "stationary_combustion：应核算排放源",
    },
    Golden {
        slug: "income-tax",
        sample: "readme-example.json",
        total: 22,
        pass: 21,
        fail: 0,
        na: 1,
        first_key: "tax.bonus",
        first_verdict: "pass",
        last_key: "tax.social",
        last_verdict: "pass",
        first_msg: "全年一次性奖金 36001.00 ÷ 12 = 3000.08",
        last_msg: "社保公积金个人部分合计",
    },
    Golden {
        slug: "labeling-claims",
        sample: "card-text-basic.json",
        total: 16,
        pass: 11,
        fail: 0,
        na: 5,
        first_key: "gb45438:explicit:text.notice.ai_element",
        first_verdict: "pass",
        last_key: "ruleset.pending",
        last_verdict: "not_applicable",
        first_msg: "格式匹配",
        last_msg: "条待核对（status=pending）条目未进入判定路径",
    },
    Golden {
        slug: "labor-entitlement",
        sample: "case-readme.json",
        total: 4,
        pass: 4,
        fail: 0,
        na: 0,
        first_key: "labor.annual_leave",
        first_verdict: "pass",
        last_key: "labor.severance",
        last_verdict: "pass",
        first_msg: "未休年休假折算：应休 5 天，未休 0 天，另付 0.00 元",
        last_msg: "经济补偿",
    },
    Golden {
        slug: "lease-terms",
        sample: "card-demo-bj.json",
        total: 14,
        pass: 10,
        fail: 1,
        na: 3,
        first_key: "BJ-CONTRACT-ELEMENT-DEPOSIT",
        first_verdict: "pass",
        last_key: "CN-WRITTEN-FORM-6M",
        last_verdict: "pass",
        first_msg: "住房租赁合同应载明押金数额",
        last_msg: "租赁期限六个月以上的应采用书面形式",
    },
    Golden {
        slug: "occupational-surveillance",
        sample: "case-full.json",
        total: 26,
        pass: 25,
        fail: 1,
        na: 0,
        first_key: "occupational.compare:factor_added:GBZ188-5.58",
        first_verdict: "pass",
        last_key: "occupational.plan:SYN-POS-benzene:GBZ188-5.19",
        last_verdict: "pass",
        first_msg: "新增危害因素：甲苯",
        last_msg: "该危害因素一律纳入监护",
    },
    Golden {
        slug: "patent-annuity",
        sample: "case-full.json",
        total: 11,
        pass: 6,
        fail: 2,
        na: 3,
        first_key: "patent.annuity:invention:5",
        first_verdict: "pass",
        last_key: "patent.reduction:invention:5",
        last_verdict: "pass",
        first_msg: "年费：invention 第 5 年应缴 1200.00 元",
        last_msg: "费减：合格",
    },
    Golden {
        slug: "petfood-label",
        sample: "card-ok.json",
        total: 21,
        pass: 16,
        fail: 0,
        na: 5,
        first_key: "CLAIM-001",
        first_verdict: "pass",
        last_key: "ruleset.pending",
        last_verdict: "not_applicable",
        first_msg: "符合要求",
        last_msg: "条待核对（status=pending）条目未进入判定路径",
    },
    Golden {
        slug: "pipl-audit",
        sample: "card-allpass.json",
        total: 33,
        pass: 12,
        fail: 0,
        na: 21,
        first_key: "audit.item:CHK-DOC-019",
        first_verdict: "pass",
        last_key: "audit.threshold:TH-SCALE-PERIODIC",
        last_verdict: "not_applicable",
        first_msg: "CHK-DOC-019",
        last_msg: "输入未提供参数，未判定（TH-SCALE-PERIODIC",
    },
    Golden {
        slug: "policy-review",
        sample: "policy-clean.json",
        total: 3,
        pass: 3,
        fail: 0,
        na: 0,
        first_key: "policy.rules",
        first_verdict: "pass",
        last_key: "policy.summary",
        last_verdict: "pass",
        first_msg: "规则库 0.1.0：10 类模式",
        last_msg: "三级发现：高 0 / 中 0 / 提示 0",
    },
    Golden {
        slug: "safety-fee",
        sample: "profile-coal.json",
        total: 3,
        pass: 3,
        fail: 0,
        na: 0,
        first_key: "fee.accrual",
        first_verdict: "pass",
        last_key: "fee.summary",
        last_verdict: "pass",
        first_msg: "应计提 3600000.00 元",
        last_msg: "无阻断",
    },
    Golden {
        slug: "two-tickets",
        sample: "ticket-operating-readme.json",
        total: 7,
        pass: 6,
        fail: 0,
        na: 1,
        first_key: "ticket.pending",
        first_verdict: "not_applicable",
        last_key: "ticket.summary",
        last_verdict: "pass",
        first_msg: "依据待核对 30 条",
        last_msg: "三级结论：合规 4 / 不合规 0 / 待人工确认 0",
    },
];

#[test]
fn registry_lists_all_16_organs_in_order() {
    let reg = registry::load();
    assert_eq!(reg.len(), 16);
    assert_eq!(
        reg.slugs(),
        vec![
            "bid-conformity",
            "ebike-limits",
            "extreme-terms",
            "food-label",
            "ghg-ledger",
            "income-tax",
            "labeling-claims",
            "labor-entitlement",
            "lease-terms",
            "occupational-surveillance",
            "patent-annuity",
            "petfood-label",
            "pipl-audit",
            "policy-review",
            "safety-fee",
            "two-tickets",
        ]
    );
}

#[test]
fn legacy_golden_conclusions_for_all_16_organs() {
    assert_eq!(GOLDENS.len(), 16);
    for g in GOLDENS {
        let subject = read_json(&sample(g.slug, g.sample).to_string_lossy()).expect("sample json");
        let records =
            evaluate(g.slug, &subject).unwrap_or_else(|e| panic!("{}: {}", g.slug, e.message));
        assert_eq!(records.len(), g.total, "{} record count", g.slug);
        assert_eq!(count(&records, "pass"), g.pass, "{} pass count", g.slug);
        assert_eq!(count(&records, "fail"), g.fail, "{} fail count", g.slug);
        assert_eq!(
            count(&records, "not_applicable"),
            g.na,
            "{} na count",
            g.slug
        );
        assert_eq!(
            records.first().unwrap().key,
            g.first_key,
            "{} first key",
            g.slug
        );
        assert_eq!(
            records.first().unwrap().verdict,
            g.first_verdict,
            "{} first verdict",
            g.slug
        );
        assert_eq!(
            records.last().unwrap().key,
            g.last_key,
            "{} last key",
            g.slug
        );
        assert_eq!(
            records.last().unwrap().verdict,
            g.last_verdict,
            "{} last verdict",
            g.slug
        );
        assert!(
            records.first().unwrap().message.contains(g.first_msg),
            "{} first msg: {}",
            g.slug,
            records.first().unwrap().message
        );
        assert!(
            records.last().unwrap().message.contains(g.last_msg),
            "{} last msg: {}",
            g.slug,
            records.last().unwrap().message
        );
    }
}

#[test]
fn blocking_organs_report_exit_code_one() {
    let reg = registry::load();
    for (slug, name) in [
        ("bid-conformity", "subject-demo-goods-1.json"),
        ("extreme-terms", "readme-example.json"),
        ("patent-annuity", "case-full.json"),
    ] {
        let subject = read_json(&sample(slug, name).to_string_lossy()).unwrap();
        let records = evaluate(slug, &subject).unwrap();
        let report = organ_core::ledger::Report::clauseproof(
            "clauseproof",
            slug,
            reg.get(slug).unwrap().version.as_str(),
            name,
            records,
        )
        .unwrap();
        assert_eq!(report.exit_code(), 1, "{}", slug);
    }
    for (slug, name) in [
        ("ebike-limits", "profile-readme.json"),
        ("food-label", "label-clean.json"),
    ] {
        let subject = read_json(&sample(slug, name).to_string_lossy()).unwrap();
        let records = evaluate(slug, &subject).unwrap();
        let report = organ_core::ledger::Report::clauseproof(
            "clauseproof",
            slug,
            reg.get(slug).unwrap().version.as_str(),
            name,
            records,
        )
        .unwrap();
        assert_eq!(report.exit_code(), 0, "{}", slug);
    }
}

#[test]
fn basis_version_mismatch_is_contract_error_exit_3() {
    let wrong = Basis::from_dict(&JsonValue::obj(vec![
        ("version", JsonValue::str("1999-01-01")),
        ("clauses", JsonValue::Array(vec![])),
    ]))
    .unwrap();
    let reg = registry::load();
    for slug in [
        "ghg-ledger",
        "income-tax",
        "labor-entitlement",
        "safety-fee",
        "bid-conformity",
        "policy-review",
        "extreme-terms",
    ] {
        let subject = JsonValue::obj(vec![
            ("profile", JsonValue::obj(vec![])),
            ("employment", JsonValue::obj(vec![])),
            ("year", JsonValue::Int(2024)),
        ]);
        let err = (reg.get(slug).unwrap().evaluate)(&subject, &wrong).expect_err(slug);
        assert_eq!(err.code, 3, "{}", slug);
        assert_eq!(err.name, "ContractError", "{}", slug);
        assert!(
            err.message.contains("条文库版本不符"),
            "{}: {}",
            slug,
            err.message
        );
    }
}

#[test]
fn input_gates_reject_invalid_subjects_with_exit_2() {
    let cases: [(&str, JsonValue, &str); 4] = [
        (
            "income-tax",
            JsonValue::obj(vec![("year", JsonValue::Int(2024))]),
            "缺少月度输入",
        ),
        ("ghg-ledger", JsonValue::obj(vec![]), "缺少 profile"),
        (
            "labor-entitlement",
            JsonValue::obj(vec![]),
            "输入缺少 employment 段",
        ),
        ("safety-fee", JsonValue::obj(vec![]), "输入缺少 case_id"),
    ];
    for (slug, subject, needle) in cases {
        let err = evaluate(slug, &subject).expect_err(slug);
        assert_eq!(err.code, 2, "{}", slug);
        assert!(err.message.contains(needle), "{}: {}", slug, err.message);
    }
}

#[test]
fn ghg_decimal_engine_precision_and_rounding() {
    let subject =
        read_json(&sample("ghg-ledger", "profile-power-2024.json").to_string_lossy()).unwrap();
    let records = evaluate("ghg-ledger", &subject).unwrap();
    let line = records
        .iter()
        .find(|r| r.key == "ghg.line:stationary_combustion")
        .unwrap();
    let ev = |k: &str| {
        line.evidence
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    assert_eq!(ev("emission").as_str().unwrap(), "352752.746");
    assert_eq!(ev("oxidation_rate").as_str().unwrap(), "0.99");
    let factor = ev("factor");
    assert_eq!(
        factor.get("value").and_then(|v| v.as_str()).unwrap(),
        "3.020215"
    );
    assert_eq!(
        factor.get("source").and_then(|v| v.as_str()).unwrap(),
        "industry_default"
    );
}

#[test]
fn income_tax_bonus_and_settlement_golden_numbers() {
    let subject =
        read_json(&sample("income-tax", "readme-example.json").to_string_lossy()).unwrap();
    let records = evaluate("income-tax", &subject).unwrap();
    let bonus = records.iter().find(|r| r.key == "tax.bonus").unwrap();
    let g = |rec: &Record, k: &str| {
        rec.evidence
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    assert_eq!(g(bonus, "tax").as_str().unwrap(), "3390.10");
    assert_eq!(g(bonus, "after_tax").as_str().unwrap(), "32610.90");
    let settlement = records.iter().find(|r| r.key == "tax.settlement").unwrap();
    assert_eq!(g(settlement, "annual_tax").as_str().unwrap(), "7980.00");
    assert_eq!(g(settlement, "refund_or_owe").as_str().unwrap(), "0.00");
}

#[test]
fn safety_fee_tiered_and_labor_severance_golden_numbers() {
    let sf = read_json(&sample("safety-fee", "profile-coal.json").to_string_lossy()).unwrap();
    let records = evaluate("safety-fee", &sf).unwrap();
    let accrual = records.iter().find(|r| r.key == "fee.accrual").unwrap();
    let amount = accrual
        .evidence
        .iter()
        .find(|(k, _)| k == "amount")
        .map(|(_, v)| v.as_str().unwrap().to_string())
        .unwrap();
    assert_eq!(amount, "3600000.00");

    let lab =
        read_json(&sample("labor-entitlement", "case-readme.json").to_string_lossy()).unwrap();
    let lrecords = evaluate("labor-entitlement", &lab).unwrap();
    let sev = lrecords
        .iter()
        .find(|r| r.key == "labor.severance")
        .unwrap();
    let sev_amount = sev
        .evidence
        .iter()
        .find(|(k, _)| k == "amount")
        .map(|(_, v)| v.as_str().unwrap().to_string())
        .unwrap();
    assert_eq!(sev_amount, "79029.17");
    assert!(sev.message.contains("口径 N"));
}

#[test]
fn public_helpers_are_reachable() {
    let g = &GOLDENS[0];
    let _ = g.slug;
    let _ = Path::new(".");
}
