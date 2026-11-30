"""R2.2a 第二核心域 ``labor-entitlement``（经济补偿切片）与领域适配器负控。

覆盖 ``docs/r2-labor-slice.md`` 的本批验收项：

* 正例：上海 2026 / 北京 2026 同一事实卡 → 360713.50 / 348958.00，
  ``delta = -11755.50``；staging 三件 + 发布三件套；字节可复现。
* A 跨域混算：两坐标 pack_id 混用 → 3（不取第一个）；判定书混入它域记录 → 3。
* B pending：440000/2026（``status=pending``）作主/对照 → decide/assemble 2，
  verify 不得 matched，无金额、无确定结论。
* C 伪条款：labor 条文库缺 ``LCL-47`` → 2；``basis_ref.status=pending`` + ``pass``
  → schema/契约拒绝 3。
* D 规则包身份：改 ``pack_sha256`` / ``pack_file`` / ``pack_version`` → 3，
  且不按“最新年”覆盖。
* E 缺事实：删 ``FACT-TERMINATE-DATE`` 或全部 ``FACT-WAGE-*`` → 2，无 decision。
* F income-tax 回归：R2.1 样例与三件套字节、16/16、11880/9480/-2400、32/32。
* G 确定性：同一 matter 双跑三件套字节一致，无绝对路径/时间戳。
"""

import copy
import hashlib
import json
import re
import sys
from decimal import Decimal
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from clauseproof import cli  # noqa: E402
import clauseproof.r2.decision as r2d  # noqa: E402
from clauseproof.r2 import R2ContractError  # noqa: E402
from clauseproof.r2.canon import artifact_sha256, content_sha256  # noqa: E402
from clauseproof.r2.matter import load_matter, pack_id_of  # noqa: E402
from clauseproof.r2.schema import validate_document  # noqa: E402

LAB_DIR = ROOT / "samples" / "r2-labor"
LAB_DRAFT = LAB_DIR / "matter.labor.json"
LAB_BASIS = (SRC / "clauseproof" / "packs" / "labor-entitlement"
             / "data" / "clauses.json")
TAX_SAMPLE = ROOT / "samples" / "r2-contract" / "matter.example.json"
TAX_BASIS = SRC / "clauseproof" / "packs" / "income-tax" / "data" / "clauses.json"

LAB_ID = "M-2026-LAB-001"
TAX_ID = "M-2022-IT-001"
LAB_MATTER_REL = Path(".staging") / (LAB_ID + ".matter.json")
LAB_DECISION_REL = Path(".staging") / (LAB_ID + ".decision.json")
LAB_VERIFY_REL = Path(".staging") / (LAB_ID + ".verify.json")

#: R2.1 income-tax 回归基线（R2.2a 重构前后逐字节一致）。
#:
#: 样例 ``samples/r2-contract/matter.example.json`` 在 ``.gitattributes`` 里是
#: ``text=auto eol=lf``，同一份文本有两种落盘口径（**两种都必须被接受**）：
#:
#: * ``TAX_SAMPLE_RAW_SHA_CRLF`` = ``0bb579a5…``（3292 字节）：Windows 本机工作树
#:   的 CRLF 形态，即 R2.2a 审计基线 §1 记录的实测值；
#: * ``TAX_SAMPLE_LF_SHA`` = ``d19aeaab…``（3167 字节）：干净 checkout / git blob
#:   的 LF 形态；样例本身已带 ``storage`` + ``content_sha256``，因此它与
#:   ``matter init`` 产物 ``M-2022-IT-001.matter.json`` 逐字节相同。
#:
#: 断言因此比较**换行归一后**的字节（跨平台不变），原始字节只作“仅这两种形态”
#: 的白名单校验；不得把某一平台的原始字节哈希写死。
TAX_SAMPLE_RAW_SHA_CRLF = (
    "0bb579a591b23a7423a81b9f45c229d5e8863caaf5240686f67eb756ee8b9d42")
TAX_SAMPLE_LF_SHA = (
    "d19aeaab1a7c6d625d979ab595b6ce955a15f65ab126ce40c6d0d82eab180964")
TAX_SAMPLE_RAW_SHAS = frozenset({TAX_SAMPLE_RAW_SHA_CRLF, TAX_SAMPLE_LF_SHA})
TAX_MATTER_CONTENT_SHA = (
    "89ad702fe297aa05e3230ca596e7ab8dfd752788ebf4918ed43696f0fd22aa76")
TAX_ARTIFACT_SHA = {
    "matter": "d19aeaab1a7c6d625d979ab595b6ce955a15f65ab126ce40c6d0d82eab180964",
    "decision": "4726723a1551aaeebba00359224d944d31da8e9a8c6ad7f0e9ddc51ac59fb018",
    "verify": "47e5a1366e2d13b1bca75aafa9635778d02cfe8dd47c2436e9d581b20f1c54d0",
}


# ---------------------------------------------------------------------------
# 辅助
# ---------------------------------------------------------------------------
def draft_of(path):
    draft = json.loads(path.read_text(encoding="utf-8"))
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


def init(out, draft, request_name="request.json"):
    parent = Path(out).parent
    parent.mkdir(parents=True, exist_ok=True)
    request = write_json(parent / request_name, draft)
    return cli.main(["matter", "init", "--request", str(request),
                     "--out", str(out), "--json"])


def run_cli(out, *args):
    return cli.main([*args, "--out", str(out), "--json"])


def prepare(tmp_path, draft=None, out_name="out"):
    draft = draft_of(LAB_DRAFT) if draft is None else draft
    out = Path(tmp_path) / out_name
    assert init(out, draft) == 0
    return out, out / LAB_MATTER_REL


def decide(out, matter_path, basis=LAB_BASIS):
    return run_cli(out, "matter", "decide", "--matter", str(matter_path),
                   "--basis", str(basis))


def assemble(out, matter_path, basis=LAB_BASIS):
    return run_cli(out, "decision", "assemble", "--matter", str(matter_path),
                   "--basis", str(basis))


def verify(out, matter_path, basis=LAB_BASIS, decision=None):
    extra = ["--decision", str(decision)] if decision else []
    return run_cli(out, "decision", "verify", "--matter", str(matter_path),
                   "--basis", str(basis), *extra)


def full_chain(tmp_path, out_name="out"):
    out, matter_path = prepare(tmp_path, out_name=out_name)
    assert decide(out, matter_path) == 0
    assert assemble(out, matter_path) == 0
    assert verify(out, matter_path) == 0
    return out, matter_path


# ---------------------------------------------------------------------------
# 正例：数值、记录锚点、差异、适用性、发布
# ---------------------------------------------------------------------------
def test_labor_chain_produces_expected_amounts_and_difference(tmp_path, capsys):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert matter["matter_id"] == LAB_ID
    assert matter["event"] == {"event_date": "2026-06-30", "region": "310000"}
    assert validate_document("matter", matter) == []
    assert pack_id_of(matter) == "labor-entitlement"
    capsys.readouterr()

    before = tree(out)
    assert decide(out, matter_path) == 0
    decided = json.loads(capsys.readouterr().out)
    assert tree(out) == before, "matter decide 不得写任何文件"
    assert decided["status"] == "staged"
    assert decided["verdict"] == "pass"
    assert [r["record_count"] for r in decided["results"]] == [1, 1]
    assert [r["coordinate_role"] for r in decided["results"]] == [
        "primary", "contrast"]

    assert assemble(out, matter_path) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["status"] == "staged"
    assert payload["record_counts"] == [1, 1]
    assert payload["differences"] == 1
    assert payload["published"] is False

    decision = json.loads((out / LAB_DECISION_REL).read_text(encoding="utf-8"))
    assert validate_document("decision", decision) == []
    assert decision["status"] == "staged"
    assert decision["recompute"] == {"scope": "independent_rerun",
                                     "status": "not_run"}

    # 2 × 1 条记录；record_key 用 safeId
    assert [len(r["records"]) for r in decision["results"]] == [1, 1]
    primary_record = decision["results"][0]["records"][0]
    contrast_record = decision["results"][1]["records"][0]
    assert primary_record["record_key"] == "labor_severance"
    assert contrast_record["record_key"] == "labor_severance"
    assert primary_record["organ_record_id"] == "labor.severance@LCL-40"
    assert primary_record["verdict"] == "pass"
    assert primary_record["amount"] == "360713.50"
    assert contrast_record["amount"] == "348958.00"

    # 记录锚点：LCL-40 + 条文库版本/状态
    basis_ref = primary_record["basis_ref"]
    assert basis_ref["clause_id"] == "LCL-40"
    assert basis_ref["path"].startswith("中华人民共和国劳动合同法")
    assert basis_ref["version"] == "2026-10-13"
    assert basis_ref["status"] == "verified"
    assert set(primary_record["evidence"]["basis_ids"]) == {"LCL-40", "LCL-47"}
    assert primary_record["evidence"]["formula"] == "N+1"
    assert primary_record["evidence"]["years_used"] == "8.5"
    assert primary_record["evidence"]["basis_wage"] == "37731.00"

    # 算式可复算
    calculation = primary_record["calculation"]
    assert calculation["result"] == "360713.50"
    assert calculation["substitution"] == "37731.00 × 8.5 + 40000.00 = 360713.50"

    # 差异：下游金额差 + 参数变更 + 社平/三倍封顶/8.5 年
    assert len(decision["differences"]) == 1
    difference = decision["differences"][0]
    assert difference["record_key"] == "labor_severance"
    assert difference["classification"] == "downstream_amount_changed"
    assert difference["cause"]["kind"] == "rule_parameter_changed"
    assert difference["primary"]["amount"] == "360713.50"
    assert difference["contrast"]["amount"] == "348958.00"
    assert difference["delta"] == "-11755.50"
    assert Decimal(difference["contrast"]["amount"]) - Decimal(
        difference["primary"]["amount"]) == Decimal("-11755.50")
    explanation = difference["cause"]["explanation"]
    for token in ("社平工资", "三倍封顶", "8.5", "37731.00", "36348.00", "11755.50"):
        assert token in explanation
    assert "非输入事实被改动" in explanation
    for side, pack_file in (("primary_basis", "ruleset-310000-2026.json"),
                            ("contrast_basis", "ruleset-110000-2026.json")):
        ref = difference["cause"][side]
        assert ref["clause_id"] == "LCL-47"
        assert ref["version"] == "2026-10-13"
        assert ref["status"] == "verified"
        assert pack_file in ref["path"]

    # 适用性：主 adopted；对照仅作地区对照
    applicability = decision["applicability"]
    assert applicability["primary"]["adopted"] is True
    assert "not_adopted_reason" not in applicability["primary"]
    assert applicability["contrast"]["adopted"] is False
    assert ("北京坐标仅作地区对照，不适用于上海事件"
            in applicability["contrast"]["not_adopted_reason"])

    # 事实哈希跨坐标一致（事实卡不放地区/年度）
    assert decision["facts_sha256"] == decision["results"][0]["facts_sha256"] == \
        decision["results"][1]["facts_sha256"]

    # verify：matched、2/2、发布三件套、staging 三件保留
    assert verify(out, matter_path) == 0
    result = json.loads(capsys.readouterr().out)
    assert result["outcome"] == "matched"
    assert result["exit_code"] == 0
    assert result["recompute_status"] == "matched"
    assert result["records_compared"] == 2
    assert result["records_matched"] == 2
    assert result["coordinate_amounts"] == ["360713.50", "348958.00"]
    assert result["published"] is True
    assert sorted(result["published_files"]) == sorted([
        LAB_ID + ".matter.json", LAB_ID + ".decision.json",
        LAB_ID + ".verify.json"])

    staging = out / ".staging"
    assert sorted(p.name for p in staging.iterdir()) == sorted([
        LAB_ID + ".matter.json", LAB_ID + ".decision.json",
        LAB_ID + ".verify.json"])
    verify_doc = json.loads((out / (LAB_ID + ".verify.json")).read_text(
        encoding="utf-8"))
    assert validate_document("decision-verify", verify_doc) == []
    assert verify_doc["numbers_source"] == "recomputed_from_matter_facts"
    assert verify_doc["trusted_decision_numbers"] is False
    published_decision = json.loads((out / (LAB_ID + ".decision.json")).read_text(
        encoding="utf-8"))
    assert published_decision["status"] == "staged"


def test_checked_in_sample_artifacts_are_reproducible(tmp_path):
    """仓内发布三件套必须能被同一 matter 从代码重跑到逐字节一致。"""
    out, _matter_path = full_chain(tmp_path)
    for name in (LAB_ID + ".matter.json", LAB_ID + ".decision.json",
                 LAB_ID + ".verify.json"):
        assert (out / name).read_bytes() == (LAB_DIR / name).read_bytes(), name


# ---------------------------------------------------------------------------
# A 跨域混算 → 3
# ---------------------------------------------------------------------------
def test_mixed_pack_ids_across_coordinates_is_contract_violation(tmp_path, capsys):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    matter["coordinates"][1]["ruleset"] = {
        "pack_id": "income-tax",
        "pack_version": "2026-10-07",
        "pack_file": "ruleset-2026.json",
        "pack_sha256": "0" * 64,
    }
    reseal(matter)
    write_json(matter_path, matter)
    capsys.readouterr()
    assert decide(out, matter_path) == 3
    assert "pack_id" in capsys.readouterr().err


def test_labor_draft_with_tax_coordinate_is_rejected_at_init(tmp_path):
    draft = draft_of(LAB_DRAFT)
    draft["coordinates"][1]["ruleset"]["pack_id"] = "income-tax"
    out = Path(tmp_path) / "out"
    assert init(out, draft) == 3
    assert not (out / ".staging").exists()


def test_unknown_pack_id_for_both_coordinates_is_rejected(tmp_path):
    draft = draft_of(LAB_DRAFT)
    for coordinate in draft["coordinates"]:
        coordinate["ruleset"]["pack_id"] = "ghg-ledger"
    out = Path(tmp_path) / "out"
    assert init(out, draft) == 3
    assert not (out / ".staging").exists()


def test_labor_decision_rejects_foreign_tax_record(tmp_path, capsys):
    out, matter_path = prepare(tmp_path)
    assert assemble(out, matter_path) == 0
    capsys.readouterr()
    decision_path = out / LAB_DECISION_REL
    decision = json.loads(decision_path.read_text(encoding="utf-8"))
    # “labor 书里塞 tax.* 记录” → 契约违约（不是简单 mismatch）
    assert decision["results"][0]["records"][0]["organ_record_id"].startswith("labor.")
    decision["results"][0]["records"][0]["organ_record_id"] = "tax.result"
    decision["results"][1]["records"][0]["organ_record_id"] = "tax.result"
    reseal(decision)
    forged = write_json(Path(tmp_path) / "forged.decision.json", decision)
    assert verify(out, matter_path, decision=forged) == 3
    result = json.loads(capsys.readouterr().out)
    assert "跨域记录" in result["message"]
    assert result["outcome"] == "contract_violation"
    assert not (out / (LAB_ID + ".verify.json")).exists()


def test_tax_decision_rejects_foreign_labor_record(tmp_path, capsys):
    """反向：income-tax 判定书里塞 labor.* 记录 → 3。"""
    draft = draft_of(TAX_SAMPLE)
    out = Path(tmp_path) / "tax"
    assert init(out, draft) == 0
    matter_path = out / ".staging" / (TAX_ID + ".matter.json")
    assert assemble(out, matter_path, TAX_BASIS) == 0
    capsys.readouterr()
    decision_path = out / ".staging" / (TAX_ID + ".decision.json")
    decision = json.loads(decision_path.read_text(encoding="utf-8"))
    decision["results"][0]["records"][0]["organ_record_id"] = "labor.severance@LCL-40"
    reseal(decision)
    forged = write_json(Path(tmp_path) / "forged-tax.decision.json", decision)
    assert verify(out, matter_path, TAX_BASIS, decision=forged) == 3
    assert "跨域记录" in json.loads(capsys.readouterr().out)["message"]


# ---------------------------------------------------------------------------
# B pending 地区×年度 → 2 / 不 matched / 无金额
# ---------------------------------------------------------------------------
def pending_draft(primary_region="440000", contrast_region="310000"):
    draft = draft_of(LAB_DRAFT)
    draft["event"]["region"] = primary_region
    files = {
        "310000": ("ruleset-310000-2026.json",
                   "18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18"),
        "110000": ("ruleset-110000-2026.json",
                   "2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9"),
        "440000": ("ruleset-440000-2026.json",
                   "88810fc97f19023af9a65428848215864589f2ac6317b3c5c77365b8c9316ef7"),
    }
    for index, region in enumerate((primary_region, contrast_region)):
        pack_file, sha = files[region]
        draft["coordinates"][index] = {
            "year": 2026,
            "region": region,
            "ruleset": {"pack_id": "labor-entitlement",
                        "pack_version": "2026-10-13",
                        "pack_file": pack_file,
                        "pack_sha256": sha},
        }
    return draft


@pytest.mark.parametrize("primary,contrast", [
    ("440000", "310000"),
    ("310000", "440000"),
])
def test_pending_region_is_gated_without_amount(tmp_path, capsys, primary, contrast):
    out, matter_path = prepare(tmp_path, pending_draft(primary, contrast))
    capsys.readouterr()

    assert decide(out, matter_path) == 2
    err = capsys.readouterr().err
    assert "输入不合法" in err
    assert "pending" in err or "尚未核对" in err or "门控" in err

    assert assemble(out, matter_path) == 2
    assert not (out / LAB_DECISION_REL).exists()
    # verify 不得 matched：用一个自洽但不属于本案的 decision 也不能绕过门控
    assert verify(out, matter_path, decision=LAB_DIR / (LAB_ID + ".decision.json")) == 2
    assert not (out / (LAB_ID + ".verify.json")).exists()


# ---------------------------------------------------------------------------
# C 伪条款 → 2 / 3
# ---------------------------------------------------------------------------
def test_labor_basis_without_article_47_is_rejected(tmp_path, capsys):
    basis = json.loads(LAB_BASIS.read_text(encoding="utf-8"))
    basis["clauses"] = [c for c in basis["clauses"] if c["clause_id"] != "LCL-47"]
    partial = write_json(Path(tmp_path) / "basis-no-47.json", basis)
    out, matter_path = prepare(tmp_path)
    capsys.readouterr()

    assert decide(out, matter_path, basis=partial) == 2
    assert assemble(out, matter_path, basis=partial) == 2
    assert not (out / LAB_DECISION_REL).exists()


def test_labor_pending_basis_with_pass_verdict_is_rejected(tmp_path):
    out, matter_path = prepare(tmp_path)
    matter = load_matter(str(matter_path))
    assert assemble(out, matter_path) == 0
    decision = json.loads((out / LAB_DECISION_REL).read_text(encoding="utf-8"))
    mutated = copy.deepcopy(decision)
    record = mutated["results"][0]["records"][0]
    assert record["verdict"] == "pass"
    record["basis_ref"]["status"] = "pending"
    reseal(mutated)
    assert validate_document("decision", mutated) != []
    with pytest.raises(R2ContractError) as excinfo:
        r2d.validate_decision(mutated, matter)
    assert excinfo.value.exit_code == 3


# ---------------------------------------------------------------------------
# D 规则包身份 → 3
# ---------------------------------------------------------------------------
@pytest.mark.parametrize("field,value", [
    ("pack_sha256", "0" * 64),
    ("pack_file", "ruleset-310000-2025.json"),
    ("pack_version", "2026-10-09"),
])
def test_labor_pack_identity_tamper_is_contract_violation(tmp_path, field, value):
    draft = draft_of(LAB_DRAFT)
    draft["coordinates"][0]["ruleset"][field] = value
    out = Path(tmp_path) / "out"
    assert init(out, draft) == 3
    assert not (out / ".staging").exists()


@pytest.mark.parametrize("field,value", [
    ("pack_sha256", "0" * 64),
    ("pack_file", "ruleset-310000-2025.json"),
    ("pack_version", "2026-10-09"),
])
def test_labor_pack_identity_tamper_after_init_is_contract_violation(
        tmp_path, field, value):
    out, matter_path = prepare(tmp_path)
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    matter["coordinates"][0]["ruleset"][field] = value
    reseal(matter)
    write_json(matter_path, matter)
    assert decide(out, matter_path) == 3
    assert assemble(out, matter_path) == 3


def test_labor_ruleset_is_not_taken_from_latest_year(tmp_path, capsys):
    """对照坐标 2025 不得被“最新年”2026 覆盖：身份按坐标逐字节核对。"""
    draft = draft_of(LAB_DRAFT)
    draft["coordinates"][1] = {
        "year": 2025,
        "region": "110000",
        "ruleset": {
            "pack_id": "labor-entitlement",
            "pack_version": "2026-10-13",
            "pack_file": "ruleset-110000-2025.json",
            "pack_sha256": "34bf0cff8ec7130481a386bf890ad710f77a3df87021fdd407814ecb9fe96c75",
        },
    }
    out = Path(tmp_path) / "out"
    assert init(out, draft) == 0
    matter_path = out / LAB_MATTER_REL
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert matter["coordinates"][1]["ruleset"]["pack_file"] == \
        "ruleset-110000-2025.json"
    capsys.readouterr()

    assert decide(out, matter_path) == 0
    assert assemble(out, matter_path) == 0
    decision = json.loads((out / LAB_DECISION_REL).read_text(encoding="utf-8"))
    assert decision["results"][1]["ruleset"]["pack_file"] == \
        "ruleset-110000-2025.json"
    assert decision["results"][1]["ruleset"]["pack_sha256"] == \
        "34bf0cff8ec7130481a386bf890ad710f77a3df87021fdd407814ecb9fe96c75"
    # 2025 北京社平 11937.00 → 封顶基数 35811.00，金额与 2026 北京不同
    assert decision["results"][1]["records"][0]["evidence"]["basis_wage"] == \
        "35811.00"
    assert verify(out, matter_path) == 0


# ---------------------------------------------------------------------------
# E 缺事实 → 2，无 decision
# ---------------------------------------------------------------------------
@pytest.mark.parametrize("removed", [
    ("FACT-TERMINATE-DATE",),
    tuple("FACT-WAGE-%02d" % n for n in range(1, 13)),
])
def test_missing_labor_facts_are_gated_without_decision(tmp_path, capsys, removed):
    draft = draft_of(LAB_DRAFT)
    draft["facts"] = [f for f in draft["facts"] if f["fact_id"] not in removed]
    out, matter_path = prepare(tmp_path, draft)
    capsys.readouterr()

    assert decide(out, matter_path) == 2
    assert "事实卡缺少 labor-entitlement 必需事实" in capsys.readouterr().err
    assert assemble(out, matter_path) == 2
    assert not (out / LAB_DECISION_REL).exists()


def test_missing_termination_ground_is_gated(tmp_path):
    draft = draft_of(LAB_DRAFT)
    draft["facts"] = [f for f in draft["facts"]
                      if f["fact_id"] != "FACT-TERMINATION-GROUND"]
    out, matter_path = prepare(tmp_path, draft)
    assert decide(out, matter_path) == 2
    assert assemble(out, matter_path) == 2
    assert not (out / LAB_DECISION_REL).exists()


def test_labor_fact_kind_mismatch_is_gated(tmp_path):
    draft = draft_of(LAB_DRAFT)
    for fact in draft["facts"]:
        if fact["fact_id"] == "FACT-SERVICE-YEARS":
            fact["kind"] = "amount"
            fact["unit"] = "CNY"
            fact["value"] = "8.50"
    out, matter_path = prepare(tmp_path, draft)
    assert decide(out, matter_path) == 2


# ---------------------------------------------------------------------------
# F income-tax 回归（硬门）
# ---------------------------------------------------------------------------
def _sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def _sha256_lf(path):
    """换行归一（CRLF→LF）后的 sha256：与 checkout 平台无关。"""
    return hashlib.sha256(
        Path(path).read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def test_income_tax_sample_bytes_unchanged():
    """样例文本未被改动：原始字节只能是 CRLF/LF 两种口径，归一后必须是 LF 哈希。"""
    raw = Path(TAX_SAMPLE).read_bytes()
    raw_digest = hashlib.sha256(raw).hexdigest()
    assert raw_digest in TAX_SAMPLE_RAW_SHAS, (
        "样例原始字节只允许两种行尾口径：CRLF %s（Windows 本机工作树）/ "
        "LF %s（干净 checkout），实为 %s"
        % (TAX_SAMPLE_RAW_SHA_CRLF, TAX_SAMPLE_LF_SHA, raw_digest))
    assert _sha256_lf(TAX_SAMPLE) == TAX_SAMPLE_LF_SHA


def test_income_tax_regression_values_and_bytes(tmp_path, capsys):
    out = Path(tmp_path) / "tax"
    assert init(out, draft_of(TAX_SAMPLE)) == 0
    matter_path = out / ".staging" / (TAX_ID + ".matter.json")
    matter = json.loads(matter_path.read_text(encoding="utf-8"))
    assert matter["content_sha256"] == TAX_MATTER_CONTENT_SHA
    capsys.readouterr()

    assert decide(out, matter_path, TAX_BASIS) == 0
    decided = json.loads(capsys.readouterr().out)
    assert [r["record_count"] for r in decided["results"]] == [16, 16]
    assert [r["summary"]["pass_count"] for r in decided["results"]] == [16, 16]

    assert assemble(out, matter_path, TAX_BASIS) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["record_counts"] == [16, 16]
    assert payload["differences"] == 16

    decision = json.loads((out / ".staging" / (TAX_ID + ".decision.json"))
                          .read_text(encoding="utf-8"))
    amounts = {}
    for result in decision["results"]:
        for record in result["records"]:
            if record["record_key"] in ("tax-result", "tax-settlement"):
                amounts[(result["coordinate_index"], record["record_key"])] = \
                    record["amount"]
    assert amounts[(0, "tax-result")] == "11880.00"
    assert amounts[(1, "tax-result")] == "9480.00"
    assert amounts[(0, "tax-settlement")] == "11880.00"
    assert amounts[(1, "tax-settlement")] == "9480.00"
    classes = [item["classification"] for item in decision["differences"]]
    assert classes.count("rule_parameter_changed") == 2
    assert classes.count("downstream_amount_changed") == 14
    assert all(item["delta"] == "-2400.00" for item in decision["differences"]
               if item["record_key"] in ("tax-result", "tax-settlement"))

    assert verify(out, matter_path, TAX_BASIS) == 0
    result = json.loads(capsys.readouterr().out)
    assert result["outcome"] == "matched"
    assert result["records_compared"] == result["records_matched"] == 32
    assert result["coordinate_amounts"] == ["11880.00", "9480.00"]

    # 三件套字节与 R2.2a 重构前基线一致
    assert _sha256_file(out / (TAX_ID + ".matter.json")) == TAX_ARTIFACT_SHA["matter"]
    assert _sha256_file(out / (TAX_ID + ".decision.json")) == \
        TAX_ARTIFACT_SHA["decision"]
    assert _sha256_file(out / (TAX_ID + ".verify.json")) == TAX_ARTIFACT_SHA["verify"]


# ---------------------------------------------------------------------------
# G 确定性：字节一致、无时间戳/绝对路径
# ---------------------------------------------------------------------------
def test_labor_chain_is_byte_deterministic(tmp_path):
    first, _ = full_chain(tmp_path / "a", "out")
    second, _ = full_chain(tmp_path / "b", "out")
    for name in (LAB_ID + ".matter.json", LAB_ID + ".decision.json",
                 LAB_ID + ".verify.json"):
        assert (first / name).read_bytes() == (second / name).read_bytes(), name

    # 同一 out 连跑 verify 不改变字节（幂等）
    baseline = (first / (LAB_ID + ".verify.json")).read_bytes()
    assert verify(first, first / LAB_MATTER_REL) == 0
    assert (first / (LAB_ID + ".verify.json")).read_bytes() == baseline


def test_labor_artifacts_have_no_absolute_paths_or_timestamps(tmp_path):
    out, _matter_path = full_chain(tmp_path)
    absolute = str(Path(tmp_path).resolve())
    for name in (LAB_ID + ".matter.json", LAB_ID + ".decision.json",
                 LAB_ID + ".verify.json"):
        text = (out / name).read_text(encoding="utf-8")
        assert absolute not in text
        assert str(tmp_path).replace("\\", "/") not in text
        assert "\\\\" not in text, "不得写入 Windows 绝对路径分隔符"
        assert re.search(r"[0-9]{2}:[0-9]{2}:[0-9]{2}", text) is None, \
            "不得写入运行时时间戳"