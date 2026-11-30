"""R2 decision verify：事实卡独立重跑、逐项比对、匹配才发布。

口径（``docs/r2-clauseproof-contract.md`` §4/§6/§7）：

* **领域分派**：由 matter 两坐标共同的 ``ruleset.pack_id`` 选领域适配器；
  事实卡 → subject、记录金额、差异/适用性映射全部来自适配器，本模块只做
  通用比对与发布门；
* **数值来源**：每坐标从 matter 的 ``facts`` 重建 subject（坐标只改变地区/年度），
  主/对照各调用一次领域器官；decision 的 ``amount`` / ``result`` /
  ``differences`` / ``applicability`` 只在重算完成后逐项比较时读取，绝不作为
  输入或计算基准；期望判定书由与 assemble 共用的
  :func:`clauseproof.r2.decision.build_decision` 从独立重跑报告生成；
* **两层校验分开**：``integrity`` 只回答“字节是否被改”（``content_sha256`` 与
  ``artifact_sha256``），``recompute`` 回答“从事实卡重算是否得到同一结论”；
  ``asserts_correctness`` 恒 ``false``；
* **聚合码优先级**：契约违约 3 > 字节被改/过期/阻断/复算不一致 1 > 全部一致 0；
  输入不合法（缺文件、缺 --basis、事实不完整）由既有输入门抛 2；
* **发布语义**：先写 ``<out>/.staging/<matter_id>.verify.json``；只有 0 才用
  ``os.replace`` 原子发布最终三件套（matter/decision/verify），失败只留 staging，
  旧最终文件原样保留；decision 的 ``status`` 不会被改写成 ``accepted``/``final``。
"""

import copy
import json
import os
import re
import tempfile
from pathlib import Path
from typing import Any, List, Optional, Tuple

from clauseproof.r2.canon import (
    artifact_sha256,
    content_sha256,
    facts_sha256,
    is_safe_id,
    money,
)
# 复用组装时的 record_key / 金额提取，保证 verify 与 assemble 的记录身份来自
# 同一实现；这里只复用算法，不读取 decision 对象里的数值。
from clauseproof.r2.decision import (
    _record_amount,
    _report_verdict,
    _unique_keys,
    build_decision,
    run_coordinates,
)
from clauseproof.r2.domains import DomainAdapter, resolve_adapter
from clauseproof.r2.errors import R2ContractError, R2InputError
from clauseproof.r2.matter import (
    open_blocking_pending,
    safe_path,
)
from clauseproof.r2.schema import validate_document

SCHEMA_VERSION = "r2.0"
VERIFY_SUFFIX = "-V1"
_SHA256_PATTERN = re.compile(r"^[A-Fa-f0-9]{64}$")
_BLOCKED_STATUSES = ("blocked", "incomplete")

NOTES_RECOMPUTED = (
    "本回执由 matter 事实卡独立重跑生成；decision 的金额与结论只在重算完成后"
    "逐项比对时读取，不作为计算输入。"
)
NOTES_BLOCKED = (
    "存在 open blocking pending，未执行逐项金额比对；coordinate_results 的金额"
    "仅为事实卡重跑的中间结果，不构成确定结论。"
)
NOTES_VIOLATION = (
    "decision 违反契约，未执行逐项金额比对；coordinate_results 仅来自事实卡重跑。"
)


class _Violation(Exception):
    """内部信号：decision 违反契约（聚合码 3）。"""


class VerifyResult:
    """一次 verify 的产物：verify 对象、聚合码、是否发布与发布清单。"""

    __slots__ = ("verify", "exit_code", "published", "published_files",
                 "verify_path", "message")

    def __init__(self, verify: dict, exit_code: int, published: bool,
                 published_files: List[str], verify_path: Path, message: str):
        self.verify = verify
        self.exit_code = exit_code
        self.published = published
        self.published_files = published_files
        self.verify_path = verify_path
        self.message = message


# ---------------------------------------------------------------------------
# 文件读写：staging 先写、最终 os.replace 原子落盘
# ---------------------------------------------------------------------------
def render_json(obj: Any) -> bytes:
    """与 ``r2.matter.write_json`` 同形的字节（UTF-8、两空格缩进、LF、尾随换行）。"""
    return (json.dumps(obj, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    """同目录临时文件 + ``os.replace``；失败清理临时文件，不留 ``.tmp-*``。"""
    target = Path(path)
    tmp_path: Optional[Path] = None
    try:
        descriptor, tmp_name = tempfile.mkstemp(
            prefix=".tmp-", suffix=".part", dir=str(target.parent))
        tmp_path = Path(tmp_name)
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(str(tmp_path), str(target))
        tmp_path = None
    finally:
        if tmp_path is not None and tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:  # pragma: no cover - 清理失败不应吞掉主错误
                pass


def read_decision(path: str) -> Tuple[dict, bytes]:
    """读取被核 decision：不可读/非 JSON → 2；不是对象 → 3。"""
    target = safe_path(path)
    try:
        data = target.read_bytes()
    except OSError as exc:
        raise R2InputError("无法读取 decision %s：%s" % (path, exc))
    try:
        obj = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise R2InputError("%s 不是合法 JSON：%s" % (path, exc))
    if not isinstance(obj, dict):
        raise R2ContractError("decision 必须是 JSON 对象")
    return obj, data


# ---------------------------------------------------------------------------
# 身份、过期与内部一致性（3）
# ---------------------------------------------------------------------------
def verify_id_for(matter_id: str) -> str:
    base = matter_id[: 64 - len(VERIFY_SUFFIX)].rstrip("._-") or "V"
    candidate = base + VERIFY_SUFFIX
    if not is_safe_id(candidate):
        raise R2ContractError("verify_id 不能由 matter_id 派生为 safeId")
    return candidate


def decision_storage(matter_id: str) -> dict:
    return {"staging_dir": ".staging",
            "file_name": "%s.decision.json" % matter_id}


def verify_storage(matter_id: str) -> dict:
    return {"staging_dir": ".staging",
            "file_name": "%s.verify.json" % matter_id}


def _identity(decision: dict, matter: dict) -> dict:
    """生成 verify 所需的最小身份；无法生成合法 verify → 3。"""
    decision_id = decision.get("decision_id")
    if not is_safe_id(decision_id):
        raise R2ContractError("decision_id 不是 safeId，无法生成 verify")
    if not is_safe_id(decision.get("matter_id")):
        raise R2ContractError("decision.matter_id 不是 safeId，无法生成 verify")
    declared = decision.get("content_sha256")
    if not isinstance(declared, str) or not _SHA256_PATTERN.match(declared):
        raise R2ContractError(
            "decision.content_sha256 不是 64 位十六进制，无法生成 verify")
    return {"decision_id": decision_id, "decision_sha256": declared}


def stale_status(decision: dict, matter: dict) -> dict:
    """verify 的 stale：decision 是否基于当前 matter（§1.4）。"""
    raw = decision.get("stale")
    raw = raw if isinstance(raw, dict) else {}
    reasons: List[str] = []
    if raw.get("is_stale") is True:
        reasons.append("decision.stale.is_stale=true")
    declared_basis = raw.get("based_on_matter_sha256")
    current = matter.get("content_sha256")
    if declared_basis != current:
        reasons.append(
            "decision 基于旧事实卡：stale.based_on_matter_sha256=%r，"
            "当前 matter.content_sha256=%r" % (declared_basis, current))
    status = {"is_stale": bool(reasons)}
    if reasons:
        status["reason"] = "；".join(reasons)
    return status


def _require(condition: Any, message: str) -> None:
    if not condition:
        raise _Violation(message)


def _check_internal(decision: dict, matter: dict, stale: dict,
                    adapter: Optional[DomainAdapter] = None) -> None:
    """decision 自身必须自洽的字段；任何一条失败 → 3。

    这里只查“内部一致性”（哈希链、ID、storage、结果结构、记录可对齐、记录
    归属该领域）；记录金额与重跑是否一致留给 :func:`_compare`（1，不是 3）。
    """
    adapter = adapter or resolve_adapter(matter)
    errors = validate_document("decision", decision)
    if errors:
        raise _Violation("decision schema 违约：%s" % errors[0])
    _require(decision.get("schema_version") == SCHEMA_VERSION,
             "decision.schema_version 非法")
    _require(is_safe_id(decision.get("decision_id")),
             "decision.decision_id 不是 safeId")
    _require(is_safe_id(decision.get("matter_id")),
             "decision.matter_id 不是 safeId")
    _require(decision.get("matter_id") == matter.get("matter_id"),
             "decision.matter_id 与 matter 不符")
    _require(decision.get("status") in (
        "draft", "staged", "blocked", "incomplete", "rejected"),
        "decision.status 非法")

    raw_stale = decision.get("stale")
    _require(isinstance(raw_stale, dict), "decision.stale 缺失")
    _require(decision.get("matter_sha256")
             == raw_stale.get("based_on_matter_sha256"),
             "decision.matter_sha256 与 stale.based_on_matter_sha256 不符")
    _require(decision.get("facts_sha256")
             == facts_sha256(decision.get("facts")),
             "decision.facts_sha256 与 facts 不符")

    results = decision.get("results")
    _require(isinstance(results, list) and len(results) == 2,
             "decision.results 必须恰好 2 项")
    for index, result in enumerate(results):
        _require(isinstance(result, dict), "decision.results 项必须是对象")
        _require(result.get("coordinate_index") == index,
                 "results[%d].coordinate_index 顺序错误" % index)
        expected_role = "primary" if index == 0 else "contrast"
        _require(result.get("coordinate_role") == expected_role,
                 "results[%d].coordinate_role 错误" % index)
        _require(result.get("facts_sha256") == decision.get("facts_sha256"),
                 "results[%d].facts_sha256 与 decision.facts_sha256 不符" % index)
        records = result.get("records")
        _require(isinstance(records, list) and records,
                 "results[%d] 无 records" % index)
        keys = []
        for record in records:
            _require(isinstance(record, dict) and is_safe_id(
                record.get("record_key")),
                "results[%d] record_key 不是 safeId" % index)
            _require(adapter.owns_record(record.get("organ_record_id")),
                     "跨域记录：%r 不属于 %s（两域不得混算）"
                     % (record.get("organ_record_id"), adapter.pack_id))
            keys.append(record["record_key"])
        _require(len(keys) == len(set(keys)),
                 "results[%d] record_key 重复" % index)
    primary_keys = [record["record_key"]
                    for record in results[0]["records"]]
    contrast_keys = [record["record_key"]
                     for record in results[1]["records"]]
    _require(primary_keys == contrast_keys,
             "decision 主/对照记录无法按 record_key 对齐")

    _require(decision.get("storage") == decision_storage(matter["matter_id"]),
             "decision.storage 与契约暂存位不符")
    integrity = decision.get("integrity")
    _require(isinstance(integrity, dict)
             and integrity.get("scope") == "artifact_bytes_only",
             "decision.integrity.scope 非法")
    _require(integrity.get("asserts_correctness") is False,
             "decision.integrity.asserts_correctness 必须为 false")
    _require(integrity.get("artifact_sha256") == artifact_sha256(decision),
             "decision.integrity.artifact_sha256 与工件不符")
    recompute = decision.get("recompute")
    _require(isinstance(recompute, dict)
             and recompute.get("scope") == "independent_rerun"
             and recompute.get("status") == "not_run",
             "decision.recompute 只允许 independent_rerun/not_run")

    if not stale["is_stale"]:
        _require(decision.get("facts") == matter.get("facts"),
                 "decision.facts 与当前 matter.facts 不一致")
        _require(decision.get("coordinates") == matter.get("coordinates"),
                 "decision.coordinates 与当前 matter 不一致")


def _check_blocked_decision(decision: dict) -> None:
    """open blocking pending 时，decision 必须是阻断形态（不写确定结论）。"""
    status = decision.get("status")
    _require(status in _BLOCKED_STATUSES,
             "存在 open blocking pending，但 decision.status=%r 未标记阻断"
             % (status,))
    for result in decision.get("results") or ():
        for record in result.get("records") or ():
            _require(record.get("verdict") == "blocked",
                     "阻断 pending 下 record %r 给出了确定结论"
                     % record.get("record_key"))
            _require("amount" not in record,
                     "阻断 pending 下 record %r 写了金额"
                     % record.get("record_key"))


# ---------------------------------------------------------------------------
# 独立重跑与逐项比对（1）
# ---------------------------------------------------------------------------
def _expected_records(report, masked: bool,
                      adapter: Optional[DomainAdapter] = None
                      ) -> List[Tuple[str, str, Optional[str]]]:
    """重跑得到的 (record_key, verdict, amount)；列表是比对的唯一基准。"""
    keys = _unique_keys(report, adapter)
    records = []
    for index, finding in enumerate(report.findings):
        if masked:
            records.append((keys[index], "blocked", None))
        else:
            records.append((keys[index], finding.verdict,
                            _record_amount(finding.rule_id, finding.evidence,
                                           adapter)))
    return records


def _result_amount(report, adapter: Optional[DomainAdapter] = None) -> str:
    """坐标级金额：来自本次重跑的器官结果，不读 decision。"""
    if adapter is None:
        raise R2ContractError("缺少领域适配器，无法确定坐标级金额")
    return adapter.result_amount(report)


def _display(value: Any) -> str:
    if value is None:
        return "(none)"
    if isinstance(value, str):
        return value
    return json.dumps(value, ensure_ascii=False)


def _compare(decision: dict, expected: List[List[Tuple[str, str, Optional[str]]]]
             ) -> Tuple[List[Tuple[int, int]], Optional[dict]]:
    """逐项比较：先 verdict 后 amount；首处分歧按坐标/记录顺序取第一个。"""
    results = decision.get("results")
    _require(isinstance(results, list) and len(results) == 2,
             "decision.results 必须恰好 2 项")
    per: List[Tuple[int, int]] = []
    first: Optional[dict] = None
    for index, coordinate_expected in enumerate(expected):
        result = results[index]
        _require(isinstance(result, dict), "results[%d] 必须是对象" % index)
        actual_records = result.get("records")
        _require(isinstance(actual_records, list),
                 "results[%d].records 缺失" % index)
        actual_keys = []
        for record in actual_records:
            _require(isinstance(record, dict)
                     and isinstance(record.get("record_key"), str),
                     "results[%d] 记录缺少 record_key" % index)
            actual_keys.append(record["record_key"])
        _require(actual_keys == [item[0] for item in coordinate_expected],
                 "results[%d] 记录无法按 record_key 与重跑对齐" % index)
        compared = len(coordinate_expected)
        matched = 0
        for item, record in zip(coordinate_expected, actual_records):
            key, verdict, amount = item
            record_ok = True
            actual_verdict = record.get("verdict")
            if actual_verdict != verdict:
                record_ok = False
                if first is None:
                    first = {
                        "record_key": key,
                        "field": "verdict",
                        "expected": verdict,
                        "actual": _display(actual_verdict),
                    }
            actual_amount = record.get("amount")
            if money(actual_amount) != amount:
                record_ok = False
                if first is None:
                    first = {
                        "record_key": key,
                        "field": "amount",
                        "expected": _display(amount),
                        "actual": _display(money(actual_amount)
                                           if money(actual_amount) is not None
                                           else actual_amount),
                    }
            if record_ok:
                matched += 1
        per.append((compared, matched))
    return per, first


# ---------------------------------------------------------------------------
# 整份判定书的实质比较：records 之外还必须核对 differences / applicability 等
# ---------------------------------------------------------------------------
# 比较顺序决定 first_divergence：记录级 verdict/amount 已在 _compare 先查；
# 其余字段按“对照差 → 适用性 → 逐坐标结果 → 身份/状态”排列。
_COMPARE_FIELDS = (
    "differences",
    "applicability",
    "results",
    "coordinates",
    "facts",
    "pending",
    "status",
    "stale",
    "disclaimer",
    "schema_version",
    "decision_id",
    "matter_id",
    "matter_sha256",
    "facts_sha256",
    "storage",
    "recompute",
)


def _same_scalar(expected: Any, actual: Any) -> bool:
    """类型也相等才算相等（避免 ``True == 1`` 之类的宽松比较）。"""
    return type(expected) is type(actual) and expected == actual


def _first_field_diff(expected: Any, actual: Any, path: str
                      ) -> Optional[Tuple[str, str, str]]:
    """按期望对象的声明顺序返回首个差异 ``(path, expected, actual)``。"""
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            return (path, _display(expected), _display(actual))
        for key in expected:
            child = "%s.%s" % (path, key)
            if key not in actual:
                return (child, _display(expected[key]), "(missing)")
            diff = _first_field_diff(expected[key], actual[key], child)
            if diff is not None:
                return diff
        for key in actual:
            if key not in expected:
                child = "%s.%s" % (path, key)
                return (child, "(absent)", _display(actual[key]))
        return None
    if isinstance(expected, list):
        if not isinstance(actual, list):
            return (path, _display(expected), _display(actual))
        if len(expected) != len(actual):
            return ("%s.length" % path, str(len(expected)), str(len(actual)))
        for index, (left, right) in enumerate(zip(expected, actual)):
            diff = _first_field_diff(left, right, "%s[%d]" % (path, index))
            if diff is not None:
                return diff
        return None
    if _same_scalar(expected, actual):
        return None
    return (path, _display(expected), _display(actual))


def _anchor_record_key(field: str, expected_decision: dict,
                       fallback: str) -> str:
    """first_divergence 的 record_key：能定位到记录/差异时用其 key，否则用事项 ID。"""
    match = re.match(r"^differences\[([0-9]+)\]", field)
    if match:
        differences = expected_decision.get("differences")
        index = int(match.group(1))
        if isinstance(differences, list) and index < len(differences):
            key = differences[index].get("record_key")
            if is_safe_id(key):
                return key
    match = re.match(r"^results\[([0-9]+)\]\.records\[([0-9]+)\]", field)
    if match:
        results = expected_decision.get("results")
        coordinate_index, record_index = int(match.group(1)), int(match.group(2))
        if isinstance(results, list) and coordinate_index < len(results):
            records = results[coordinate_index].get("records")
            if isinstance(records, list) and record_index < len(records):
                key = records[record_index].get("record_key")
                if is_safe_id(key):
                    return key
    return fallback


def _compare_decision(decision: dict, expected_decision: dict,
                      matter_id: str) -> Optional[dict]:
    """把被核 decision 与独立重跑组装出的期望判定书逐字段比较。

    期望对象本身由 :func:`build_decision` 生成并已通过 ``validate_decision``；
    这里不比较 ``content_sha256`` / ``integrity.artifact_sha256``（身份封印，
    由 integrity 单独回答）。
    """
    fallback = matter_id if is_safe_id(matter_id) else "decision"
    for field in _COMPARE_FIELDS:
        diff = _first_field_diff(
            expected_decision.get(field), decision.get(field), field)
        if diff is not None:
            path, expected, actual = diff
            return {
                "record_key": _anchor_record_key(
                    path, expected_decision, fallback),
                "field": path,
                "expected": expected,
                "actual": actual,
            }
    return None


# ---------------------------------------------------------------------------
# verify 对象
# ---------------------------------------------------------------------------
def _coordinate_result(index: int, coordinate: dict, digest: str,
                       amount: str, verdict: str, compared: int, matched: int,
                       exit_code: int) -> dict:
    return {
        "coordinate_index": index,
        "coordinate_role": "primary" if index == 0 else "contrast",
        "year": int(coordinate["year"]),
        "region": coordinate["region"],
        "ruleset": copy.deepcopy(coordinate["ruleset"]),
        "facts_sha256": digest,
        "recomputed_result_amount": amount,
        "recomputed_verdict": verdict,
        "exit_code": exit_code,
        "records_compared": compared,
        "records_matched": matched,
    }


def validate_verify(verify: dict) -> None:
    """verify 的 schema 门：负控（信任 decision 数值/越界 exit/配对错误）→ 3。"""
    errors = validate_document("decision-verify", verify)
    if errors:
        raise R2ContractError("verify schema 违约：%s" % errors[0])


def build_verify(matter: dict, decision: dict, identity: dict,
                 integrity_matched: bool, recompute_status: str,
                 per: List[Tuple[int, int]], first: Optional[dict],
                 stale: dict, amounts: List[str], verdicts: List[str],
                 outcome: str, exit_code: int, notes: str) -> dict:
    digest = facts_sha256(matter["facts"])
    coordinate_results = []
    for index, coordinate in enumerate(matter["coordinates"]):
        compared, matched = per[index]
        coordinate_results.append(_coordinate_result(
            index=index,
            coordinate=coordinate,
            digest=digest,
            amount=amounts[index],
            verdict=verdicts[index],
            compared=compared,
            matched=matched,
            exit_code=0 if (compared > 0 and matched == compared) else 1,
        ))
    compared_total = sum(item[0] for item in per)
    matched_total = sum(item[1] for item in per)
    recompute = {
        "mode": "independent_rerun",
        "status": recompute_status,
        "records_compared": compared_total,
        "records_matched": matched_total,
    }
    if first is not None:
        recompute["first_divergence"] = first
    verify_stale = {
        "is_stale": bool(stale["is_stale"]),
        "based_on_decision_sha256": identity["decision_sha256"],
    }
    if stale.get("reason"):
        verify_stale["reason"] = stale["reason"]
    verify = {
        "schema_version": SCHEMA_VERSION,
        "verify_id": verify_id_for(matter["matter_id"]),
        "matter_id": matter["matter_id"],
        "matter_sha256": matter["content_sha256"],
        "decision_id": identity["decision_id"],
        "decision_sha256": identity["decision_sha256"],
        "numbers_source": "recomputed_from_matter_facts",
        "trusted_decision_numbers": False,
        "integrity": {
            "scope": "artifact_bytes_only",
            "decision_sha256_matched": bool(integrity_matched),
            "asserts_correctness": False,
        },
        "recompute": recompute,
        "coordinate_results": coordinate_results,
        "exit_code": exit_code,
        "outcome": outcome,
        "stale": verify_stale,
        "storage": verify_storage(matter["matter_id"]),
        "notes": notes,
    }
    verify["content_sha256"] = content_sha256(verify)
    validate_verify(verify)
    return verify


# ---------------------------------------------------------------------------
# 主流程
# ---------------------------------------------------------------------------
def verify_and_publish(matter: dict, basis, decision: dict,
                       decision_bytes: bytes, out_dir: str) -> VerifyResult:
    """独立重跑 → 比对 → 先写 staging verify → 仅 0 发布三件套。"""
    adapter = resolve_adapter(matter)
    identity = _identity(decision, matter)
    computed = content_sha256(decision)
    integrity_matched = identity["decision_sha256"] == computed

    stale = stale_status(decision, matter)
    blocking = bool(open_blocking_pending(matter))
    violation: Optional[str] = None
    if integrity_matched:
        try:
            # 这里只读 ID/哈希/结构与 record_key，不读金额或结论。
            _check_internal(decision, matter, stale, adapter)
        except _Violation as exc:
            violation = str(exc)

    # 独立重跑：每坐标一次器官调用；subject 只差坐标字段（由 run_coordinates 自证）。
    reports = run_coordinates(matter, basis)
    expected = [_expected_records(report, blocking, adapter)
                for report in reports]
    amounts = [_result_amount(report, adapter) for report in reports]
    verdicts = ["blocked" if blocking else _report_verdict(report)
                for report in reports]
    # 与 assemble 共用同一纯函数：期望判定书只由 matter + 独立重跑报告生成，
    # 不含 decision 的任何内容；differences / applicability 因此也在核对范围内。
    expected_decision = build_decision(matter, reports, basis)

    # decision 的 verdict/amount 从这一行之后才被读取：先查阻断形态，再逐项比对。
    if integrity_matched and violation is None and blocking:
        try:
            _check_blocked_decision(decision)
        except _Violation as exc:
            violation = str(exc)

    per: List[Tuple[int, int]] = [(0, 0), (0, 0)]
    first: Optional[dict] = None
    if violation is not None or blocking:
        recompute_status = "blocked"
        message = violation or "存在 open blocking pending，未执行逐项比对"
    else:
        try:
            per, first = _compare(decision, expected)
            structural = _compare_decision(
                decision, expected_decision, matter["matter_id"])
        except _Violation as exc:
            if integrity_matched:
                violation = str(exc)
            per, first = [(0, 0), (0, 0)], None
            recompute_status = "blocked"
            message = violation or str(exc)
        else:
            if first is None:
                first = structural
            compared_total = sum(item[0] for item in per)
            matched_total = sum(item[1] for item in per)
            recompute_status = (
                "matched" if compared_total == matched_total
                and compared_total > 0 and structural is None
                else "mismatched")
            if recompute_status == "matched":
                message = "独立重跑与 decision 逐项一致（records/differences/applicability）"
            else:
                message = "独立重跑与 decision 不一致"

    if violation is not None:
        outcome, exit_code = "contract_violation", 3
        message = violation
    elif not integrity_matched:
        outcome, exit_code = "mismatched", 1
        message = "decision 内容哈希与声明不符（integrity.decision_sha256_matched=false）"
    elif stale["is_stale"]:
        outcome, exit_code = "mismatched", 1
        message = "decision 已过期：" + stale.get("reason", "stale")
    elif blocking:
        outcome, exit_code = "mismatched", 1
    elif recompute_status != "matched":
        outcome, exit_code = "mismatched", 1
    else:
        outcome, exit_code = "matched", 0

    if violation is not None:
        notes = NOTES_VIOLATION
    elif blocking:
        notes = NOTES_BLOCKED
    else:
        notes = NOTES_RECOMPUTED

    verify = build_verify(
        matter=matter,
        decision=decision,
        identity=identity,
        integrity_matched=integrity_matched,
        recompute_status=recompute_status,
        per=per,
        first=first,
        stale=stale,
        amounts=amounts,
        verdicts=verdicts,
        outcome=outcome,
        exit_code=exit_code,
        notes=notes,
    )

    root = safe_path(out_dir)
    root.mkdir(parents=True, exist_ok=True)
    staging = safe_path(root / ".staging")
    staging.mkdir(parents=True, exist_ok=True)
    verify_bytes = render_json(verify)
    verify_path = safe_path(
        staging / verify["storage"]["file_name"], base=staging)
    _atomic_write_bytes(verify_path, verify_bytes)

    published_files: List[str] = []
    if exit_code == 0:
        matter_bytes = render_json(matter)
        matter_name = "%s.matter.json" % matter["matter_id"]
        decision_name = "%s.decision.json" % matter["matter_id"]
        verify_name = "%s.verify.json" % matter["matter_id"]
        # staging 镜像与本次验证对象逐字节一致（幂等重跑不改字节）。
        _atomic_write_bytes(safe_path(staging / matter_name, base=staging),
                            matter_bytes)
        _atomic_write_bytes(safe_path(staging / decision_name, base=staging),
                            decision_bytes)
        # 最终三件套：verify 最后发布，未完成时不会被误读为已完成。
        _atomic_write_bytes(safe_path(root / matter_name, base=root), matter_bytes)
        _atomic_write_bytes(safe_path(root / decision_name, base=root),
                            decision_bytes)
        _atomic_write_bytes(safe_path(root / verify_name, base=root),
                            verify_bytes)
        published_files = [matter_name, decision_name, verify_name]

    return VerifyResult(
        verify=verify,
        exit_code=exit_code,
        published=bool(published_files),
        published_files=published_files,
        verify_path=verify_path,
        message=message,
    )


def default_decision_path(out_dir: str, matter_id: str) -> str:
    return os.path.join(out_dir, ".staging", "%s.decision.json" % matter_id)


__all__ = [
    "VERIFY_SUFFIX",
    "NOTES_RECOMPUTED",
    "NOTES_BLOCKED",
    "VerifyResult",
    "render_json",
    "read_decision",
    "verify_id_for",
    "decision_storage",
    "verify_storage",
    "stale_status",
    "validate_verify",
    "build_verify",
    "verify_and_publish",
    "default_decision_path",
]