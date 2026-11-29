"""R2.1a ``matter decide`` / ``decision assemble``：正例全链路与负例门。

正例只从 ``samples/r2-contract/matter.example.json`` 的草稿出发，在 tmp 目录
重跑；金额必须来自 income-tax 器官实跑（测试用哨兵替换证明不是写死常数）。
"""

import copy
import json
import os
import sys
from dataclasses import replace
from decimal import Decimal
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
from clauseproof.r2 import R2ContractError, R2InputError  # noqa: E402
import clauseproof.r2.decision as r2d  # noqa: E402
from clauseproof.r2.canon import (  # noqa: E402
    artifact_sha256,
    content_sha256,
    facts_sha256,
    money_delta,
)
from clauseproof.r2.matter import subject_from_facts  # noqa: E402
from clauseproof.r2.schema import validate_document  # noqa: E402

SAMPLE = ROOT / "samples" / "r2-contract" / "matter.example.json"
BASIS = SRC / "clauseproof" / "packs" / "income-tax" / "data" / "clauses.json"
MATTER_ID = "M-2022-IT-001"
MATTER_REL = Path(".staging") / (MATTER_ID + ".matter.json")
DECISION_REL = Path(".staging") / (MATTER_ID + ".decision.json")


def sample_draft():
    draft = json.loads(SAMPLE.read_text(encoding="utf-8"))
    draft.pop("content_sha256", None)
    draft.pop("storage", None)
    return draft


def write_json(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf-8")
    return path


def reseal(obj):
    if isinstance(obj.get("integrity"), dict) and "artifact_sha256" in obj["integrity"]:
        obj["integrity"]["artifact_sha256"] = artifact_sha256(obj)
    obj["content_sha256"] = content_sha256(obj)
    return obj


def tree(root):
    return sorted(p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file())


def prepare(tmp_path, draft=None):
    draft = sample_draft() if draft is None else draft
    tmp_path = Path(tmp_path)
    tmp_path.mkdir(parents=True, exist_ok=True)
    request = write_json(tmp_path / "request.json", draft)
    out = tmp_path / "out"
    rc = cli.main(["matter", "init", "--request", str(request), "--out", str(out)])
    assert rc == 0
    return out, out / MATTER_REL


def assemble_cli(out, matter_path):
    return cli.main([
        "decision", "assemble", "--matter", str(matter_path),
        "--basis", str(BASIS), "--out", str(out), "--json",
    ])


def decide_cli(out, matter_path):
    return cli.main([
        "matter", "decide", "--matter", str(matter_path),
        "--basis", str(BASIS), "--out", str(out), "--json",
    ])


def record_amount(decision, coord_index, key):
    for record in decision["results"][coord_index]["records"]:
        if record["record_key"] == key:
            return record.get("amount")
    raise AssertionError("record_key 不存在：%s" % key)


def difference(decision, key, index=0):
    for item in decision["differences"]:
        if item["record_key"] == key:
            return item
    raise AssertionError("difference 不存在：%s" % key)


# ---------------------------------------------------------------------------
# 正例全链路
# ---------------------------------------------------------------------------
def test_positive_chain_init_decide_assemble(tmp_path, capsys):
    out, matter_path = prepare(tmp_path)
    capsys.readouterr()  # 清掉 init 的人类可读输出
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert validate_document("matter", matter) == []

    before = tree(out)
    rc_decide = decide_cli(out, matter_path)
    decided = json.loads(capsys.readouterr().out)
    assert rc_decide == 0
    assert tree(out) == before, "matter decide 不得写任何文件"
    assert decided["status"] == "staged"
    assert decided["verdict"] == "pass"
    assert decided["exit_code"] == 0
    assert [r["record_count"] for r in decided["results"]] == [16, 16]
    assert [r["summary"]["pass_count"] for r in decided["results"]] == [16, 16]
    assert [r["coordinate_role"] for r in decided["results"]] == ["primary", "contrast"]

    rc_assemble = assemble_cli(out, matter_path)
    payload = json.loads(capsys.readouterr().out)
    assert rc_assemble == 0
    assert payload["status"] == "staged"
    assert payload["record_counts"] == [16, 16]
    assert payload["differences"] == 16
    assert payload["published"] is False

    decision = json.loads((out / DECISION_REL).read_text(encoding="utf-8"))
    assert validate_document("decision", decision) == []
    assert tree(out) == [
        DECISION_REL.as_posix(),
        MATTER_REL.as_posix(),
    ], "输出目录只允许两份 staging 文件"
    assert not (out / (MATTER_ID + ".matter.json")).exists()
    assert not (out / (MATTER_ID + ".decision.json")).exists()

    # 结构：2 × 16 records、16 differences、2 条规则参数差 + 14 条下游差
    assert [len(r["records"]) for r in decision["results"]] == [16, 16]
    assert len(decision["differences"]) == 16
    classes = [item["classification"] for item in decision["differences"]]
    assert classes.count("rule_parameter_changed") == 2
    assert classes.count("downstream_amount_changed") == 14
    primary_keys = [r["record_key"] for r in decision["results"][0]["records"]]
    contrast_keys = [r["record_key"] for r in decision["results"][1]["records"]]
    assert primary_keys == contrast_keys
    assert [d["record_key"] for d in decision["differences"]] == primary_keys
    assert len(set(primary_keys)) == 16

    # 数值来自器官：2022=11880.00 / 2023=9480.00 / 差 −2400.00
    assert record_amount(decision, 0, "tax-result") == "11880.00"
    assert record_amount(decision, 1, "tax-result") == "9480.00"
    assert record_amount(decision, 0, "tax-settlement") == "11880.00"
    assert record_amount(decision, 1, "tax-settlement") == "9480.00"
    assert difference(decision, "tax-result")["delta"] == "-2400.00"
    assert difference(decision, "tax-settlement")["delta"] == "-2400.00"
    assert Decimal(record_amount(decision, 1, "tax-result")) - Decimal(
        record_amount(decision, 0, "tax-result")) == Decimal("-2400.00")
    assert Decimal(decision["differences"][-1]["delta"]) == Decimal(
        money_delta(record_amount(decision, 0, "tax-settlement"),
                    record_amount(decision, 1, "tax-settlement")))

    # 事实/坐标/哈希链
    assert decision["matter_id"] == matter["matter_id"]
    assert decision["matter_sha256"] == matter["content_sha256"]
    assert decision["facts"] == matter["facts"]
    assert decision["facts_sha256"] == facts_sha256(matter["facts"])
    assert decision["coordinates"] == matter["coordinates"]
    assert [r["facts_sha256"] for r in decision["results"]] == [
        decision["facts_sha256"], decision["facts_sha256"]]
    assert decision["integrity"]["artifact_sha256"] == artifact_sha256(decision)
    assert decision["content_sha256"] == content_sha256(decision)

    # 适用性
    assert decision["applicability"]["primary"]["adopted"] is True
    assert decision["applicability"]["primary"]["selection_reason"]
    assert decision["applicability"]["contrast"]["adopted"] is False
    assert decision["applicability"]["contrast"]["not_adopted_reason"]
    assert "not_adopted_reason" not in decision["applicability"]["primary"]

    # 完整性 / 复算 / stale / staging
    assert decision["integrity"]["scope"] == "artifact_bytes_only"
    assert decision["integrity"]["asserts_correctness"] is False
    assert decision["recompute"] == {
        "scope": "independent_rerun", "status": "not_run"}
    assert decision["stale"]["based_on_matter_sha256"] == matter["content_sha256"]
    assert decision["stale"]["is_stale"] == matter["stale"]["is_stale"]
    assert decision["storage"] == {
        "staging_dir": ".staging",
        "file_name": MATTER_ID + ".decision.json",
    }
    assert all(record["basis_ref"]["status"] == "verified"
               for result in decision["results"]
               for record in result["records"])


def test_positive_chain_is_byte_deterministic(tmp_path):
    draft = sample_draft()
    out1, _ = prepare(tmp_path / "a", draft)
    out2, _ = prepare(tmp_path / "b", draft)
    assert assemble_cli(out1, out1 / MATTER_REL) == 0
    assert assemble_cli(out2, out2 / MATTER_REL) == 0
    assert (out1 / MATTER_REL).read_bytes() == (out2 / MATTER_REL).read_bytes()
    assert (out1 / DECISION_REL).read_bytes() == (out2 / DECISION_REL).read_bytes()

    first = (out1 / DECISION_REL).read_bytes()
    assert assemble_cli(out1, out1 / MATTER_REL) == 0
    assert (out1 / DECISION_REL).read_bytes() == first


def test_organ_is_the_number_source(tmp_path, monkeypatch):
    """直接把器官输出当来源：独立调用得到 11880.00 / 9480.00。"""
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    basis = Basis.from_json(str(BASIS))
    pack = get("income-tax")
    amounts = []
    for year in (2022, 2023):
        findings = tuple(pack.evaluate(subject_from_facts(matter["facts"], year), basis))
        result = next(f for f in findings if f.rule_id == "tax.result")
        amounts.append(result.evidence["annual_tax"])
    assert amounts == ["11880.00", "9480.00"]
    assert Decimal(amounts[1]) - Decimal(amounts[0]) == Decimal("-2400.00")


def test_assembler_consumes_organ_output_not_constants(tmp_path, monkeypatch):
    """哨兵替换器官 annual_tax → decision 金额必须跟着变，证明未写死。"""
    out, matter_path = prepare(tmp_path)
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
    assert assemble_cli(out, matter_path) == 0
    decision = json.loads((out / DECISION_REL).read_text(encoding="utf-8"))
    assert record_amount(decision, 0, "tax-settlement") == "777.00"
    assert record_amount(decision, 1, "tax-result") == "777.00"
    assert validate_document("decision", decision) == []


def test_each_command_calls_organ_once_per_coordinate(tmp_path, monkeypatch):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    basis = Basis.from_json(str(BASIS))
    real = get("income-tax")
    calls = []

    def counting_evaluate(subject, basis_arg):
        calls.append(copy.deepcopy(subject))
        return real.evaluate(subject, basis_arg)

    fake = SimpleNamespace(
        slug=real.slug, version=real.version, evaluate=counting_evaluate)
    monkeypatch.setattr(r2d, "get", lambda slug: fake)

    payload, code = r2d.decide(matter, basis)
    assert code == 0 and payload["verdict"] == "pass"
    assert len(calls) == 2, "matter decide 必须每个坐标只调用一次器官"
    first, second = calls
    assert (first["year"], second["year"]) == (2022, 2023)
    first.pop("year")
    second.pop("year")
    assert first == second, "两个坐标的 subject 除 year 外必须完全相同"

    calls.clear()
    decision, code = r2d.assemble(matter, basis)
    assert code == 0 and decision["status"] == "staged"
    assert len(calls) == 2, "decision assemble 必须每个坐标只调用一次器官"


# ---------------------------------------------------------------------------
# 阻断 pending（1，无确定结论）
# ---------------------------------------------------------------------------
def test_blocking_pending_blocks_without_definite_conclusion(tmp_path, capsys):
    draft = sample_draft()
    draft["pending"] = [{
        "pending_id": "P-1",
        "description": "待补工资条原件",
        "blocking": True,
        "status": "open",
    }]
    out, matter_path = prepare(tmp_path, draft)
    capsys.readouterr()  # 清掉 init 的人类可读输出

    rc = decide_cli(out, matter_path)
    decided = json.loads(capsys.readouterr().out)
    assert rc == 1
    assert decided["status"] == "blocked"
    assert decided["verdict"] == "blocked"
    for result in decided["results"]:
        assert result["verdict"] == "blocked"
        assert result["summary"]["pass_count"] == 0
        assert result["summary"]["fail_count"] == 0
        assert result["summary"]["blocked_count"] == 16

    rc = assemble_cli(out, matter_path)
    payload = json.loads(capsys.readouterr().out)
    assert rc == 1
    assert payload["status"] == "blocked"
    decision = json.loads((out / DECISION_REL).read_text(encoding="utf-8"))
    assert validate_document("decision", decision) == []
    assert decision["status"] == "blocked"
    assert decision["pending"] == draft["pending"]
    for result in decision["results"]:
        assert result["verdict"] == "blocked"
        assert result["summary"]["blocked_count"] == 16
        assert all(record["verdict"] == "blocked" for record in result["records"])
        assert all("amount" not in record for record in result["records"])
    assert all(item["classification"] == "unchanged"
               for item in decision["differences"])
    assert all("delta" not in item for item in decision["differences"])


# ---------------------------------------------------------------------------
# 输入门（2）：直接篡改 staging matter 后重算哈希，隔离 schema/哈希因素
# ---------------------------------------------------------------------------
def _matter_mutations():
    def drop_date(matter):
        matter["event"].pop("event_date")

    def drop_region(matter):
        matter["event"].pop("region")

    def one_coordinate(matter):
        matter["coordinates"] = matter["coordinates"][:1]

    def same_coordinates(matter):
        matter["coordinates"] = [copy.deepcopy(matter["coordinates"][0]),
                                 copy.deepcopy(matter["coordinates"][0])]

    def year_2027(matter):
        matter["coordinates"][1]["year"] = 2027
        matter["coordinates"][1]["ruleset"]["pack_file"] = "ruleset-2027.json"

    def primary_mismatch(matter):
        matter["coordinates"][0]["year"] = 2023

    def invalid_amount(matter):
        matter["facts"][0]["value"] = "20000"

    return [
        ("missing-event-date", drop_date),
        ("missing-region", drop_region),
        ("one-coordinate", one_coordinate),
        ("identical-coordinates", same_coordinates),
        ("unknown-year-2027", year_2027),
        ("primary-mismatch", primary_mismatch),
        ("invalid-fact-value", invalid_amount),
    ]


@pytest.mark.parametrize("name,mutate", _matter_mutations(),
                         ids=[m[0] for m in _matter_mutations()])
def test_decide_input_gates_return_2(tmp_path, name, mutate):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    mutate(matter)
    reseal(matter)
    write_json(matter_path, matter)
    rc = decide_cli(out, matter_path)
    assert rc == 2, name


def test_decide_rejects_tampered_content_hash(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    matter["facts"][0]["value"] = "21000.00"
    write_json(matter_path, matter)  # 不重算哈希
    assert decide_cli(out, matter_path) == 3


def test_decide_rejects_ruleset_sha_mismatch(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    matter["coordinates"][0]["ruleset"]["pack_sha256"] = "0" * 64
    reseal(matter)
    write_json(matter_path, matter)
    assert decide_cli(out, matter_path) == 3


def test_decide_rejects_unknown_pack_id(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    matter["coordinates"][1]["ruleset"]["pack_id"] = "labor-entitlement"
    reseal(matter)
    write_json(matter_path, matter)
    assert decide_cli(out, matter_path) == 3


# ---------------------------------------------------------------------------
# 条文库（--basis）负例
# ---------------------------------------------------------------------------
def test_decide_requires_explicit_basis(tmp_path, capsys):
    out, matter_path = prepare(tmp_path)
    rc = cli.main([
        "matter", "decide", "--matter", str(matter_path),
        "--out", str(out),
    ])
    assert rc == 2
    assert "--basis" in capsys.readouterr().err


def test_decide_rejects_missing_basis_file(tmp_path):
    out, matter_path = prepare(tmp_path)
    rc = cli.main([
        "matter", "decide", "--matter", str(matter_path),
        "--basis", str(tmp_path / "no-such-basis.json"), "--out", str(out),
    ])
    assert rc == 2


def test_decide_rejects_malformed_basis(tmp_path):
    out, matter_path = prepare(tmp_path)
    clause = {"clause_id": "dup", "path": "示例/第一条", "version": "2026-10-07"}
    bad = write_json(tmp_path / "dup-basis.json",
                     {"version": "2026-10-07", "clauses": [clause, clause]})
    rc = cli.main([
        "matter", "decide", "--matter", str(matter_path),
        "--basis", str(bad), "--out", str(out),
    ])
    assert rc == 2


def test_decide_rejects_basis_version_mismatch(tmp_path):
    out, matter_path = prepare(tmp_path)
    bad = write_json(tmp_path / "old-basis.json",
                     {"version": "0", "clauses": []})
    rc = cli.main([
        "matter", "decide", "--matter", str(matter_path),
        "--basis", str(bad), "--out", str(out),
    ])
    assert rc == 3


# ---------------------------------------------------------------------------
# decision 契约自检：accepted/final 与 pending+pass 必须 3
# ---------------------------------------------------------------------------
def test_contract_rejects_accepted_and_final(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert assemble_cli(out, matter_path) == 0
    decision = json.loads((out / DECISION_REL).read_text(encoding="utf-8"))
    for status in ("accepted", "final"):
        mutated = copy.deepcopy(decision)
        mutated["status"] = status
        reseal(mutated)
        assert validate_document("decision", mutated) != []
        with pytest.raises(R2ContractError) as excinfo:
            r2d.validate_decision(mutated, matter)
        assert excinfo.value.exit_code == 3


def test_contract_rejects_pending_basis_with_definite_verdict(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert assemble_cli(out, matter_path) == 0
    decision = json.loads((out / DECISION_REL).read_text(encoding="utf-8"))
    mutated = copy.deepcopy(decision)
    mutated["results"][0]["records"][0]["basis_ref"]["status"] = "pending"
    assert mutated["results"][0]["records"][0]["verdict"] == "pass"
    reseal(mutated)
    assert validate_document("decision", mutated) != []
    with pytest.raises(R2ContractError) as excinfo:
        r2d.validate_decision(mutated, matter)
    assert excinfo.value.exit_code == 3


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


def test_matter_init_is_registered_with_help():
    parser = cli.build_parser()
    matter = _command_parser(parser, "matter")
    assert "init" in matter.format_help() and "decide" in matter.format_help()
    init_help = _nested_help(matter, "init")
    assert "--request" in init_help and "--out" in init_help and "--json" in init_help


def test_decision_assemble_is_registered_with_help():
    parser = cli.build_parser()
    decision = _command_parser(parser, "decision")
    assert "assemble" in decision.format_help()
    assemble_help = _nested_help(decision, "assemble")
    assert "--matter" in assemble_help and "--basis" in assemble_help
    assert "--out" in assemble_help and "--json" in assemble_help


def test_decide_and_assemble_without_subcommand_return_2():
    assert cli.main(["matter"]) == 2
    assert cli.main(["decision"]) == 2