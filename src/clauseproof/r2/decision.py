"""R2 decision：主/对照各跑一次领域器官，组装契约判定书。

关键口径：

* 领域由两个坐标共同的 ``ruleset.pack_id`` 识别（:mod:`clauseproof.r2.domains`）；
  记录金额/算式/差异/适用性措辞全部来自领域适配器，本模块只做通用组装；
* 两个坐标各调用一次 ``pack.evaluate(subject, basis)``；subject 由适配器从同一
  事实卡构造，坐标只改变地区/年度（income-tax 只改变 year）；
* 金额来自器官 ``Finding.evidence``，运行时从事实卡重算，不读判定书、不写死常数；
* decision 只写 ``<out>/.staging/<matter_id>.decision.json``，不发布最终文件；
* 阻断只看 ``blocking=true & status=open`` 的 pending：有阻断则所有结论记为
  ``blocked`` 且不写金额（不得给出确定结论），聚合码 1。
"""

import copy
import os
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from clauseproof.core.basis import Basis
from clauseproof.core.ledger import (
    EXIT_BLOCKED,
    EXIT_OK,
    FAIL,
    NOT_APPLICABLE,
    PASS,
    ContractError,
    Report,
)
from clauseproof.core.registry import get
from clauseproof.r2.canon import (
    artifact_sha256,
    content_sha256,
    facts_sha256,
    is_amount_string,
    is_safe_id,
    money_delta,
)
from clauseproof.r2.domains import DomainAdapter, get_domain, resolve_adapter
from clauseproof.r2.errors import R2ContractError, R2InputError
from clauseproof.r2.matter import (
    SUPPORTED_PACK,
    open_blocking_pending,
    safe_path,
    write_json,
)
from clauseproof.r2.schema import validate_document

PRODUCT = "clauseproof"
#: 兼容常量：R2.1 单域实现时的器官。R2.2a 起由适配器的 ``organ`` 决定。
ORGAN = "income-tax"
VERDICTS = (PASS, FAIL, NOT_APPLICABLE, "blocked")


def load_basis(path: Optional[str], pack_id: Optional[str] = None) -> Basis:
    """显式条文库：缺省/不可读/结构非法 → 2；版本与规则包快照不符 → 3。"""
    if not path:
        raise R2InputError("缺少 --basis（条文库路径必须显式给出）")
    try:
        basis = Basis.from_json(path)
    except (OSError, ValueError, ContractError) as exc:
        raise R2InputError("条文库不合法：%s" % exc)
    adapter = get_domain(pack_id or SUPPORTED_PACK)
    snapshot = adapter.basis_version()
    if basis.version != snapshot:
        raise R2ContractError(
            "条文库版本 %r 与规则包快照 %r 不符" % (basis.version, snapshot))
    adapter.check_basis(basis)
    return basis


# ---------------------------------------------------------------------------
# 器官调用：每个坐标一次，subject 只差坐标字段
# ---------------------------------------------------------------------------
def run_coordinate(matter: dict, basis: Basis, coordinate: dict,
                   adapter: Optional[DomainAdapter] = None) -> Report:
    adapter = adapter or resolve_adapter(matter)
    subject = adapter.build_subject(matter["facts"], coordinate)
    # 故意走本模块的 ``get``：便于测试替换器官输出（证明金额未写死）。
    pack = get(adapter.organ)
    findings = tuple(pack.evaluate(subject, basis))
    return Report(
        product=PRODUCT,
        organ=pack.slug,
        organ_version=pack.version,
        subject="%s/%d" % (matter["matter_id"], coordinate["year"]),
        findings=findings,
    )


def run_coordinates(matter: dict, basis: Basis) -> List[Report]:
    adapter = resolve_adapter(matter)
    adapter.require_fact_values(matter["facts"])
    adapter.verify_identities(matter["coordinates"])
    adapter.assert_same_facts(matter["facts"], matter["coordinates"])
    adapter.check_basis(basis)
    return [run_coordinate(matter, basis, coordinate, adapter)
            for coordinate in matter["coordinates"]]


def _report_verdict(report: Report) -> str:
    verdicts = [finding.verdict for finding in report.findings]
    if FAIL in verdicts:
        return FAIL
    if not verdicts:
        return NOT_APPLICABLE
    if all(verdict == NOT_APPLICABLE for verdict in verdicts):
        return NOT_APPLICABLE
    return PASS


def _summary(report: Report, masked: bool) -> dict:
    total = len(report.findings)
    if masked:
        return {
            "record_count": total,
            "pass_count": 0,
            "fail_count": 0,
            "not_applicable_count": 0,
            "blocked_count": total,
        }
    return {
        "record_count": total,
        "pass_count": sum(1 for f in report.findings if f.verdict == PASS),
        "fail_count": sum(1 for f in report.findings if f.verdict == FAIL),
        "not_applicable_count": sum(
            1 for f in report.findings if f.verdict == NOT_APPLICABLE),
        "blocked_count": 0,
    }


def decide(matter: dict, basis: Basis) -> Tuple[dict, int]:
    """matter decide：只输出摘要，不写任何文件。"""
    reports = run_coordinates(matter, basis)
    blocking = open_blocking_pending(matter)
    masked = bool(blocking)
    results = []
    for index, (coordinate, report) in enumerate(zip(matter["coordinates"], reports)):
        summary = _summary(report, masked)
        results.append({
            "coordinate_index": index,
            "coordinate_role": "primary" if index == 0 else "contrast",
            "year": coordinate["year"],
            "region": coordinate["region"],
            "record_count": summary["record_count"],
            "summary": summary,
            "verdict": "blocked" if masked else _report_verdict(report),
        })
    if masked:
        overall = "blocked"
    elif any(item["verdict"] == FAIL for item in results):
        overall = FAIL
    elif any(item["verdict"] == "blocked" for item in results):
        overall = "blocked"
    elif results and all(item["verdict"] == NOT_APPLICABLE for item in results):
        overall = NOT_APPLICABLE
    else:
        overall = PASS
    stale = bool(matter.get("stale", {}).get("is_stale"))
    exit_code = EXIT_BLOCKED if (masked or overall == FAIL or stale) else EXIT_OK
    payload = {
        "schema_version": "r2.0",
        "command": "matter decide",
        "matter_id": matter["matter_id"],
        "matter_sha256": matter["content_sha256"],
        "event": copy.deepcopy(matter["event"]),
        "status": "blocked" if masked else "staged",
        "coordinates": copy.deepcopy(matter["coordinates"]),
        "applicability": _applicability(matter),
        "results": results,
        "verdict": overall,
        "stale": stale,
        "exit_code": exit_code,
    }
    return payload, exit_code


# ---------------------------------------------------------------------------
# 组装 decision
# ---------------------------------------------------------------------------
def _basis_ref(finding) -> dict:
    anchor = finding.anchor
    if anchor is None:
        raise R2ContractError(
            "器官记录 %s 缺少条款锚点，不能组装判定书" % finding.id)
    ref = {
        "clause_id": anchor.clause_id,
        "path": anchor.path,
        "version": anchor.version,
        "status": "verified",
    }
    if anchor.quote:
        ref["quote"] = anchor.quote
    return ref


def _record_amount(rule_id: str, evidence: Any,
                   adapter: Optional[DomainAdapter] = None) -> Optional[str]:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    return adapter.record_amount(rule_id, evidence)


def _calculation(finding, amount: Optional[str],
                 adapter: Optional[DomainAdapter] = None) -> dict:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    return adapter.calculation(finding, amount)


def _record_key(rule_id: str) -> str:
    """兼容 R2.1：income-tax 的 record_key 推导。"""
    return get_domain(SUPPORTED_PACK).record_key(rule_id)


def _unique_keys(report: Report, adapter: Optional[DomainAdapter] = None,
                 ) -> Dict[int, str]:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    keys: Dict[int, str] = {}
    seen: Dict[str, int] = {}
    for index, finding in enumerate(report.findings):
        base = adapter.record_key(finding.rule_id)
        key = base
        number = seen.get(base, 0)
        while key in seen:
            number += 1
            key = "%s-%d" % (base, number)
        seen[key] = index
        keys[index] = key
    return keys


def _build_records(report: Report, masked: bool,
                   adapter: Optional[DomainAdapter] = None) -> List[dict]:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    keys = _unique_keys(report, adapter)
    records = []
    for index, finding in enumerate(report.findings):
        basis_ref = _basis_ref(finding)
        if masked:
            records.append({
                "record_key": keys[index],
                "organ_record_id": finding.id,
                "verdict": "blocked",
                "message": "因 open blocking pending，判定未出确定结论"
                           "（只保留记录身份与条款锚点）",
                "basis_ref": basis_ref,
                "calculation": {
                    "formula": "不计算",
                    "substitution": "阻断 pending：未执行金额比较",
                    "result": "未出确定结论",
                    "rounding": "none",
                },
            })
            continue
        amount = adapter.record_amount(finding.rule_id, finding.evidence)
        record = {
            "record_key": keys[index],
            "organ_record_id": finding.id,
            "verdict": finding.verdict,
            "message": finding.message or "见器官记录",
            "basis_ref": basis_ref,
            "calculation": adapter.calculation(finding, amount),
        }
        if amount is not None:
            record["amount"] = amount
        if isinstance(finding.evidence, dict):
            record["evidence"] = copy.deepcopy(finding.evidence)
        records.append(record)
    return records


def _build_result(report: Report, coordinate: dict, index: int,
                  facts_digest: str, masked: bool,
                  adapter: Optional[DomainAdapter] = None) -> dict:
    records = _build_records(report, masked, adapter)
    if not records:
        raise R2ContractError("器官未产出任何记录，不能组装判定书")
    return {
        "coordinate_index": index,
        "coordinate_role": "primary" if index == 0 else "contrast",
        "ruleset": copy.deepcopy(coordinate["ruleset"]),
        "facts_sha256": facts_digest,
        "verdict": "blocked" if masked else _report_verdict(report),
        "records": records,
        "summary": _summary(report, masked),
    }


def _build_differences(primary: dict, contrast: dict, masked: bool,
                       adapter: Optional[DomainAdapter] = None,
                       coordinates: Optional[List[dict]] = None,
                       basis=None) -> List[dict]:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    coordinates = coordinates or []
    primary_records = primary["records"]
    contrast_records = contrast["records"]
    left_keys = [record["record_key"] for record in primary_records]
    right_keys = [record["record_key"] for record in contrast_records]
    if left_keys != right_keys:
        raise R2ContractError("主/对照记录无法按 record_key 对齐")
    differences = []
    for index, key in enumerate(left_keys):
        left = primary_records[index]
        right = contrast_records[index]
        classification, cause_kind, explanation = adapter.classify(
            left, right, masked)
        difference = {
            "difference_id": "DIFF-%03d" % (index + 1),
            "record_key": key,
            "classification": classification,
            "primary": _difference_side(left),
            "contrast": _difference_side(right),
            "cause": {
                "kind": cause_kind,
                "explanation": explanation,
                "primary_basis": _difference_basis(
                    adapter, left, coordinates, 0, basis),
                "contrast_basis": _difference_basis(
                    adapter, right, coordinates, 1, basis),
            },
        }
        delta = money_delta(left.get("amount"), right.get("amount"))
        if delta is not None:
            difference["delta"] = delta
        differences.append(difference)
    return differences


def _difference_basis(adapter: DomainAdapter, record: dict,
                      coordinates: List[dict], index: int, basis) -> dict:
    coordinate = coordinates[index] if index < len(coordinates) else {}
    return adapter.difference_basis(record, coordinate, basis)


def _difference_side(record: dict) -> dict:
    side = {"verdict": record["verdict"]}
    if record.get("amount") is not None:
        side["amount"] = record["amount"]
    return side


def _decision_id(matter_id: str) -> str:
    suffix = "-D1"
    base = matter_id[: 64 - len(suffix)]
    candidate = base + suffix
    if not is_safe_id(candidate):
        raise R2ContractError("decision_id 不能由 matter_id 派生为 safeId")
    return candidate


def _applicability(matter: dict,
                   adapter: Optional[DomainAdapter] = None) -> dict:
    adapter = adapter or get_domain(SUPPORTED_PACK)
    return adapter.applicability(matter)


def _seal(decision: dict) -> dict:
    decision["integrity"]["artifact_sha256"] = artifact_sha256(decision)
    decision["content_sha256"] = content_sha256(decision)
    return decision


def build_decision(matter: dict, reports: List[Report], basis=None) -> dict:
    """由器官报告组装判定书（纯函数）：assemble 与 verify 共用同一实质内容。

    verify 从独立重跑得到的 ``reports`` 调用本函数生成期望判定书，再与被核
    decision 逐字段比较；assemble 调用的也是本函数，保证同一输入的判定书字节
    不变。``basis`` 只用于需要引用**差异条款**的领域（labor-entitlement 的
    第 47 条），不参与金额计算。
    """
    adapter = resolve_adapter(matter)
    blocking = open_blocking_pending(matter)
    masked = bool(blocking)
    digest = facts_sha256(matter["facts"])
    results = [
        _build_result(report, coordinate, index, digest, masked, adapter)
        for index, (coordinate, report) in enumerate(
            zip(matter["coordinates"], reports))
    ]
    differences = _build_differences(
        results[0], results[1], masked, adapter, matter["coordinates"], basis)
    stale_matter = matter.get("stale", {})
    stale = {
        "is_stale": bool(stale_matter.get("is_stale")),
        "based_on_matter_sha256": matter["content_sha256"],
    }
    if stale_matter.get("reason"):
        stale["reason"] = stale_matter["reason"]

    provenance = matter.get("provenance") or {}
    if provenance.get("purpose") == "contract-example":
        disclaimer = ("本判定书为合成契约示例，由确定性规则引擎按事项事实与已核对"
                      "规则包生成；不构成法律或税务意见，不替代官方申报或审查。")
    else:
        disclaimer = ("本判定书由确定性规则引擎按事项事实与已核对规则包生成；"
                      "不构成法律或税务意见，不替代官方申报或审查。")

    decision = {
        "schema_version": "r2.0",
        "decision_id": _decision_id(matter["matter_id"]),
        "matter_id": matter["matter_id"],
        "matter_sha256": matter["content_sha256"],
        "status": "blocked" if masked else "staged",
        "coordinates": copy.deepcopy(matter["coordinates"]),
        "facts": copy.deepcopy(matter["facts"]),
        "facts_sha256": digest,
        "applicability": _applicability(matter, adapter),
        "results": results,
        "differences": differences,
        "pending": copy.deepcopy(matter.get("pending", [])),
        "integrity": {
            "scope": "artifact_bytes_only",
            "artifact_sha256": "0" * 64,
            "asserts_correctness": False,
        },
        "recompute": {"scope": "independent_rerun", "status": "not_run"},
        "stale": stale,
        "disclaimer": disclaimer,
        "storage": {
            "staging_dir": ".staging",
            "file_name": "%s.decision.json" % matter["matter_id"],
        },
    }
    _seal(decision)
    validate_decision(decision, matter)
    return decision


def assemble(matter: dict, basis: Basis) -> Tuple[dict, int]:
    reports = run_coordinates(matter, basis)
    decision = build_decision(matter, reports, basis)
    stale = decision["stale"]
    exit_code = EXIT_BLOCKED if (
        decision["status"] == "blocked" or stale["is_stale"]
        or any(result["verdict"] == FAIL for result in decision["results"])
    ) else EXIT_OK
    return decision, exit_code


def write_decision(decision: dict, out_dir: str) -> Path:
    staging = safe_path(os.path.join(out_dir, ".staging"))
    staging.mkdir(parents=True, exist_ok=True)
    target = safe_path(staging / decision["storage"]["file_name"], base=staging)
    write_json(target, decision, base=staging)
    return target


# ---------------------------------------------------------------------------
# 组装后的契约自检（任何一条失败 → 3）
# ---------------------------------------------------------------------------
def _require(condition: Any, message: str) -> None:
    if not condition:
        raise R2ContractError(message)


def validate_decision(decision: Any, matter: dict) -> None:
    _require(isinstance(decision, dict), "decision 必须是对象")
    adapter = resolve_adapter(matter)
    errors = validate_document("decision", decision)
    if errors:
        raise R2ContractError("decision schema 违约：%s" % errors[0])
    _require(decision.get("schema_version") == "r2.0", "schema_version 非法")
    _require(is_safe_id(decision.get("decision_id")), "decision_id 不是 safeId")
    _require(is_safe_id(decision.get("matter_id")), "matter_id 不是 safeId")
    _require(decision.get("matter_id") == matter.get("matter_id"), "matter_id 不一致")
    _require(decision.get("matter_sha256") == matter.get("content_sha256"),
             "matter_sha256 不一致")
    _require(decision.get("status") not in ("accepted", "final"),
             "decision 不得出现 accepted/final")
    _require(decision.get("status") in (
        "draft", "staged", "blocked", "incomplete", "rejected"), "status 非法")
    _require(decision.get("coordinates") == matter.get("coordinates"),
             "coordinates 与 matter 不一致")
    _require(decision.get("facts") == matter.get("facts"),
             "decision facts 与 matter 不一致")
    _require(decision.get("facts_sha256") == facts_sha256(decision.get("facts")),
             "facts_sha256 与 facts 不符")

    applicability = decision.get("applicability")
    _require(isinstance(applicability, dict), "applicability 缺失")
    primary = applicability.get("primary") or {}
    contrast = applicability.get("contrast") or {}
    _require(primary.get("adopted") is True, "primary.adopted 必须为 true")
    _require(contrast.get("adopted") is False, "contrast.adopted 必须为 false")
    _require(primary.get("selection_reason"), "primary.selection_reason 为空")
    _require("not_adopted_reason" not in primary,
             "primary 不得带 not_adopted_reason")
    _require(contrast.get("selection_reason"), "contrast.selection_reason 为空")
    _require(contrast.get("not_adopted_reason"), "contrast.not_adopted_reason 为空")

    results = decision.get("results")
    _require(isinstance(results, list) and len(results) == 2,
             "results 必须恰好 2 项")
    for index, result in enumerate(results):
        _require(result.get("coordinate_index") == index,
                 "results[%d].coordinate_index 顺序错误" % index)
        expected_role = "primary" if index == 0 else "contrast"
        _require(result.get("coordinate_role") == expected_role,
                 "results[%d].coordinate_role 错误" % index)
        _require(result.get("ruleset") == decision["coordinates"][index]["ruleset"],
                 "results[%d].ruleset 与坐标不一致" % index)
        _require(result.get("facts_sha256") == decision["facts_sha256"],
                 "results[%d].facts_sha256 不一致" % index)
        records = result.get("records")
        _require(isinstance(records, list) and records, "results[%d] 无 records" % index)
        keys = [record.get("record_key") for record in records]
        _require(len(keys) == len(set(keys)), "results[%d] record_key 重复" % index)
        summary = result.get("summary") or {}
        _require(summary.get("record_count") == len(records),
                 "results[%d].summary.record_count 不符" % index)
        counts = {
            "pass_count": sum(1 for r in records if r.get("verdict") == PASS),
            "fail_count": sum(1 for r in records if r.get("verdict") == FAIL),
            "not_applicable_count": sum(
                1 for r in records if r.get("verdict") == NOT_APPLICABLE),
            "blocked_count": sum(1 for r in records if r.get("verdict") == "blocked"),
        }
        for name, value in counts.items():
            _require(summary.get(name) == value,
                     "results[%d].summary.%s 不符" % (index, name))
        for record in records:
            verdict = record.get("verdict")
            _require(verdict in VERDICTS, "record verdict 非法：%r" % verdict)
            _require(adapter.owns_record(record.get("organ_record_id")),
                     "跨域记录：%r 不属于 %s（两域不得混算）"
                     % (record.get("organ_record_id"), adapter.pack_id))
            basis_ref = record.get("basis_ref") or {}
            if basis_ref.get("status") == "pending":
                _require(verdict in ("blocked", NOT_APPLICABLE),
                         "unverified 记录不得给确定结论：%s" % record.get("record_key"))
            if record.get("amount") is not None:
                _require(is_amount_string(record["amount"]),
                         "record amount 必须是两位小数：%s" % record.get("record_key"))

    left_keys = [r.get("record_key") for r in results[0]["records"]]
    right_keys = [r.get("record_key") for r in results[1]["records"]]
    _require(left_keys == right_keys, "主/对照 record_key 未对齐")

    differences = decision.get("differences")
    _require(isinstance(differences, list) and differences,
             "differences 必须非空")
    primary_by_key = {r["record_key"]: r for r in results[0]["records"]}
    contrast_by_key = {r["record_key"]: r for r in results[1]["records"]}
    for difference in differences:
        key = difference.get("record_key")
        _require(key in primary_by_key, "difference 引用未知 record_key：%r" % key)
        if difference.get("delta") is not None:
            expected = money_delta(
                primary_by_key[key].get("amount"),
                contrast_by_key[key].get("amount"),
            )
            _require(difference["delta"] == expected,
                     "difference %s delta 算术不符" % key)
        cause = difference.get("cause") or {}
        _require(cause.get("explanation"), "difference cause.explanation 为空")
        _require(cause.get("primary_basis"), "difference primary_basis 缺失")
        _require(cause.get("contrast_basis"), "difference contrast_basis 缺失")

    integrity = decision.get("integrity") or {}
    _require(integrity.get("scope") == "artifact_bytes_only",
             "integrity.scope 必须是 artifact_bytes_only")
    _require(integrity.get("asserts_correctness") is False,
             "integrity.asserts_correctness 必须为 false")
    _require(integrity.get("artifact_sha256") == artifact_sha256(decision),
             "artifact_sha256 与工件不符")

    recompute = decision.get("recompute") or {}
    _require(recompute.get("scope") == "independent_rerun",
             "recompute.scope 必须是 independent_rerun")
    _require(recompute.get("status") == "not_run",
             "decision.recompute.status 只允许 not_run")

    stale = decision.get("stale") or {}
    _require(stale.get("based_on_matter_sha256") == matter.get("content_sha256"),
             "stale.based_on_matter_sha256 未对齐 matter")
    _require(stale.get("is_stale") == bool(
        matter.get("stale", {}).get("is_stale")), "stale.is_stale 未对齐 matter")
    _require(decision.get("disclaimer"), "disclaimer 为空")
    expected_storage = {
        "staging_dir": ".staging",
        "file_name": "%s.decision.json" % matter["matter_id"],
    }
    _require(decision.get("storage") == expected_storage,
             "decision.storage 与契约暂存位不符")
    _require(decision.get("content_sha256") == content_sha256(decision),
             "decision.content_sha256 与内容不符")


__all__ = [
    "PRODUCT",
    "ORGAN",
    "load_basis",
    "run_coordinate",
    "run_coordinates",
    "decide",
    "build_decision",
    "assemble",
    "write_decision",
    "validate_decision",
]