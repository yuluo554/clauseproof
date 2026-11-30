"""R2.2b 人读复核手册与只读核对工具（``tools/review_decision.py``）的守门测试。

覆盖 ``docs/r2-clauseproof-review-manual.md`` 的交付物：

* 期望表可追溯到源仓参数包/公式（不 import 器官，只读 JSON 数据）；
* 仓内 labor 三件套 + income-tax 链路生成的（逐字节等于 R2.1 基线）三件套
  → 工具 ``rc=0``、全部 checks ``PASS``、``read_only=true``；
* 8 类篡改（amount/delta/classification/cause.kind/applicability/
  basis_ref.status/content+artifact hash/verify gates）→ 工具 ``rc=1`` 且定位；
* 输入缺失/schema 非法/期望表矛盾/领域未登记 → ``rc=2``；
* 工具只读：运行前后 ``samples/**`` 与 review 目录 manifest 不变；
* 手册列全期望哈希/关键值、命令可复现两域产物、且不自签“复核通过”。
"""

import hashlib
import json
import os
import subprocess
import sys
from datetime import date
from decimal import Decimal
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from clauseproof import cli  # noqa: E402
from clauseproof.r2.canon import artifact_sha256, content_sha256  # noqa: E402

TOOL = ROOT / "tools" / "review_decision.py"
MANUAL = ROOT / "docs" / "r2-clauseproof-review-manual.md"
EXPECTED = ROOT / "docs" / "r2-clauseproof-expected-values.json"
LAB_DIR = ROOT / "samples" / "r2-labor"
LAB_DRAFT = LAB_DIR / "matter.labor.json"
LAB_IDS = ("M-2026-LAB-001.matter.json", "M-2026-LAB-001.decision.json",
           "M-2026-LAB-001.verify.json")
TAX_SAMPLE = ROOT / "samples" / "r2-contract" / "matter.example.json"
LAB_BASIS = (SRC / "clauseproof" / "packs" / "labor-entitlement"
             / "data" / "clauses.json")
TAX_BASIS = (SRC / "clauseproof" / "packs" / "income-tax"
             / "data" / "clauses.json")
LAB_DATA = SRC / "clauseproof" / "packs" / "labor-entitlement" / "data"

LAB = "labor-entitlement"
TAX = "income-tax"


# ---------------------------------------------------------------------------
# 辅助
# ---------------------------------------------------------------------------
def load_expected():
    return json.loads(EXPECTED.read_text(encoding="utf-8"))


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, obj):
    Path(path).write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n",
                          encoding="utf-8")
    return Path(path)


def draft_of(path):
    draft = load(path)
    draft.pop("content_sha256", None)
    draft.pop("storage", None)
    return draft


def reseal(obj):
    if isinstance(obj.get("integrity"), dict) and "artifact_sha256" in obj["integrity"]:
        obj["integrity"]["artifact_sha256"] = artifact_sha256(obj)
    obj["content_sha256"] = content_sha256(obj)
    return obj


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def manifest(root):
    root = Path(root)
    if not root.exists():
        return {}
    return {path.relative_to(root).as_posix(): sha256_file(path)
            for path in sorted(root.rglob("*")) if path.is_file()}


def run_cli(out, *args):
    return cli.main([*args, "--out", str(out), "--json"])


def build_tax_chain(tmp_path, out_name="tax"):
    out = Path(tmp_path) / out_name
    request = write_json(Path(tmp_path) / "tax-request.json", draft_of(TAX_SAMPLE))
    assert cli.main(["matter", "init", "--request", str(request),
                     "--out", str(out), "--json"]) == 0
    matter_path = out / ".staging" / "M-2022-IT-001.matter.json"
    assert run_cli(out, "matter", "decide", "--matter", str(matter_path),
                   "--basis", str(TAX_BASIS)) == 0
    assert run_cli(out, "decision", "assemble", "--matter", str(matter_path),
                   "--basis", str(TAX_BASIS)) == 0
    assert run_cli(out, "decision", "verify", "--matter", str(matter_path),
                   "--basis", str(TAX_BASIS)) == 0
    return out


def build_labor_chain(tmp_path, out_name="lab"):
    out = Path(tmp_path) / out_name
    request = write_json(Path(tmp_path) / "lab-request.json", draft_of(LAB_DRAFT))
    assert cli.main(["matter", "init", "--request", str(request),
                     "--out", str(out), "--json"]) == 0
    matter_path = out / ".staging" / "M-2026-LAB-001.matter.json"
    assert run_cli(out, "matter", "decide", "--matter", str(matter_path),
                   "--basis", str(LAB_BASIS)) == 0
    assert run_cli(out, "decision", "assemble", "--matter", str(matter_path),
                   "--basis", str(LAB_BASIS)) == 0
    assert run_cli(out, "decision", "verify", "--matter", str(matter_path),
                   "--basis", str(LAB_BASIS)) == 0
    return out


def run_tool(matter, decision, verify, expected=None, extra=()):
    command = [sys.executable, str(TOOL), "--matter", str(matter),
               "--decision", str(decision), "--verify", str(verify)]
    if expected is not None:
        command += ["--expected", str(expected)]
    command += ["--json", *extra]
    env = dict(os.environ)
    env["PYTHONPATH"] = str(SRC) + os.pathsep + env.get("PYTHONPATH", "")
    completed = subprocess.run(
        command, cwd=str(ROOT), capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=120, env=env)
    payload = None
    if completed.stdout.strip():
        payload = json.loads(completed.stdout)
    return completed.returncode, payload, completed.stderr


def failing_ids(payload):
    return [item["id"] for item in payload["checks"] if item["status"] != "PASS"]


def tax_artifacts(out):
    return (out / "M-2022-IT-001.matter.json",
            out / "M-2022-IT-001.decision.json",
            out / "M-2022-IT-001.verify.json")


# ---------------------------------------------------------------------------
# 期望表：来源可追溯（直接读源仓参数包 JSON，不 import 器官）
# ---------------------------------------------------------------------------
def test_expected_labor_values_trace_to_pack_parameters():
    table = load_expected()
    labor = table["domains"][LAB]
    constants = load(LAB_DATA / "constants.json")
    multiple = Decimal(str(
        constants["constants"]["severance"]["cap_multiple_of_social_avg"]["value"]))
    assert str(multiple) == "3"

    years_by_dates = _service_years(date(2018, 3, 1), date(2026, 6, 30))
    assert years_by_dates == Decimal("8.5")
    worksheet = labor["worksheet"]
    assert Decimal(worksheet["years"]) == years_by_dates
    assert Decimal(worksheet["notice_pay"]) == Decimal("40000.00")

    socials = {}
    for region, coordinate, expected_cap, expected_amount in (
            ("310000", 0, "37731.00", "360713.50"),
            ("110000", 1, "36348.00", "348958.00")):
        ruleset = load(LAB_DATA / ("ruleset-%s-2026.json" % region))
        social = Decimal(ruleset["params"]["social_avg_wage_monthly"]["value"])
        socials[region] = social
        cap = social * multiple
        amount = cap * years_by_dates + Decimal(worksheet["notice_pay"])
        assert cap == Decimal(expected_cap)
        assert amount == Decimal(expected_amount)
        assert Decimal(worksheet["coordinates"][coordinate]["social_avg_wage_monthly"]) == social
        assert Decimal(worksheet["coordinates"][coordinate]["cap"]) == cap
        assert Decimal(worksheet["coordinates"][coordinate]["amount"]) == amount
        # 判定书结果与公式一致，而不是从判定书反抄
        assert Decimal(labor["decision"]["results"][coordinate]["amount"]) == amount

    cap_delta = socials["110000"] * multiple - socials["310000"] * multiple
    assert cap_delta == Decimal("-1383.00")
    assert cap_delta * years_by_dates == Decimal("-11755.50")
    assert Decimal(worksheet["delta"]) == cap_delta * years_by_dates
    assert Decimal(labor["decision"]["differences"][0]["delta"]) == cap_delta * years_by_dates
    assert labor["decision"]["difference_count"] == 1


def _service_years(hire, terminate):
    """LCL-47 口径：满年 + 满 6 个月按 1 年 + 余日 ≥15 天计半个月。"""
    years = terminate.year - hire.year
    anniversary = date(hire.year + years, hire.month, hire.day)
    if anniversary > terminate:
        years -= 1
        anniversary = date(hire.year + years, hire.month, hire.day)
    cursor = anniversary
    months = 0
    while True:
        month = cursor.month + 1
        year = cursor.year + (month - 1) // 12
        month = (month - 1) % 12 + 1
        day = min(cursor.day, _days_in_month(year, month))
        candidate = date(year, month, day)
        if candidate > terminate:
            break
        cursor = candidate
        months += 1
    remainder = (terminate - cursor).days
    if months >= 6:
        years += 1
    elif remainder >= 15:
        years += Decimal("0.5")
    return Decimal(years)


def _days_in_month(year, month):
    if month == 12:
        return 31
    return (date(year, month + 1, 1) - date(year, month, 1)).days


def test_expected_income_tax_values_are_the_documented_baseline():
    tax = load_expected()["domains"][TAX]["decision"]
    assert [result["amount"] for result in tax["results"]] == ["11880.00", "9480.00"]
    assert tax["result_delta"] == "-2400.00"
    assert tax["difference_count"] == 16
    assert tax["classification_counts"] == {
        "rule_parameter_changed": 2, "downstream_amount_changed": 14}
    assert tax["results"][0]["record_count"] == 16
    assert tax["results"][1]["record_count"] == 16
    anchored = {item["record_key"]: item for item in tax["differences"]}
    assert anchored["tax-result"]["delta"] == "-2400.00"
    assert anchored["tax-settlement"]["delta"] == "-2400.00"


# ---------------------------------------------------------------------------
# 正例：仓内 labor 三件套 + income-tax 链路三件套 → rc0
# ---------------------------------------------------------------------------
def test_tool_passes_checked_in_labor_artifacts():
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], LAB_DIR / LAB_IDS[1], LAB_DIR / LAB_IDS[2])
    assert rc == 0, (payload, stderr)
    assert payload["status"] == "pass"
    assert payload["read_only"] is True
    assert [item for item in payload["checks"] if item["status"] != "PASS"] == []
    assert len(payload["checks"]) >= 25
    ids = {item["id"] for item in payload["checks"]}
    for required in ("schema.matter", "schema.decision", "schema.decision-verify",
                     "hash.matter.content", "hash.decision.content",
                     "hash.decision.artifact", "hash.verify.content",
                     "hash.chain.matter", "hash.chain.decision",
                     "doc.status", "results.records", "differences.values",
                     "differences.cause", "differences.basis", "applicability",
                     "verify.gates", "verify.counts", "verify.coordinates"):
        assert required in ids


def test_tool_passes_income_tax_chain(tmp_path):
    out = build_tax_chain(tmp_path)
    matter, decision, verify = tax_artifacts(out)
    # 逐字节等于 R2.1 基线（期望表同样列出）
    table = load_expected()["domains"][TAX]["files"]
    assert sha256_file(matter) == table["matter"]["sha256"]
    assert sha256_file(decision) == table["decision"]["sha256"]
    assert sha256_file(verify) == table["verify"]["sha256"]

    rc, payload, stderr = run_tool(matter, decision, verify)
    assert rc == 0, (payload, stderr)
    assert failing_ids(payload) == []


# ---------------------------------------------------------------------------
# 8 类篡改 → rc1 且定位
# ---------------------------------------------------------------------------
def _mutate_record_amount(decision):
    record = decision["results"][0]["records"][0]
    record["amount"] = "360714.50"


def _mutate_difference_delta(decision):
    decision["differences"][0]["delta"] = "-11755.00"


def _mutate_difference_classification(decision):
    decision["differences"][0]["classification"] = "rule_parameter_changed"


def _mutate_cause_kind(decision):
    decision["differences"][0]["cause"]["kind"] = "downstream"


def _mutate_applicability(decision):
    decision["applicability"]["contrast"]["not_adopted_reason"] = (
        "北京坐标仅供参考。")


def _mutate_basis_status(decision):
    record = decision["results"][0]["records"][0]
    record["basis_ref"]["status"] = "pending"
    record["verdict"] = "not_applicable"


TAMPERS = {
    "amount": (_mutate_record_amount, "results.records"),
    "delta": (_mutate_difference_delta, "differences.values"),
    "classification": (_mutate_difference_classification, "differences.values"),
    "cause.kind": (_mutate_cause_kind, "differences.values"),
    "applicability": (_mutate_applicability, "applicability"),
    "basis_ref.status": (_mutate_basis_status, "results.records"),
}


@pytest.mark.parametrize("name", sorted(TAMPERS))
def test_tampered_decision_with_reseal_is_located(tmp_path, name):
    mutate, check_id = TAMPERS[name]
    decision = load(LAB_DIR / LAB_IDS[1])
    mutate(decision)
    reseal(decision)
    tampered = write_json(Path(tmp_path) / "tampered.decision.json", decision)
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], tampered, LAB_DIR / LAB_IDS[2])
    assert rc == 1, (name, payload, stderr)
    assert payload["status"] == "fail"
    assert check_id in failing_ids(payload)


def test_tampered_decision_bytes_without_reseal_fail_hash_checks(tmp_path):
    decision = load(LAB_DIR / LAB_IDS[1])
    decision["results"][0]["records"][0]["message"] += "（未重封）"
    tampered = write_json(Path(tmp_path) / "bytes.decision.json", decision)
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], tampered, LAB_DIR / LAB_IDS[2])
    assert rc == 1, stderr
    failed = failing_ids(payload)
    assert "hash.decision.content" in failed
    assert "hash.decision.artifact" in failed


def test_tampered_verify_gates_are_located(tmp_path):
    verify = load(LAB_DIR / LAB_IDS[2])
    verify["outcome"] = "mismatched"
    verify["exit_code"] = 1
    verify["recompute"]["status"] = "mismatched"
    verify["recompute"]["records_matched"] = 1
    reseal(verify)
    tampered = write_json(Path(tmp_path) / "tampered.verify.json", verify)
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], LAB_DIR / LAB_IDS[1], tampered)
    assert rc == 1, (payload, stderr)
    failed = failing_ids(payload)
    assert "verify.gates" in failed
    assert "verify.counts" in failed


def test_tampered_verify_decision_hash_is_located(tmp_path):
    verify = load(LAB_DIR / LAB_IDS[2])
    verify["integrity"]["decision_sha256_matched"] = False
    verify["stale"]["is_stale"] = True
    reseal(verify)
    tampered = write_json(Path(tmp_path) / "stale.verify.json", verify)
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], LAB_DIR / LAB_IDS[1], tampered)
    assert rc == 1, (payload, stderr)
    assert "hash.chain.decision" in failing_ids(payload)
    assert "verify.gates" in failing_ids(payload)


# ---------------------------------------------------------------------------
# 输入不合法 → rc2
# ---------------------------------------------------------------------------
def test_missing_file_is_invalid_input(tmp_path):
    rc, payload, stderr = run_tool(
        LAB_DIR / LAB_IDS[0], Path(tmp_path) / "nope.json", LAB_DIR / LAB_IDS[2])
    assert rc == 2, stderr
    assert payload["status"] == "invalid_input"
    assert "input.valid" in failing_ids(payload)


def test_non_json_is_invalid_input(tmp_path):
    broken = Path(tmp_path) / "broken.json"
    broken.write_text("{not json", encoding="utf-8")
    rc, payload, _stderr = run_tool(
        LAB_DIR / LAB_IDS[0], broken, LAB_DIR / LAB_IDS[2])
    assert rc == 2
    assert payload["status"] == "invalid_input"


def test_schema_invalid_decision_is_invalid_input(tmp_path):
    decision = load(LAB_DIR / LAB_IDS[1])
    decision["status"] = "accepted"
    tampered = write_json(Path(tmp_path) / "accepted.decision.json", decision)
    rc, payload, _stderr = run_tool(
        LAB_DIR / LAB_IDS[0], tampered, LAB_DIR / LAB_IDS[2])
    assert rc == 2
    assert payload["status"] == "invalid_input"
    assert "schema.decision" in failing_ids(payload)


def test_contradictory_expected_table_is_invalid_input(tmp_path):
    table = load_expected()
    table["domains"][LAB]["worksheet"]["delta"] = "-11755.00"
    broken = write_json(Path(tmp_path) / "expected-broken.json", table)
    rc, payload, _stderr = run_tool(
        LAB_DIR / LAB_IDS[0], LAB_DIR / LAB_IDS[1], LAB_DIR / LAB_IDS[2],
        expected=broken)
    assert rc == 2
    assert payload["status"] == "invalid_input"
    actual = payload["checks"][-1]["actual"]
    assert "期望表自相矛盾" in actual


def test_expected_table_without_domain_is_invalid_input(tmp_path):
    table = load_expected()
    del table["domains"][TAX]
    partial = write_json(Path(tmp_path) / "expected-no-tax.json", table)
    out = build_tax_chain(tmp_path)
    matter, decision, verify = tax_artifacts(out)
    rc, payload, _stderr = run_tool(matter, decision, verify, expected=partial)
    assert rc == 2
    assert payload["status"] == "invalid_input"
    assert "未登记领域" in payload["checks"][-1]["actual"]


def test_mixed_pack_ids_are_invalid_input(tmp_path):
    matter = load(LAB_DIR / LAB_IDS[0])
    matter["coordinates"][1]["ruleset"]["pack_id"] = TAX
    tampered = write_json(Path(tmp_path) / "mixed.matter.json", matter)
    rc, payload, _stderr = run_tool(
        tampered, LAB_DIR / LAB_IDS[1], LAB_DIR / LAB_IDS[2])
    assert rc == 2
    assert "混用" in payload["checks"][-1]["actual"]


def test_tool_without_changing_inputs_or_review_dir(tmp_path):
    out = build_labor_chain(tmp_path)
    samples_before = manifest(ROOT / "samples")
    review_before = manifest(out)
    rc, _payload, stderr = run_tool(
        out / LAB_IDS[0], out / LAB_IDS[1], out / LAB_IDS[2])
    assert rc == 0, stderr
    assert manifest(ROOT / "samples") == samples_before
    assert manifest(out) == review_before


# ---------------------------------------------------------------------------
# 手册：值/哈希一致、命令可复现、不自签
# ---------------------------------------------------------------------------
def test_manual_exists_and_has_required_sections():
    assert MANUAL.is_file(), "缺少人读复核手册"
    text = MANUAL.read_text(encoding="utf-8")
    for section in ("角色", "前置", "基线", "复现 labor", "复现 income-tax",
                    "定位全部差异", "独立数值工作表", "哈希链", "负控",
                    "签字"):
        assert section in text, "手册缺节：%s" % section
    assert "4892" in text
    assert "list=22" in text
    assert "pytest -q -m \"not packaging\"" in text
    assert "workflow-lint" in text


def test_manual_lists_every_expected_hash_and_key_value():
    text = MANUAL.read_text(encoding="utf-8")
    table = load_expected()
    hashes = set()
    values = set()
    for entry in table["domains"].values():
        for spec in entry["files"].values():
            hashes.add(spec["sha256"])
            if spec.get("sha256_alt"):
                hashes.add(spec["sha256_alt"])
        for document in entry["documents"].values():
            hashes.add(document["content_sha256"])
            if document.get("artifact_sha256"):
                hashes.add(document["artifact_sha256"])
        for coordinate in entry["coordinates"]:
            hashes.add(coordinate["pack_sha256"])
        for result in entry["decision"]["results"]:
            values.add(result["amount"])
        for difference in entry["decision"]["differences"]:
            values.update((difference["primary_amount"], difference["contrast_amount"],
                           difference["delta"]))
        values.add(entry["decision"]["result_delta"])
    for value in ("12577.00", "12116.00", "37731.00", "36348.00",
                  "40000.00", "8.5", "-1383.00", "-11755.50",
                  "11880.00", "9480.00", "-2400.00"):
        values.add(value)
    missing_hashes = sorted(item for item in hashes if item not in text)
    missing_values = sorted(item for item in values if item not in text)
    assert not missing_hashes, "手册缺期望哈希：%s" % missing_hashes
    assert not missing_values, "手册缺关键值：%s" % missing_values


def test_manual_contains_runnable_commands_for_both_domains():
    text = MANUAL.read_text(encoding="utf-8")
    for fragment in (
            "matter init --request samples/r2-labor/matter.labor.json",
            "matter decide --matter .staging/M-2026-LAB-001.matter.json",
            "decision assemble --matter .staging/M-2026-LAB-001.matter.json",
            "decision verify --matter .staging/M-2026-LAB-001.matter.json",
            "samples/r2-contract/matter.example.json",
            "tools/review_decision.py",
            "docs/r2-clauseproof-expected-values.json"):
        assert fragment in text, "手册缺命令/路径：%s" % fragment


def test_manual_does_not_self_sign_review_pass():
    text = MANUAL.read_text(encoding="utf-8")
    for forbidden in ("已完成复核", "复核已通过", "第二复核人已签字",
                      "本批已通过复核", "复核完成并签字"):
        assert forbidden not in text, "手册不得自签：%s" % forbidden
    assert "手册完成 ≠ 复核通过" in text
    assert "不得" in text and "自签" in text


def test_manual_labor_commands_reproduce_checked_in_artifacts(tmp_path):
    out = build_labor_chain(tmp_path)
    for name in LAB_IDS:
        assert (out / name).read_bytes() == (LAB_DIR / name).read_bytes(), name
    table = load_expected()["domains"][LAB]["files"]
    for key, name in (("draft", LAB_DRAFT.name), ("matter", LAB_IDS[0]),
                      ("decision", LAB_IDS[1]), ("verify", LAB_IDS[2])):
        path = LAB_DRAFT if key == "draft" else LAB_DIR / name
        assert sha256_file(path) == table[key]["sha256"]


def test_manual_income_tax_commands_reproduce_baseline_bytes(tmp_path):
    out = build_tax_chain(tmp_path)
    matter, decision, verify = tax_artifacts(out)
    table = load_expected()["domains"][TAX]["files"]
    assert sha256_file(matter) == table["matter"]["sha256"]
    assert sha256_file(decision) == table["decision"]["sha256"]
    assert sha256_file(verify) == table["verify"]["sha256"]
    rc, payload, stderr = run_tool(matter, decision, verify)
    assert rc == 0, (payload, stderr)


def test_review_tool_is_read_only_and_imports_no_engine():
    import ast

    source = TOOL.read_text(encoding="utf-8")
    tree = ast.parse(source)
    imported = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imported.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            imported.add(node.module)
    for module in sorted(imported):
        for forbidden in ("clauseproof.r2.canon", "clauseproof.r2.decision",
                          "clauseproof.r2.verify", "clauseproof.packs"):
            assert not module.startswith(forbidden), "工具不得 import：%s" % module
    assert "clauseproof.r2.schema" in imported

    forbidden_calls = {"mkdir", "write_text", "write_bytes", "replace",
                       "rename", "unlink", "mkstemp", "NamedTemporaryFile"}
    for node in ast.walk(tree):
        if isinstance(node, ast.Call):
            function = node.func
            name = function.attr if isinstance(function, ast.Attribute) else (
                function.id if isinstance(function, ast.Name) else "")
            assert name not in forbidden_calls, "工具必须只读：调用了 %s" % name
            if name == "open":
                modes = [arg.value for arg in node.args[1:]
                         if isinstance(arg, ast.Constant)]
                modes += [keyword.value.value for keyword in node.keywords
                          if keyword.arg == "mode"
                          and isinstance(keyword.value, ast.Constant)]
                assert not any(isinstance(mode, str) and
                               ("w" in mode or "a" in mode or "+" in mode)
                               for mode in modes), "工具不得以写模式打开文件"
    assert '"read_only": True' in source
    assert "NOT_CHECKS" in source