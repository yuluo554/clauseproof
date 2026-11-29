"""R2.1b ``decision verify``：正例发布、确定性、篡改矩阵、哨兵与发布边界。

正例只从 ``samples/r2-contract/matter.example.json`` 的草稿出发，在 tmp 目录
重跑；金额必须来自 income-tax 器官的独立重跑（哨兵替换证明不信任 decision 数值）。
"""

import copy
import json
import sys
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from clauseproof import cli  # noqa: E402
from clauseproof.core.basis import Basis  # noqa: E402
from clauseproof.core.registry import get  # noqa: E402
from clauseproof.r2 import R2ContractError  # noqa: E402
import clauseproof.r2.decision as r2d  # noqa: E402
import clauseproof.r2.verify as r2v  # noqa: E402
from clauseproof.r2.canon import (  # noqa: E402
    artifact_sha256,
    content_sha256,
    money,
)
from clauseproof.r2.schema import validate_document  # noqa: E402

SAMPLE = ROOT / "samples" / "r2-contract" / "matter.example.json"
BASIS = SRC / "clauseproof" / "packs" / "income-tax" / "data" / "clauses.json"
MATTER_ID = "M-2022-IT-001"

MATTER_REL = Path(".staging") / (MATTER_ID + ".matter.json")
DECISION_REL = Path(".staging") / (MATTER_ID + ".decision.json")
VERIFY_REL = Path(".staging") / (MATTER_ID + ".verify.json")
FINAL_MATTER = Path(MATTER_ID + ".matter.json")
FINAL_DECISION = Path(MATTER_ID + ".decision.json")
FINAL_VERIFY = Path(MATTER_ID + ".verify.json")
FINAL_NAMES = (FINAL_MATTER.as_posix(), FINAL_DECISION.as_posix(),
               FINAL_VERIFY.as_posix())


# ---------------------------------------------------------------------------
# 夹具
# ---------------------------------------------------------------------------
def sample_draft():
    draft = json.loads(SAMPLE.read_text(encoding="utf-8"))
    draft.pop("content_sha256", None)
    draft.pop("storage", None)
    return draft


def write_json(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n",
                    encoding="utf-8")
    return path


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def reseal(obj):
    obj["integrity"]["artifact_sha256"] = artifact_sha256(obj)
    obj["content_sha256"] = content_sha256(obj)
    return obj


def tree(root):
    return sorted(p.relative_to(root).as_posix()
                  for p in root.rglob("*") if p.is_file())


def prepare(tmp_path, draft=None, expect_assemble=0):
    """init → assemble；返回 (out, staging matter 路径)。"""
    draft = sample_draft() if draft is None else draft
    tmp_path = Path(tmp_path)
    tmp_path.mkdir(parents=True, exist_ok=True)
    request = write_json(tmp_path / "request.json", draft)
    out = tmp_path / "out"
    assert cli.main(["matter", "init", "--request", str(request),
                     "--out", str(out)]) == 0
    rc = cli.main(["decision", "assemble", "--matter", str(out / MATTER_REL),
                   "--basis", str(BASIS), "--out", str(out)])
    assert rc == expect_assemble, "decision assemble 退出码应为 %d" % expect_assemble
    return out, out / MATTER_REL


def verify_cli(out, decision=None, matter=None):
    args = [
        "decision", "verify",
        "--matter", str(matter or (Path(out) / MATTER_REL)),
        "--basis", str(BASIS),
        "--out", str(out),
        "--json",
    ]
    if decision is not None:
        args.extend(["--decision", str(decision)])
    return cli.main(args)


def published_verify(out):
    return load(Path(out) / VERIFY_REL)


def capture_finals(out):
    return {name: (Path(out) / name).read_bytes() for name in FINAL_NAMES}


def record(decision, coordinate_index, key):
    for item in decision["results"][coordinate_index]["records"]:
        if item["record_key"] == key:
            return item
    raise AssertionError("record_key 不存在：%s" % key)


# ---------------------------------------------------------------------------
# 1) 正例：schema、32/32、坐标金额、三件套发布、无 tmp、final=staging
# ---------------------------------------------------------------------------
def test_positive_verify_publishes_three_artifacts(tmp_path, capsys):
    out, _matter_path = prepare(tmp_path)
    capsys.readouterr()

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    assert rc == 0
    assert payload["command"] == "decision verify"
    assert payload["outcome"] == "matched"
    assert payload["exit_code"] == 0
    assert payload["published"] is True
    assert payload["published_files"] == list(FINAL_NAMES)
    assert payload["records_compared"] == 32
    assert payload["records_matched"] == 32
    assert payload["coordinate_amounts"] == ["11880.00", "9480.00"]

    verify = published_verify(out)
    matter = load(out / MATTER_REL)
    decision = load(out / DECISION_REL)
    assert validate_document("decision-verify", verify) == []
    assert verify["verify_id"] == MATTER_ID + "-V1"
    assert verify["matter_id"] == matter["matter_id"]
    assert verify["matter_sha256"] == matter["content_sha256"]
    assert verify["decision_id"] == decision["decision_id"]
    assert verify["decision_sha256"] == decision["content_sha256"]
    assert verify["numbers_source"] == "recomputed_from_matter_facts"
    assert verify["trusted_decision_numbers"] is False
    assert verify["integrity"] == {
        "scope": "artifact_bytes_only",
        "decision_sha256_matched": True,
        "asserts_correctness": False,
    }
    assert verify["recompute"] == {
        "mode": "independent_rerun",
        "status": "matched",
        "records_compared": 32,
        "records_matched": 32,
    }
    assert len(verify["coordinate_results"]) == 2
    assert [c["coordinate_index"] for c in verify["coordinate_results"]] == [0, 1]
    assert [c["coordinate_role"] for c in verify["coordinate_results"]] == [
        "primary", "contrast"]
    assert [c["year"] for c in verify["coordinate_results"]] == [2022, 2023]
    assert [c["region"] for c in verify["coordinate_results"]] == ["CN", "CN"]
    assert [c["recomputed_result_amount"] for c in verify["coordinate_results"]] == [
        "11880.00", "9480.00"]
    assert [c["recomputed_verdict"] for c in verify["coordinate_results"]] == [
        "pass", "pass"]
    assert [c["records_compared"] for c in verify["coordinate_results"]] == [16, 16]
    assert [c["records_matched"] for c in verify["coordinate_results"]] == [16, 16]
    assert {c["facts_sha256"] for c in verify["coordinate_results"]} == {
        decision["facts_sha256"]}
    assert {c["ruleset"]["pack_file"] for c in verify["coordinate_results"]} == {
        "ruleset-2022.json", "ruleset-2023.json"}
    assert verify["stale"] == {
        "is_stale": False,
        "based_on_decision_sha256": decision["content_sha256"],
    }
    assert verify["storage"] == {
        "staging_dir": ".staging",
        "file_name": MATTER_ID + ".verify.json",
    }
    assert verify["content_sha256"] == content_sha256(verify)

    # 三件套发布；decision 仍是 staged，未被改写成 accepted/final
    assert tree(out) == sorted([
        MATTER_REL.as_posix(), DECISION_REL.as_posix(), VERIFY_REL.as_posix(),
        FINAL_MATTER.as_posix(), FINAL_DECISION.as_posix(), FINAL_VERIFY.as_posix(),
    ])
    final_decision = load(out / FINAL_DECISION)
    assert final_decision["status"] == "staged"
    assert final_decision["content_sha256"] == verify["decision_sha256"]

    # final = staging 逐字节一致；无 tmp 残留
    for staging_rel, final_rel in ((MATTER_REL, FINAL_MATTER),
                                   (DECISION_REL, FINAL_DECISION),
                                   (VERIFY_REL, FINAL_VERIFY)):
        assert (out / staging_rel).read_bytes() == (out / final_rel).read_bytes(), \
            "%s 与 %s 字节不一致" % (staging_rel, final_rel)
    assert [p.name for p in out.rglob(".tmp-*")] == []
    assert [p.name for p in out.rglob("*.part")] == []


# ---------------------------------------------------------------------------
# 2) 确定性：同输入两次字节一致；重复发布幂等
# ---------------------------------------------------------------------------
def test_verify_is_byte_deterministic_and_idempotent(tmp_path):
    out1, _ = prepare(tmp_path / "a")
    out2, _ = prepare(tmp_path / "b")
    assert verify_cli(out1) == 0
    assert verify_cli(out2) == 0
    first = (out1 / VERIFY_REL).read_bytes()
    assert first == (out2 / VERIFY_REL).read_bytes()
    assert first == (out1 / FINAL_VERIFY).read_bytes()

    assert verify_cli(out1) == 0
    assert (out1 / VERIFY_REL).read_bytes() == first
    assert (out1 / FINAL_VERIFY).read_bytes() == first
    assert capture_finals(out1) == {
        name: (out2 / name).read_bytes() for name in FINAL_NAMES}


# ---------------------------------------------------------------------------
# 3) 篡改矩阵
# ---------------------------------------------------------------------------
def test_tampered_amount_with_reseal_is_recompute_mismatch(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    decision_path = out / DECISION_REL
    decision = load(decision_path)
    record(decision, 0, "tax-result")["amount"] = "777.00"
    reseal(decision)
    write_json(decision_path, decision)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    assert verify["outcome"] == "mismatched"
    assert verify["integrity"]["decision_sha256_matched"] is True
    assert verify["recompute"]["status"] == "mismatched"
    assert verify["recompute"]["records_compared"] == 32
    assert verify["recompute"]["records_matched"] == 31
    assert verify["recompute"]["first_divergence"] == {
        "record_key": "tax-result",
        "field": "amount",
        "expected": "11880.00",
        "actual": "777.00",
    }
    assert validate_document("decision-verify", verify) == []
    assert not (out / FINAL_VERIFY).exists()
    assert not (out / FINAL_MATTER).exists()
    assert not (out / FINAL_DECISION).exists()


def tampered_decision(out, mutate):
    """改 staging decision 并重封 content/artifact；断言篡改后仍 schema 合法。"""
    decision_path = out / DECISION_REL
    decision = load(decision_path)
    mutate(decision)
    reseal(decision)
    assert validate_document("decision", decision) == [], \
        "该篡改应在 schema 允许范围内"
    write_json(decision_path, decision)


def _assert_not_published(out, verify):
    assert verify["outcome"] == "mismatched"
    assert verify["exit_code"] == 1
    assert verify["integrity"]["decision_sha256_matched"] is True
    assert verify["recompute"]["status"] == "mismatched"
    assert verify["recompute"]["records_compared"] == 32
    assert verify["recompute"]["records_matched"] == 32, \
        "records 本身未改时，记录级计数仍应是 32/32"
    assert validate_document("decision-verify", verify) == []
    for name in FINAL_NAMES:
        assert not (out / name).exists(), "实质差异不得发布 %s" % name


def test_tampered_difference_delta_with_reseal_is_mismatch(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    original = load(out / DECISION_REL)
    expected_delta = original["differences"][0]["delta"]
    expected_key = original["differences"][0]["record_key"]

    tampered_decision(
        out,
        lambda decision: decision["differences"][0].__setitem__(
            "delta", "999.00"))

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"] == {
        "record_key": expected_key,
        "field": "differences[0].delta",
        "expected": expected_delta,
        "actual": "999.00",
    }


def test_tampered_difference_classification_with_reseal_is_mismatch(
        tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    original = load(out / DECISION_REL)
    assert original["differences"][0]["classification"] == \
        "rule_parameter_changed"
    expected_key = original["differences"][0]["record_key"]

    tampered_decision(
        out,
        lambda decision: decision["differences"][0].__setitem__(
            "classification", "downstream_amount_changed"))

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"] == {
        "record_key": expected_key,
        "field": "differences[0].classification",
        "expected": "rule_parameter_changed",
        "actual": "downstream_amount_changed",
    }


def _cause_mutations():
    def explanation(decision):
        decision["differences"][0]["cause"]["explanation"] = "任意文本"

    def primary_basis(decision):
        decision["differences"][0]["cause"]["primary_basis"]["quote"] = \
            "任意条款"

    return [
        ("explanation", "differences[0].cause.explanation", explanation),
        ("primary-basis", "differences[0].cause.primary_basis.quote",
         primary_basis),
    ]


@pytest.mark.parametrize(
    "name,field,mutate", _cause_mutations(),
    ids=[item[0] for item in _cause_mutations()])
def test_tampered_difference_cause_with_reseal_is_mismatch(
        tmp_path, capsys, name, field, mutate):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    tampered_decision(out, mutate)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1, name
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"]["record_key"] == \
        "tax-claim-child-education"
    assert verify["recompute"]["first_divergence"]["field"] == field


def _applicability_mutations():
    def selection_reason(decision):
        decision["applicability"]["primary"]["selection_reason"] = "任意理由"

    def primary_adopted(decision):
        primary = decision["applicability"]["primary"]
        primary["adopted"] = False
        primary["not_adopted_reason"] = "任意排除理由"

    def contrast_adopted(decision):
        contrast = decision["applicability"]["contrast"]
        contrast["adopted"] = True
        contrast.pop("not_adopted_reason")

    return [
        ("selection-reason", "applicability.primary.selection_reason",
         selection_reason),
        ("primary-adopted", "applicability.primary.adopted", primary_adopted),
        ("contrast-adopted", "applicability.contrast.adopted", contrast_adopted),
    ]


@pytest.mark.parametrize(
    "name,field,mutate", _applicability_mutations(),
    ids=[item[0] for item in _applicability_mutations()])
def test_tampered_applicability_with_reseal_is_mismatch(
        tmp_path, capsys, name, field, mutate):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    tampered_decision(out, mutate)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1, name
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"]["record_key"] == MATTER_ID
    assert verify["recompute"]["first_divergence"]["field"] == field


def test_deleted_difference_with_reseal_is_mismatch(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    original = load(out / DECISION_REL)
    count = len(original["differences"])
    tampered_decision(out, lambda decision: decision["differences"].pop())

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"] == {
        "record_key": MATTER_ID,
        "field": "differences.length",
        "expected": str(count),
        "actual": str(count - 1),
    }


def test_reordered_differences_with_reseal_is_mismatch(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()

    def swap_first_two(decision):
        differences = decision["differences"]
        differences[0], differences[1] = differences[1], differences[0]

    tampered_decision(out, swap_first_two)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"]["field"].startswith(
        "differences[0].")


def test_tampered_record_message_with_reseal_is_mismatch(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    original = load(out / DECISION_REL)
    expected_key = original["results"][0]["records"][0]["record_key"]
    tampered_decision(
        out,
        lambda decision: decision["results"][0]["records"][0].__setitem__(
            "message", "任意文本"))

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["published"] is False
    _assert_not_published(out, verify)
    assert verify["recompute"]["first_divergence"] == {
        "record_key": expected_key,
        "field": "results[0].records[0].message",
        "expected": original["results"][0]["records"][0]["message"],
        "actual": "任意文本",
    }


def test_tampered_bytes_without_reseal_fail_integrity(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    decision_path = out / DECISION_REL
    decision = load(decision_path)
    declared = decision["content_sha256"]
    record(decision, 0, "tax-result")["amount"] = "777.00"
    write_json(decision_path, decision)  # 故意不重封

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["integrity_decision_sha256_matched"] is False
    assert verify["outcome"] == "mismatched"
    assert verify["decision_sha256"] == declared
    assert verify["integrity"]["decision_sha256_matched"] is False
    assert verify["stale"]["is_stale"] is False
    assert verify["stale"]["based_on_decision_sha256"] == declared
    assert verify["recompute"]["status"] == "mismatched"
    assert not (out / FINAL_VERIFY).exists()


def test_changed_matter_marks_decision_stale_and_keeps_old_finals(tmp_path):
    out, _ = prepare(tmp_path)
    assert verify_cli(out) == 0
    old_finals = capture_finals(out)
    old_decision_sha = load(out / FINAL_DECISION)["content_sha256"]

    matter_path = out / MATTER_REL
    matter = load(matter_path)
    matter["facts"][0]["value"] = "21000.00"
    matter.pop("content_sha256", None)
    matter["content_sha256"] = content_sha256(matter)
    write_json(matter_path, matter)

    rc = verify_cli(out)
    verify = published_verify(out)
    assert rc == 1
    assert verify["outcome"] == "mismatched"
    assert verify["stale"]["is_stale"] is True
    assert verify["stale"]["based_on_decision_sha256"] == old_decision_sha
    assert "旧事实卡" in verify["stale"]["reason"]
    assert verify["recompute"]["status"] == "mismatched"
    assert capture_finals(out) == old_finals, "失败不得覆盖旧最终三件套"


def _contract_violation_mutations():
    def matter_hash(decision):
        decision["matter_sha256"] = "0" * 64

    def facts_hash(decision):
        decision["facts_sha256"] = "0" * 64

    def one_result(decision):
        decision["results"] = decision["results"][:1]

    def matter_id(decision):
        decision["matter_id"] = "M-OTHER-001"

    def unaligned_keys(decision):
        decision["results"][1]["records"][0]["record_key"] = "zzz-unexpected"

    def record_facts_hash(decision):
        decision["results"][0]["facts_sha256"] = "0" * 64

    return [
        ("matter-hash", matter_hash),
        ("facts-hash", facts_hash),
        ("one-result", one_result),
        ("matter-id", matter_id),
        ("unaligned-keys", unaligned_keys),
        ("record-facts-hash", record_facts_hash),
    ]


@pytest.mark.parametrize(
    "name,mutate", _contract_violation_mutations(),
    ids=[item[0] for item in _contract_violation_mutations()])
def test_internal_inconsistency_is_contract_violation(tmp_path, capsys, name, mutate):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    decision_path = out / DECISION_REL
    decision = load(decision_path)
    mutate(decision)
    reseal(decision)
    write_json(decision_path, decision)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    assert rc == 3, name
    assert payload["outcome"] == "contract_violation"
    assert payload["published"] is False
    verify = published_verify(out)
    assert verify["outcome"] == "contract_violation"
    assert verify["exit_code"] == 3
    assert verify["recompute"]["status"] == "blocked"
    assert verify["recompute"]["records_compared"] == 0
    assert validate_document("decision-verify", verify) == []
    assert not (out / FINAL_MATTER).exists()
    assert not (out / FINAL_DECISION).exists()
    assert not (out / FINAL_VERIFY).exists()


# ---------------------------------------------------------------------------
# 4) 哨兵：不信任 decision 数值；每坐标一次器官调用
# ---------------------------------------------------------------------------
def test_verify_does_not_trust_decision_numbers(tmp_path, monkeypatch, capsys):
    out, _ = prepare(tmp_path)
    capsys.readouterr()
    real = get("income-tax")

    def sentinel_evaluate(subject, basis):
        findings = []
        for finding in real.evaluate(subject, basis):
            if finding.rule_id in ("tax.result", "tax.settlement"):
                evidence = dict(finding.evidence)
                evidence["annual_tax"] = "777.00"
                findings.append(replace(finding, evidence=evidence))
            else:
                findings.append(finding)
        return tuple(findings)

    fake = SimpleNamespace(
        slug=real.slug, version=real.version, evaluate=sentinel_evaluate)
    monkeypatch.setattr(r2d, "get", lambda slug: fake)

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["coordinate_amounts"] == ["777.00", "777.00"]
    assert verify["recompute"]["status"] == "mismatched"
    assert verify["recompute"]["records_compared"] == 32
    assert verify["recompute"]["records_matched"] == 28
    assert verify["recompute"]["first_divergence"] == {
        "record_key": "tax-result",
        "field": "amount",
        "expected": "777.00",
        "actual": "11880.00",
    }
    assert verify["integrity"]["decision_sha256_matched"] is True
    assert not (out / FINAL_VERIFY).exists()


def test_verify_calls_organ_once_per_coordinate(tmp_path, monkeypatch):
    out, matter_path = prepare(tmp_path)
    matter = load(matter_path)
    decision, decision_bytes = r2v.read_decision(str(out / DECISION_REL))
    basis = Basis.from_json(str(BASIS))
    real = get("income-tax")
    calls = []

    def counting_evaluate(subject, basis_arg):
        calls.append(copy.deepcopy(subject))
        return real.evaluate(subject, basis_arg)

    fake = SimpleNamespace(
        slug=real.slug, version=real.version, evaluate=counting_evaluate)
    monkeypatch.setattr(r2d, "get", lambda slug: fake)

    result = r2v.verify_and_publish(
        matter, basis, decision, decision_bytes, str(out))
    assert result.exit_code == 0
    assert len(calls) == 2, "verify 必须每个坐标只调用一次器官"
    first, second = calls
    assert (first["year"], second["year"]) == (2022, 2023)
    first.pop("year")
    second.pop("year")
    assert first == second, "两个坐标的 subject 除 year 外必须完全相同"


# ---------------------------------------------------------------------------
# 5) 合法阻断 pending：rc1、recompute blocked、不发布
# ---------------------------------------------------------------------------
def test_blocking_pending_blocks_recompute_and_publish(tmp_path, capsys):
    draft = sample_draft()
    draft["pending"] = [{
        "pending_id": "P-1",
        "description": "待补工资条原件",
        "blocking": True,
        "status": "open",
    }]
    out, _ = prepare(tmp_path, draft, expect_assemble=1)
    capsys.readouterr()

    rc = verify_cli(out)
    payload = json.loads(capsys.readouterr().out)
    verify = published_verify(out)
    assert rc == 1
    assert payload["recompute_status"] == "blocked"
    assert payload["published"] is False
    assert verify["outcome"] == "mismatched"
    assert verify["recompute"] == {
        "mode": "independent_rerun",
        "status": "blocked",
        "records_compared": 0,
        "records_matched": 0,
    }
    assert [c["recomputed_verdict"] for c in verify["coordinate_results"]] == [
        "blocked", "blocked"]
    assert validate_document("decision-verify", verify) == []
    assert not (out / FINAL_MATTER).exists()
    assert not (out / FINAL_DECISION).exists()
    assert not (out / FINAL_VERIFY).exists()


# ---------------------------------------------------------------------------
# 6) verify 输出负控：schema 拒绝（3）
# ---------------------------------------------------------------------------
def test_verify_schema_rejects_negative_controls(tmp_path):
    out, _ = prepare(tmp_path)
    assert verify_cli(out) == 0
    valid = load(out / VERIFY_REL)

    cases = []

    def trust(verify):
        verify["trusted_decision_numbers"] = True

    def exit_out_of_range(verify):
        verify["exit_code"] = 5

    def outcome_exit_mismatch(verify):
        verify["outcome"] = "matched"
        verify["exit_code"] = 1

    def wrong_numbers_source(verify):
        verify["numbers_source"] = "from_decision"

    def asserts_correctness(verify):
        verify["integrity"]["asserts_correctness"] = True

    cases.extend([trust, exit_out_of_range, outcome_exit_mismatch,
                  wrong_numbers_source, asserts_correctness])
    for mutate in cases:
        bad = copy.deepcopy(valid)
        mutate(bad)
        assert validate_document("decision-verify", bad) != [], mutate.__name__
        with pytest.raises(R2ContractError) as excinfo:
            r2v.validate_verify(bad)
        assert excinfo.value.exit_code == 3, mutate.__name__


# ---------------------------------------------------------------------------
# 7) 失败保留旧最终三件套；最终 verify 不被覆盖
# ---------------------------------------------------------------------------
def test_failure_keeps_old_final_artifacts_and_verify(tmp_path):
    out, _ = prepare(tmp_path)
    assert verify_cli(out) == 0
    old_finals = capture_finals(out)
    old_final_verify = load(out / FINAL_VERIFY)
    assert old_final_verify["outcome"] == "matched"

    decision_path = out / DECISION_REL
    decision = load(decision_path)
    record(decision, 0, "tax-result")["amount"] = "777.00"
    reseal(decision)
    write_json(decision_path, decision)

    assert verify_cli(out) == 1
    assert capture_finals(out) == old_finals, "失败不得覆盖任何最终文件"
    assert load(out / FINAL_VERIFY) == old_final_verify
    staging = published_verify(out)
    assert staging["outcome"] == "mismatched"
    assert staging["recompute"]["status"] == "mismatched"


# ---------------------------------------------------------------------------
# 8) 输入门与 --decision
# ---------------------------------------------------------------------------
def test_verify_requires_explicit_basis(tmp_path, capsys):
    out, _ = prepare(tmp_path)
    rc = cli.main([
        "decision", "verify", "--matter", str(out / MATTER_REL),
        "--out", str(out),
    ])
    assert rc == 2
    assert "--basis" in capsys.readouterr().err
    assert not (out / VERIFY_REL).exists()


def test_verify_rejects_missing_basis_file(tmp_path):
    out, _ = prepare(tmp_path)
    rc = cli.main([
        "decision", "verify", "--matter", str(out / MATTER_REL),
        "--basis", str(tmp_path / "no-such-basis.json"), "--out", str(out),
    ])
    assert rc == 2
    assert not (out / VERIFY_REL).exists()


def test_verify_rejects_basis_version_mismatch(tmp_path):
    out, _ = prepare(tmp_path)
    bad = write_json(tmp_path / "old-basis.json",
                     {"version": "0", "clauses": []})
    rc = cli.main([
        "decision", "verify", "--matter", str(out / MATTER_REL),
        "--basis", str(bad), "--out", str(out),
    ])
    assert rc == 3
    assert not (out / VERIFY_REL).exists()


def test_verify_missing_decision_returns_2(tmp_path):
    out, _ = prepare(tmp_path)
    (out / DECISION_REL).unlink()
    assert verify_cli(out) == 2
    assert not (out / VERIFY_REL).exists()


def test_verify_accepts_explicit_final_decision(tmp_path):
    out, _ = prepare(tmp_path)
    assert verify_cli(out) == 0
    final_decision = out / FINAL_DECISION
    assert final_decision.exists()
    (out / DECISION_REL).unlink()  # 证明 --decision 指向最终判定书也能核
    assert verify_cli(out, decision=final_decision) == 0
    assert (out / VERIFY_REL).read_bytes() == (out / FINAL_VERIFY).read_bytes()
    assert (out / DECISION_REL).read_bytes() == final_decision.read_bytes()


# ---------------------------------------------------------------------------
# 入口面
# ---------------------------------------------------------------------------
def _command_parser(parser, name):
    for action in parser._actions:
        if getattr(action, "choices", None) and action.dest == "command":
            return action.choices[name]
    raise AssertionError("主 parser 缺少 subparsers")


def _nested_help(parent, name):
    for action in parent._actions:
        if getattr(action, "choices", None):
            return action.choices[name].format_help()
    raise AssertionError("缺少二级 subparsers")


def test_decision_verify_is_registered_with_help():
    parser = cli.build_parser()
    decision = _command_parser(parser, "decision")
    assert "assemble" in decision.format_help()
    assert "verify" in decision.format_help()
    verify_help = _nested_help(decision, "verify")
    for flag in ("--matter", "--out", "--basis", "--decision", "--json"):
        assert flag in verify_help, "verify 缺少 %s" % flag