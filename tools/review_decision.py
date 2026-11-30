#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""R2.2b 只读核对工具：把已发布三件套与独立期望表逐项对账。

用途（人读复核手册 ``docs/r2-clauseproof-review-manual.md`` §6）：

    python tools/review_decision.py --matter <matter.json> \
        --decision <decision.json> --verify <verify.json> \
        [--expected docs/r2-clauseproof-expected-values.json] [--json]

只读边界（不可放宽）：

* **不写任何文件**：不建目录、不写临时文件、不改输入；
* **不调用产品判定链路**：不调 ``matter init/decide``、``decision assemble/verify``，
  不调器官 ``evaluate``，不 import 任何 ``packs/**`` 规则/引擎；
* **不复用 ``r2.canon`` / ``r2.decision`` / ``r2.verify``**：规范化 JSON 与
  content/facts/artifact 哈希在本文件独立重实现，形成第二实现；
* **只允许**调用 ``clauseproof.r2.schema.validate_document``（schema 形状校验）；
* **不把 decision 的 amount 当正确性依据**：本工具只做对账，数值正确性由
  ``decision verify`` 的独立重跑负责，规则正确性由人工复核负责。

退出码：0 = 全部检查通过；1 = 任一检查不通过；2 = 输入不合法（文件缺失/不可读/
非 JSON/schema 不合法/期望表缺领域或自相矛盾）。

``--json`` 的稳定字段：``status``、``checks[{id,status,expected,actual,note}]``、
``read_only: true``、``not_checks``。``status`` 取值 ``pass`` / ``fail`` /
``invalid_input``；``checks[].status`` 取值 ``PASS`` / ``FAIL``。
"""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import re
import sys
from decimal import Decimal, InvalidOperation, ROUND_HALF_UP
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
SRC_DIR = os.path.join(REPO, "src")
if SRC_DIR not in sys.path:
    sys.path.insert(0, SRC_DIR)

EXPECTED_VERSION = "r2.2b-expected/1"
DEFAULT_EXPECTED = os.path.join(REPO, "docs", "r2-clauseproof-expected-values.json")

_CENT = Decimal("0.01")
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_TIMESTAMP_RE = re.compile(r"[0-9]{2}:[0-9]{2}:[0-9]{2}")
_ABS_PATH_RE = re.compile(r"(?:^|[\s\"'(=])(?:[A-Za-z]:[\\/]|file://)")
_DOC_NAMES = ("matter", "decision", "verify")

NOT_CHECKS = [
    "未重跑器官：不调用 matter init/decide、decision assemble/verify 或器官 evaluate；"
    "「独立重跑是否一致」只看 verify 回执，不现场复算。",
    "不判断规则正确性、数值正确性或事实真实性：只把三件套与期望表对账；"
    "期望表来源见 docs/r2-clauseproof-expected-values.json 的 sources。",
    "不校验条文原文是否与官方原文逐字一致（那属于规则包与条款库的核对）。",
    "不读取/不校验 packs/** 规则包字节：pack_sha256 只作为期望表字段对账。",
    "不复用 r2.canon / r2.decision / r2.verify：哈希链为本文件独立实现。",
    "不改写、不修复、不重封任何输入文件；发现差异只报告。",
    "本工具输出不构成法律意见，也不替代官方审查或申报。",
]


class InputError(Exception):
    """输入不合法（退出码 2）。"""


class Checks:
    def __init__(self) -> None:
        self.items = []

    def add(self, check_id, ok, expected, actual, note=""):
        self.items.append({
            "id": check_id,
            "status": "PASS" if ok else "FAIL",
            "expected": expected,
            "actual": actual,
            "note": note,
        })
        return bool(ok)

    def failed(self) -> bool:
        return any(item["status"] != "PASS" for item in self.items)


# ---------------------------------------------------------------------------
# 规范化 JSON 与哈希：复刻契约 §1.3，但本文件独立实现
# ---------------------------------------------------------------------------
def canonical_bytes(obj) -> bytes:
    return json.dumps(
        obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode("utf-8")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def content_sha256(obj) -> str:
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    return sha256_bytes(canonical_bytes(body))


def artifact_sha256(obj) -> str:
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    integrity = body.get("integrity")
    if isinstance(integrity, dict):
        integrity.pop("artifact_sha256", None)
    return sha256_bytes(canonical_bytes(body))


def facts_sha256(facts) -> str:
    return sha256_bytes(canonical_bytes(facts))


def money(value):
    """JSON 数值/字符串 → 两位小数；不可解析 → None（与契约 Decimal 口径一致）。"""
    if value is None or value == "":
        return None
    try:
        number = Decimal(str(value))
    except (ArithmeticError, ValueError, InvalidOperation):
        return None
    if not number.is_finite():
        return None
    return str(number.quantize(_CENT, rounding=ROUND_HALF_UP))


def money_delta(primary, contrast):
    left, right = money(primary), money(contrast)
    if left is None or right is None:
        return None
    return money(Decimal(right) - Decimal(left))


def _money_mul(left, right):
    try:
        return money(Decimal(str(left)) * Decimal(str(right)))
    except (ArithmeticError, ValueError, InvalidOperation):
        return None


def _money_add(left, right):
    try:
        return money(Decimal(str(left)) + Decimal(str(right)))
    except (ArithmeticError, ValueError, InvalidOperation):
        return None


# ---------------------------------------------------------------------------
# 读取与 schema
# ---------------------------------------------------------------------------
def load_json(path, label):
    target = Path(path)
    if not target.is_file():
        raise InputError("%s 文件不存在：%s" % (label, path))
    try:
        raw = target.read_bytes()
    except OSError as exc:
        raise InputError("%s 不可读：%s（%s）" % (label, path, exc))
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise InputError("%s 不是 UTF-8：%s（%s）" % (label, path, exc))
    if text.startswith("\ufeff"):
        text = text[1:]
    try:
        obj = json.loads(text)
    except ValueError as exc:
        raise InputError("%s 不是合法 JSON：%s（%s）" % (label, path, exc))
    if not isinstance(obj, dict):
        raise InputError("%s 必须是 JSON 对象：%s" % (label, path))
    return obj, raw


def schema_errors(kind, obj):
    """调用产品 schema 校验器（仅形状），并先确认 schema 文件真存在。"""
    try:
        from clauseproof.r2.schema import schema_path, validate_document
    except Exception as exc:  # pragma: no cover - 安装面异常
        raise InputError("无法加载 clauseproof.r2.schema：%s" % exc)
    path = schema_path(kind)
    if not os.path.isfile(path):
        raise InputError("schema 文件缺失，无法校验 %s：%s" % (kind, path))
    return validate_document(kind, obj)


# ---------------------------------------------------------------------------
# 期望表自身的一致性（期望表矛盾 → 2，而不是把它当“事实”去核对）
# ---------------------------------------------------------------------------
def _expected_errors(table):
    errors = []
    if table.get("schema_version") != EXPECTED_VERSION:
        errors.append("schema_version 应为 %r，实为 %r"
                      % (EXPECTED_VERSION, table.get("schema_version")))
    domains = table.get("domains")
    if not isinstance(domains, dict) or not domains:
        errors.append("domains 必须是非空对象")
        return errors
    for pack_id, entry in sorted(domains.items()):
        errors.extend(_domain_errors(pack_id, entry))
    return errors


def _is_sha(value):
    return isinstance(value, str) and bool(_SHA256_RE.match(value))


def _domain_errors(pack_id, entry):
    where = "domains.%s" % pack_id
    errors = []
    if not isinstance(entry, dict):
        return ["%s 必须是对象" % where]
    if entry.get("pack_id") != pack_id:
        errors.append("%s.pack_id 与键名不符" % where)

    files = entry.get("files")
    documents = entry.get("documents")
    if not isinstance(files, dict) or not isinstance(documents, dict):
        return ["%s 必须同时给出 files 与 documents" % where]
    for name in _DOC_NAMES:
        spec = files.get(name)
        doc = documents.get(name)
        if not isinstance(spec, dict):
            errors.append("%s.files.%s 缺失" % (where, name))
        else:
            if not _is_sha(spec.get("sha256")):
                errors.append("%s.files.%s.sha256 不是 64 位小写十六进制"
                              % (where, name))
            if "sha256_alt" in spec and not _is_sha(spec.get("sha256_alt")):
                errors.append("%s.files.%s.sha256_alt 非法" % (where, name))
        if not isinstance(doc, dict) or not _is_sha(doc.get("content_sha256")):
            errors.append("%s.documents.%s.content_sha256 缺失或非法"
                          % (where, name))
    decision_doc = documents.get("decision") or {}
    if not _is_sha(decision_doc.get("artifact_sha256")):
        errors.append("%s.documents.decision.artifact_sha256 缺失或非法" % where)
    for name in ("matter", "decision"):
        doc = documents.get(name) or {}
        if not _is_sha(doc.get("facts_sha256")):
            errors.append("%s.documents.%s.facts_sha256 缺失或非法"
                          % (where, name))

    coordinates = entry.get("coordinates")
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        errors.append("%s.coordinates 必须恰好 2 项" % where)
    else:
        for index, coordinate in enumerate(coordinates):
            if not isinstance(coordinate, dict):
                errors.append("%s.coordinates[%d] 必须是对象" % (where, index))
                continue
            if coordinate.get("pack_id") != pack_id:
                errors.append("%s.coordinates[%d].pack_id 与领域不符"
                              % (where, index))
            for field in ("year", "region", "pack_version", "pack_file",
                          "pack_sha256"):
                if field not in coordinate:
                    errors.append("%s.coordinates[%d] 缺少 %s"
                                  % (where, index, field))

    decision = entry.get("decision")
    if not isinstance(decision, dict):
        return errors + ["%s.decision 缺失" % where]
    results = decision.get("results")
    if not isinstance(results, list) or len(results) != 2:
        errors.append("%s.decision.results 必须恰好 2 项" % where)
        results = []
    result_amounts = []
    for index, result in enumerate(results):
        if not isinstance(result, dict):
            errors.append("%s.decision.results[%d] 必须是对象" % (where, index))
            continue
        if result.get("coordinate_index") != index:
            errors.append("%s.decision.results[%d].coordinate_index 顺序错误"
                          % (where, index))
        expected_role = "primary" if index == 0 else "contrast"
        if result.get("coordinate_role") != expected_role:
            errors.append("%s.decision.results[%d].coordinate_role 错误"
                          % (where, index))
        count = result.get("record_count")
        if not isinstance(count, int) or isinstance(count, bool) or count < 1:
            errors.append("%s.decision.results[%d].record_count 非法"
                          % (where, index))
        if money(result.get("amount")) is None:
            errors.append("%s.decision.results[%d].amount 不是两位小数金额"
                          % (where, index))
        result_amounts.append(money(result.get("amount")))
        records = result.get("records")
        if not isinstance(records, list) or not records:
            errors.append("%s.decision.results[%d].records 缺失" % (where, index))

    differences = decision.get("differences")
    difference_count = decision.get("difference_count")
    if not isinstance(differences, list):
        errors.append("%s.decision.differences 必须是数组" % where)
        differences = []
    if not isinstance(difference_count, int) or isinstance(difference_count, bool) \
            or difference_count < 0:
        errors.append("%s.decision.difference_count 非法" % where)
    elif difference_count < len(differences):
        errors.append("%s.decision.difference_count 小于 anchors 数量" % where)
    for index, difference in enumerate(differences):
        if not isinstance(difference, dict):
            errors.append("%s.decision.differences[%d] 必须是对象"
                          % (where, index))
            continue
        if not isinstance(difference.get("record_key"), str):
            errors.append("%s.decision.differences[%d].record_key 缺失"
                          % (where, index))
        primary = money(difference.get("primary_amount"))
        contrast = money(difference.get("contrast_amount"))
        delta = money(difference.get("delta"))
        if primary is None or contrast is None or delta is None:
            errors.append("%s.decision.differences[%d] 金额/差不是两位小数"
                          % (where, index))
        elif money_delta(primary, contrast) != delta:
            errors.append("%s.decision.differences[%d] delta != contrast - primary"
                          % (where, index))

    counts = decision.get("classification_counts")
    if counts is not None:
        if not isinstance(counts, dict) or not all(
                isinstance(value, int) and not isinstance(value, bool) and value >= 0
                for value in counts.values()):
            errors.append("%s.decision.classification_counts 非法" % where)
        elif isinstance(difference_count, int) and sum(counts.values()) != difference_count:
            errors.append("%s.decision.classification_counts 之和 != difference_count"
                          % where)

    result_delta = money(decision.get("result_delta"))
    if result_delta is None:
        errors.append("%s.decision.result_delta 缺失或非法" % where)
    elif result_amounts and len(result_amounts) == 2:
        if money_delta(result_amounts[0], result_amounts[1]) != result_delta:
            errors.append("%s.decision.result_delta != 对照金额 - 主金额" % where)

    applicability = decision.get("applicability")
    if not isinstance(applicability, dict):
        errors.append("%s.decision.applicability 缺失" % where)
    else:
        if applicability.get("primary_adopted") is not True:
            errors.append("%s.decision.applicability.primary_adopted 必须为 true"
                          % where)
        if applicability.get("contrast_adopted") is not False:
            errors.append("%s.decision.applicability.contrast_adopted 必须为 false"
                          % where)

    verify = entry.get("verify")
    if not isinstance(verify, dict):
        return errors + ["%s.verify 缺失" % where]
    compared = verify.get("records_compared")
    matched = verify.get("records_matched")
    per = verify.get("records_per_coordinate")
    if not isinstance(compared, int) or not isinstance(matched, int):
        errors.append("%s.verify.records_compared/matched 非法" % where)
    if not isinstance(per, list) or len(per) != 2:
        errors.append("%s.verify.records_per_coordinate 必须恰好 2 项" % where)
    elif isinstance(compared, int) and sum(per) != compared:
        errors.append("%s.verify.records_per_coordinate 之和 != records_compared"
                      % where)
    if compared != matched:
        errors.append("%s.verify 期望 records_compared != records_matched" % where)
    amounts = verify.get("coordinate_amounts")
    if not isinstance(amounts, list) or len(amounts) != 2:
        errors.append("%s.verify.coordinate_amounts 必须恰好 2 项" % where)
    elif result_amounts and [money(item) for item in amounts] != result_amounts:
        errors.append("%s.verify.coordinate_amounts 与 results 金额不符" % where)
    for field, value in (("outcome", "matched"), ("exit_code", 0)):
        if verify.get(field) != value:
            errors.append("%s.verify.%s 期望恒为 %r" % (where, field, value))

    worksheet = entry.get("worksheet")
    if isinstance(worksheet, dict):
        errors.extend(_worksheet_errors(where, worksheet, decision))
    return errors


def _worksheet_errors(where, worksheet, decision):
    """labor 独立工作表：cap = 社平 × 倍数；金额 = cap × 年限 + 代通知金。"""
    errors = []
    multiple = money(worksheet.get("cap_multiple"))
    years = money(worksheet.get("years"))
    notice = money(worksheet.get("notice_pay"))
    if multiple is None or years is None or notice is None:
        return ["%s.worksheet 的 cap_multiple/years/notice_pay 不是数值"
                % where]
    coordinates = worksheet.get("coordinates")
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        return ["%s.worksheet.coordinates 必须恰好 2 项" % where]
    caps = []
    for index, coordinate in enumerate(coordinates):
        social = money(coordinate.get("social_avg_wage_monthly"))
        cap = _money_mul(social, multiple)
        amount = _money_add(_money_mul(cap, years), notice)
        if social is None or cap is None or amount is None:
            errors.append("%s.worksheet[%d] 数值不可解析" % (where, index))
            continue
        if money(coordinate.get("cap")) != cap:
            errors.append("%s.worksheet[%d].cap != 社平工资 × %s"
                          % (where, index, multiple))
        if money(coordinate.get("amount")) != amount:
            errors.append("%s.worksheet[%d].amount != cap × %s + %s"
                          % (where, index, years, notice))
        caps.append(cap)
    if len(caps) == 2:
        cap_delta = money_delta(caps[0], caps[1])
        delta = _money_mul(cap_delta, years)
        if money(worksheet.get("cap_delta")) != cap_delta:
            errors.append("%s.worksheet.cap_delta != 对照 cap - 主 cap" % where)
        if money(worksheet.get("delta")) != delta:
            errors.append("%s.worksheet.delta != cap_delta × %s" % (where, years))
        results = decision.get("results") or []
        if len(results) == 2:
            for index, result in enumerate(results):
                if money(result.get("amount")) != money(
                        coordinates[index].get("amount")):
                    errors.append("%s.worksheet[%d] 与 decision.results[%d] 金额不符"
                                  % (where, index, index))
        differences = decision.get("differences") or []
        if differences and money(differences[0].get("delta")) != delta:
            errors.append("%s.worksheet.delta 与 decision.differences[0].delta 不符"
                          % where)
    return errors


# ---------------------------------------------------------------------------
# 领域识别（只看坐标的 pack_id；混用/未知 → 2）
# ---------------------------------------------------------------------------
def detect_domain(matter, table):
    coordinates = matter.get("coordinates")
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        raise InputError("matter.coordinates 必须恰好 2 项，实为 %r"
                         % (len(coordinates) if isinstance(coordinates, list)
                            else coordinates))
    pack_ids = []
    for index, coordinate in enumerate(coordinates):
        ruleset = coordinate.get("ruleset") if isinstance(coordinate, dict) else None
        pack_id = ruleset.get("pack_id") if isinstance(ruleset, dict) else None
        if not isinstance(pack_id, str):
            raise InputError("coordinates[%d] 缺少 ruleset.pack_id" % index)
        pack_ids.append(pack_id)
    if pack_ids[0] != pack_ids[1]:
        raise InputError("两坐标 pack_id 混用（%r / %r）：跨域 matter 不是可核对对象"
                         % (pack_ids[0], pack_ids[1]))
    domains = table.get("domains") or {}
    if pack_ids[0] not in domains:
        raise InputError("期望表未登记领域 %r" % pack_ids[0])
    return pack_ids[0]


# ---------------------------------------------------------------------------
# 对账主体
# ---------------------------------------------------------------------------
def _get(obj, *path):
    node = obj
    for key in path:
        if isinstance(node, dict) and key in node:
            node = node[key]
        elif isinstance(node, list) and isinstance(key, int) \
                and 0 <= key < len(node):
            node = node[key]
        else:
            return None
    return node


def _records_by_key(result):
    records = result.get("records") if isinstance(result, dict) else None
    mapping = {}
    if isinstance(records, list):
        for record in records:
            if isinstance(record, dict) and isinstance(record.get("record_key"), str):
                mapping.setdefault(record["record_key"], []).append(record)
    return mapping


def _contains_all(text, tokens):
    if not isinstance(text, str):
        return False, tokens
    missing = [token for token in tokens or () if token not in text]
    return not missing, missing


def run_checks(checks, matter, matter_raw, decision, decision_raw,
               verify, verify_raw, entry):
    matter_id = entry.get("matter_id")
    expected = entry.get("documents") or {}
    files = entry.get("files") or {}

    # ---- 哈希：对象内容、工件、事实 ----
    matter_content = content_sha256(matter)
    checks.add(
        "hash.matter.content",
        matter_content == matter.get("content_sha256")
        == _get(expected, "matter", "content_sha256"),
        _get(expected, "matter", "content_sha256"),
        matter.get("content_sha256"),
        "matter.content_sha256 自洽且等于期望表",
    )
    matter_facts = facts_sha256(matter.get("facts"))
    checks.add(
        "hash.matter.facts",
        matter_facts == _get(expected, "matter", "facts_sha256"),
        _get(expected, "matter", "facts_sha256"), matter_facts,
        "matter.facts 独立规范化哈希（不含坐标）",
    )
    checks.add(
        "hash.matter.file",
        _file_digest_ok(matter_raw, files.get("matter")),
        _file_expected(files.get("matter")), sha256_bytes(matter_raw),
        "matter 文件原始字节 sha256（允许期望表列出的行尾口径）",
    )

    decision_content = content_sha256(decision)
    checks.add(
        "hash.decision.content",
        decision_content == decision.get("content_sha256")
        == _get(expected, "decision", "content_sha256"),
        _get(expected, "decision", "content_sha256"),
        decision.get("content_sha256"),
        "decision.content_sha256 自洽且等于期望表",
    )
    decision_artifact = artifact_sha256(decision)
    checks.add(
        "hash.decision.artifact",
        decision_artifact == _get(decision, "integrity", "artifact_sha256")
        == _get(expected, "decision", "artifact_sha256"),
        _get(expected, "decision", "artifact_sha256"),
        _get(decision, "integrity", "artifact_sha256"),
        "integrity.artifact_sha256 去自身后重算且等于期望表",
    )
    decision_facts = facts_sha256(decision.get("facts"))
    checks.add(
        "hash.decision.facts",
        decision_facts == decision.get("facts_sha256")
        == matter_facts == _get(expected, "decision", "facts_sha256"),
        _get(expected, "decision", "facts_sha256"),
        decision.get("facts_sha256"),
        "decision.facts_sha256 自洽且与 matter.facts 同一事实卡",
    )
    checks.add(
        "hash.decision.file",
        _file_digest_ok(decision_raw, files.get("decision")),
        _file_expected(files.get("decision")), sha256_bytes(decision_raw),
        "decision 文件原始字节 sha256",
    )

    verify_content = content_sha256(verify)
    checks.add(
        "hash.verify.content",
        verify_content == verify.get("content_sha256")
        == _get(expected, "verify", "content_sha256"),
        _get(expected, "verify", "content_sha256"),
        verify.get("content_sha256"),
        "verify.content_sha256 自洽且等于期望表",
    )
    checks.add(
        "hash.verify.file",
        _file_digest_ok(verify_raw, files.get("verify")),
        _file_expected(files.get("verify")), sha256_bytes(verify_raw),
        "verify 文件原始字节 sha256",
    )

    # ---- 哈希链：matter → decision → verify ----
    chain_matter_ok = (
        decision.get("matter_sha256") == matter_content
        and verify.get("matter_sha256") == matter_content
        and _get(decision, "stale", "based_on_matter_sha256") == matter_content
    )
    checks.add(
        "hash.chain.matter",
        chain_matter_ok,
        "decision.matter_sha256 = decision.stale.based_on_matter_sha256 = "
        "verify.matter_sha256 = matter.content_sha256",
        {
            "decision.matter_sha256": decision.get("matter_sha256"),
            "decision.stale.based_on_matter_sha256":
                _get(decision, "stale", "based_on_matter_sha256"),
            "verify.matter_sha256": verify.get("matter_sha256"),
            "matter.content_sha256": matter_content,
        },
    )
    chain_decision_ok = (
        verify.get("decision_sha256") == decision_content
        and _get(verify, "stale", "based_on_decision_sha256") == decision_content
        and _get(verify, "integrity", "decision_sha256_matched") is True
    )
    checks.add(
        "hash.chain.decision",
        chain_decision_ok,
        "verify.decision_sha256 = verify.stale.based_on_decision_sha256 = "
        "decision.content_sha256；integrity.decision_sha256_matched=true",
        {
            "verify.decision_sha256": verify.get("decision_sha256"),
            "verify.stale.based_on_decision_sha256":
                _get(verify, "stale", "based_on_decision_sha256"),
            "decision.content_sha256": decision_content,
            "integrity.decision_sha256_matched":
                _get(verify, "integrity", "decision_sha256_matched"),
        },
    )

    # ---- 身份、状态与存储 ----
    status_expected = _get(entry, "decision", "status")
    recompute_expected = _get(entry, "decision", "recompute_status")
    status_ok = (
        decision.get("status") == status_expected
        and _get(decision, "recompute", "status") == recompute_expected
        and decision.get("status") not in ("accepted", "final")
        and _get(decision, "recompute", "scope") == "independent_rerun"
    )
    checks.add(
        "doc.status",
        status_ok,
        {"decision.status": status_expected,
         "decision.recompute.status": recompute_expected,
         "recompute.scope": "independent_rerun",
         "禁止状态": ["accepted", "final"]},
        {"decision.status": decision.get("status"),
         "decision.recompute.status": _get(decision, "recompute", "status"),
         "decision.recompute.scope": _get(decision, "recompute", "scope")},
        "只允许 staged/not_run；accepted/final 一律不通过",
    )
    identity_ok = (
        matter.get("schema_version") == "r2.0"
        and decision.get("schema_version") == "r2.0"
        and verify.get("schema_version") == "r2.0"
        and matter.get("matter_id") == matter_id
        and decision.get("matter_id") == matter_id
        and verify.get("matter_id") == matter_id
        and decision.get("decision_id") == entry.get("decision_id")
        and verify.get("decision_id") == entry.get("decision_id")
        and verify.get("verify_id") == entry.get("verify_id")
    )
    checks.add(
        "doc.identity",
        identity_ok,
        {"matter_id": matter_id, "decision_id": entry.get("decision_id"),
         "verify_id": entry.get("verify_id"), "schema_version": "r2.0"},
        {"matter.matter_id": matter.get("matter_id"),
         "decision.matter_id": decision.get("matter_id"),
         "decision.decision_id": decision.get("decision_id"),
         "verify.matter_id": verify.get("matter_id"),
         "verify.decision_id": verify.get("decision_id"),
         "verify.verify_id": verify.get("verify_id")},
    )
    storage_ok = (
        matter.get("storage") == {"staging_dir": ".staging",
                                 "file_name": "%s.matter.json" % matter_id}
        and decision.get("storage") == {"staging_dir": ".staging",
                                        "file_name": "%s.decision.json" % matter_id}
        and verify.get("storage") == {"staging_dir": ".staging",
                                      "file_name": "%s.verify.json" % matter_id}
    )
    checks.add(
        "doc.storage",
        storage_ok,
        {name: {".staging": "%s.%s.json" % (matter_id, name)} for name in _DOC_NAMES},
        {"matter": matter.get("storage"), "decision": decision.get("storage"),
         "verify": verify.get("storage")},
        "三件同名、暂存位固定为 .staging",
    )

    # ---- 坐标身份 ----
    exp_coords = entry.get("coordinates") or []
    actual_coords = matter.get("coordinates") or []
    coords_ok = True
    coord_detail = []
    for index in range(2):
        expected_ruleset = {key: (exp_coords[index] or {}).get(key)
                            for key in ("pack_id", "pack_version", "pack_file",
                                        "pack_sha256")}
        actual_ruleset = _get(actual_coords, index, "ruleset") or {}
        ok = (
            _get(actual_coords, index, "year") == exp_coords[index].get("year")
            and _get(actual_coords, index, "region") == exp_coords[index].get("region")
            and all(actual_ruleset.get(key) == value
                    for key, value in expected_ruleset.items())
        )
        coords_ok = coords_ok and ok
        coord_detail.append({"expected": expected_ruleset,
                             "actual": actual_ruleset})
    checks.add("coords.identity", coords_ok,
               "matter 两坐标的 year/region/ruleset 与期望表一致",
               coord_detail)

    # ---- results：2 项、记录数、锚点记录 ----
    results = decision.get("results") or []
    exp_results = _get(entry, "decision", "results") or []
    shape_ok = isinstance(results, list) and len(results) == 2
    if shape_ok:
        for index, result in enumerate(results):
            if not isinstance(result, dict):
                shape_ok = False
                break
            if result.get("coordinate_index") != index:
                shape_ok = False
            if result.get("coordinate_role") != ("primary" if index == 0 else "contrast"):
                shape_ok = False
            records = result.get("records")
            if not isinstance(records, list):
                shape_ok = False
                continue
            if len(records) != exp_results[index].get("record_count"):
                shape_ok = False
    checks.add(
        "results.shape",
        shape_ok,
        [{"role": item["coordinate_role"], "record_count": item["record_count"]}
         for item in exp_results],
        [{"role": result.get("coordinate_role"),
          "record_count": len(result.get("records") or [])}
         if isinstance(result, dict) else None for result in results],
        "恰好 2 个坐标结果，角色/顺序/记录数固定",
    )

    records_ok = True
    records_detail = []
    for index, expected_result in enumerate(exp_results):
        actual_result = results[index] if index < len(results) else {}
        by_key = _records_by_key(actual_result)
        for expected_record in expected_result.get("records") or []:
            key = expected_record.get("record_key")
            candidates = by_key.get(key) or []
            if len(candidates) != 1:
                records_ok = False
                records_detail.append({"record_key": key,
                                       "error": "记录缺失或重复",
                                       "count": len(candidates)})
                continue
            record = candidates[0]
            mismatches = {}
            for field in ("organ_record_id", "verdict", "amount"):
                if field in expected_record and record.get(field) != expected_record[field]:
                    mismatches[field] = {"expected": expected_record[field],
                                         "actual": record.get(field)}
            basis_expected = expected_record.get("basis_ref_clause_id")
            if basis_expected is not None:
                actual_clause = _get(record, "basis_ref", "clause_id")
                if actual_clause != basis_expected:
                    mismatches["basis_ref.clause_id"] = {
                        "expected": basis_expected, "actual": actual_clause}
            status_expected = expected_record.get("basis_ref_status")
            if status_expected is not None:
                actual_status = _get(record, "basis_ref", "status")
                if actual_status != status_expected:
                    mismatches["basis_ref.status"] = {
                        "expected": status_expected, "actual": actual_status}
            result_expected = expected_record.get("calculation_result")
            if result_expected is not None:
                actual_result_value = _get(record, "calculation", "result")
                if actual_result_value != result_expected:
                    mismatches["calculation.result"] = {
                        "expected": result_expected, "actual": actual_result_value}
            if mismatches:
                records_ok = False
                records_detail.append({"record_key": key, "mismatches": mismatches})
    checks.add(
        "results.records",
        records_ok and shape_ok,
        "每个期望锚点记录在对应坐标中存在且字段一致",
        records_detail or "全部锚点一致",
        "锚点覆盖 record_key/organ_record_id/basis_ref/金额/算式结果",
    )

    alignment_ok = shape_ok
    if shape_ok:
        keys0 = [record.get("record_key")
                 for record in (results[0].get("records") or [])]
        keys1 = [record.get("record_key")
                 for record in (results[1].get("records") or [])]
        alignment_ok = keys0 == keys1 and len(keys0) == len(set(keys0))
    checks.add(
        "results.alignment",
        alignment_ok,
        "主/对照 record_key 顺序一致、各自不重复",
        {"primary": [record.get("record_key")
                     for record in _get(results, 0, "records") or []],
         "contrast": [record.get("record_key")
                      for record in _get(results, 1, "records") or []]},
    )

    result_amount_ok = shape_ok
    actual_result_amounts = []
    if shape_ok:
        for index, expected_result in enumerate(exp_results):
            anchors = expected_result.get("records") or []
            actual_record = None
            by_key = _records_by_key(results[index])
            for anchor in anchors:
                candidates = by_key.get(anchor.get("record_key")) or []
                if len(candidates) == 1:
                    actual_record = candidates[0]
                    break
            actual_amount = money(actual_record.get("amount")) if actual_record else None
            actual_result_amounts.append(actual_amount)
            if actual_amount != money(expected_result.get("amount")):
                result_amount_ok = False
    checks.add(
        "results.amount",
        result_amount_ok,
        [money(item.get("amount")) for item in exp_results],
        actual_result_amounts,
        "坐标级金额取锚点记录金额，与期望表对账",
    )

    # ---- differences：数量、锚点、算术、分类 ----
    differences = decision.get("differences") or []
    expected_differences = _get(entry, "decision", "differences") or []
    difference_count = _get(entry, "decision", "difference_count")
    shape_diff_ok = (
        isinstance(differences, list)
        and len(differences) == difference_count
        and all(isinstance(item, dict) for item in differences)
    )
    checks.add(
        "differences.shape",
        shape_diff_ok,
        {"difference_count": difference_count},
        {"difference_count": len(differences) if isinstance(differences, list)
         else None},
        "差异条数必须与期望表一致（labor 恰好 1 条；出现第二条未登记差异即 FAIL）",
    )

    anchored_ok = True
    anchored_detail = []
    actual_by_key = {}
    for item in differences:
        if isinstance(item, dict) and isinstance(item.get("record_key"), str):
            actual_by_key.setdefault(item["record_key"], []).append(item)
    for expected_difference in expected_differences:
        key = expected_difference.get("record_key")
        candidates = actual_by_key.get(key) or []
        if len(candidates) != 1:
            anchored_ok = False
            anchored_detail.append({"record_key": key,
                                    "error": "差异缺失或重复",
                                    "count": len(candidates)})
            continue
        actual = candidates[0]
        mismatches = {}
        for field, expected_field in (
                ("classification", "classification"),
                ("cause.kind", "cause_kind")):
            if expected_field in expected_difference:
                actual_value = (_get(actual, "cause", "kind")
                                if field == "cause.kind" else actual.get(field))
                if actual_value != expected_difference[expected_field]:
                    mismatches[field] = {"expected": expected_difference[expected_field],
                                         "actual": actual_value}
        for side in ("primary", "contrast"):
            expected_amount = expected_difference.get("%s_amount" % side)
            if expected_amount is not None:
                actual_amount = _get(actual, side, "amount")
                if money(actual_amount) != money(expected_amount):
                    mismatches["%s.amount" % side] = {
                        "expected": expected_amount, "actual": actual_amount}
        expected_delta = expected_difference.get("delta")
        if expected_delta is not None:
            actual_delta = actual.get("delta")
            if money(actual_delta) != money(expected_delta):
                mismatches["delta"] = {"expected": expected_delta,
                                       "actual": actual_delta}
            arithmetic = money_delta(_get(actual, "primary", "amount"),
                                     _get(actual, "contrast", "amount"))
            if arithmetic != money(actual_delta):
                mismatches["delta.arithmetic"] = {
                    "expected": "contrast - primary = %s" % arithmetic,
                    "actual": actual_delta}
        if mismatches:
            anchored_ok = False
            anchored_detail.append({"record_key": key, "mismatches": mismatches})
    checks.add(
        "differences.values",
        anchored_ok and shape_diff_ok,
        "每条期望差异按 record_key 唯一命中，classification/金额/delta 一致且 delta 算术自洽",
        anchored_detail or "全部差异锚点一致",
    )

    cause_ok = anchored_ok
    cause_detail = []
    for expected_difference in expected_differences:
        candidates = actual_by_key.get(expected_difference.get("record_key")) or []
        if len(candidates) != 1:
            cause_ok = False
            continue
        actual = candidates[0]
        tokens = expected_difference.get("explanation_contains")
        if tokens:
            ok, missing = _contains_all(_get(actual, "cause", "explanation"), tokens)
            if not ok:
                cause_ok = False
                cause_detail.append({"record_key": expected_difference.get("record_key"),
                                     "missing_explanation_tokens": missing})
    checks.add(
        "differences.cause",
        cause_ok,
        "cause.explanation 点名社平工资/三倍封顶/基数/年限/差额且声明非输入事实改动",
        cause_detail or "解释 token 齐全",
    )

    basis_ok = anchored_ok
    basis_detail = []
    for expected_difference in expected_differences:
        candidates = actual_by_key.get(expected_difference.get("record_key")) or []
        if len(candidates) != 1:
            basis_ok = False
            continue
        actual = candidates[0]
        for side in ("primary", "contrast"):
            expected_clause = expected_difference.get("%s_basis_clause_id" % side)
            expected_tokens = expected_difference.get("%s_basis_path_contains" % side)
            if expected_clause is not None:
                actual_clause = _get(actual, "cause", "%s_basis" % side, "clause_id")
                if actual_clause != expected_clause:
                    basis_ok = False
                    basis_detail.append({"side": side, "expected_clause": expected_clause,
                                         "actual_clause": actual_clause})
            if expected_tokens is not None:
                ok, missing = _contains_all(
                    _get(actual, "cause", "%s_basis" % side, "path"), expected_tokens)
                if not ok:
                    basis_ok = False
                    basis_detail.append({"side": side,
                                         "missing_basis_tokens": missing})
    checks.add(
        "differences.basis",
        basis_ok,
        "差异两侧 basis 指向 LCL-47 与各自规则包身份（文件/版本/sha256）",
        basis_detail or "两侧 basis 锚点齐全",
    )

    expected_counts = _get(entry, "decision", "classification_counts")
    if expected_counts:
        actual_counts = {}
        for item in differences:
            classification = item.get("classification") if isinstance(item, dict) else None
            actual_counts[classification] = actual_counts.get(classification, 0) + 1
        normalised = {key: actual_counts.get(key, 0) for key in expected_counts}
        checks.add(
            "differences.classification_counts",
            normalised == expected_counts
            and sum(actual_counts.values()) == difference_count,
            expected_counts, actual_counts,
            "差异分类计数必须与期望表一致",
        )

    # ---- 差异必须能在两侧记录中定位 ----
    locatable_ok = shape_diff_ok and alignment_ok
    not_found = []
    for item in differences:
        key = item.get("record_key") if isinstance(item, dict) else None
        if key not in (_records_by_key(results[0]) if shape_ok else {}):
            not_found.append(key)
    if not_found:
        locatable_ok = False
    checks.add(
        "differences.locatable",
        locatable_ok,
        "每条 difference.record_key 都能在两个坐标的记录中找到",
        not_found or "全部可定位",
    )

    # ---- 适用性 ----
    applicability = decision.get("applicability") or {}
    expected_app = _get(entry, "decision", "applicability") or {}
    primary = applicability.get("primary") or {}
    contrast = applicability.get("contrast") or {}
    reason = contrast.get("not_adopted_reason")
    tokens = expected_app.get("contrast_not_adopted_reason_contains") or []
    tokens_ok, missing_tokens = _contains_all(reason, tokens)
    applicability_ok = (
        primary.get("adopted") is expected_app.get("primary_adopted", True)
        and contrast.get("adopted") is expected_app.get("contrast_adopted", False)
        and isinstance(reason, str) and bool(reason.strip())
        and tokens_ok
    )
    checks.add(
        "applicability",
        applicability_ok,
        {"primary.adopted": expected_app.get("primary_adopted", True),
         "contrast.adopted": expected_app.get("contrast_adopted", False),
         "contrast.not_adopted_reason 含": tokens},
        {"primary.adopted": primary.get("adopted"),
         "contrast.adopted": contrast.get("adopted"),
         "contrast.not_adopted_reason": reason,
         "missing_tokens": missing_tokens},
        "未采用坐标必须有排除理由，且不得用于本案结论",
    )

    # ---- verify 门与坐标结果 ----
    expected_verify = entry.get("verify") or {}
    gates_ok = (
        verify.get("outcome") == expected_verify.get("outcome")
        and verify.get("exit_code") == expected_verify.get("exit_code")
        and _get(verify, "recompute", "status") == expected_verify.get("recompute_status")
        and _get(verify, "recompute", "mode") == expected_verify.get("recompute_mode")
        and verify.get("numbers_source") == expected_verify.get("numbers_source")
        and verify.get("trusted_decision_numbers")
        is expected_verify.get("trusted_decision_numbers")
        and _get(verify, "integrity", "decision_sha256_matched")
        is expected_verify.get("integrity_decision_sha256_matched")
        and _get(verify, "stale", "is_stale") is expected_verify.get("stale")
    )
    checks.add(
        "verify.gates",
        gates_ok,
        {"outcome": expected_verify.get("outcome"),
         "exit_code": expected_verify.get("exit_code"),
         "recompute.status": expected_verify.get("recompute_status"),
         "recompute.mode": expected_verify.get("recompute_mode"),
         "numbers_source": expected_verify.get("numbers_source"),
         "trusted_decision_numbers": expected_verify.get("trusted_decision_numbers"),
         "integrity.decision_sha256_matched":
             expected_verify.get("integrity_decision_sha256_matched"),
         "stale": expected_verify.get("stale")},
        {"outcome": verify.get("outcome"),
         "exit_code": verify.get("exit_code"),
         "recompute.status": _get(verify, "recompute", "status"),
         "recompute.mode": _get(verify, "recompute", "mode"),
         "numbers_source": verify.get("numbers_source"),
         "trusted_decision_numbers": verify.get("trusted_decision_numbers"),
         "integrity.decision_sha256_matched":
             _get(verify, "integrity", "decision_sha256_matched"),
         "stale": _get(verify, "stale", "is_stale")},
        "verify 只认事实卡重跑：matched/0、独立重跑、不信任 decision 数值、非 stale",
    )

    counts_ok = (
        _get(verify, "recompute", "records_compared")
        == expected_verify.get("records_compared")
        and _get(verify, "recompute", "records_matched")
        == expected_verify.get("records_matched")
        and _get(verify, "recompute", "first_divergence") is None
    )
    checks.add(
        "verify.counts",
        counts_ok,
        {"records_compared": expected_verify.get("records_compared"),
         "records_matched": expected_verify.get("records_matched"),
         "first_divergence": None},
        {"records_compared": _get(verify, "recompute", "records_compared"),
         "records_matched": _get(verify, "recompute", "records_matched"),
         "first_divergence": _get(verify, "recompute", "first_divergence")},
        "matched 必须全量比对且无第一处分歧",
    )

    coordinate_results = verify.get("coordinate_results") or []
    per = expected_verify.get("records_per_coordinate") or [0, 0]
    amounts = expected_verify.get("coordinate_amounts") or []
    verify_coords_ok = isinstance(coordinate_results, list) and len(coordinate_results) == 2
    verify_coord_detail = []
    if verify_coords_ok:
        for index, item in enumerate(coordinate_results):
            expected_coordinate = exp_coords[index]
            actual_ruleset = item.get("ruleset") or {}
            ok = (
                item.get("coordinate_index") == index
                and item.get("coordinate_role") == ("primary" if index == 0 else "contrast")
                and item.get("year") == expected_coordinate.get("year")
                and item.get("region") == expected_coordinate.get("region")
                and actual_ruleset.get("pack_file") == expected_coordinate.get("pack_file")
                and actual_ruleset.get("pack_sha256") == expected_coordinate.get("pack_sha256")
                and item.get("facts_sha256") == matter_facts
                and money(item.get("recomputed_result_amount")) == money(amounts[index])
                and item.get("recomputed_verdict") == "pass"
                and item.get("exit_code") == 0
                and item.get("records_compared") == per[index]
                and item.get("records_matched") == per[index]
            )
            verify_coords_ok = verify_coords_ok and ok
            verify_coord_detail.append({
                "coordinate_index": index,
                "amount": item.get("recomputed_result_amount"),
                "records": [item.get("records_matched"), item.get("records_compared")],
            })
    checks.add(
        "verify.coordinates",
        verify_coords_ok,
        {"amounts": amounts, "records_per_coordinate": per,
         "recomputed_verdict": "pass", "exit_code": 0},
        verify_coord_detail,
        "两坐标由事实卡重跑：金额/记录计数/规则包身份/事实哈希一致",
    )

    # ---- 明文卫生：绝对路径/运行时时间戳 ----
    texts = {
        "matter": canonical_bytes(matter).decode("utf-8"),
        "decision": canonical_bytes(decision).decode("utf-8"),
        "verify": canonical_bytes(verify).decode("utf-8"),
    }
    path_hits = {name: _ABS_PATH_RE.findall(text) for name, text in texts.items()}
    time_hits = {name: _TIMESTAMP_RE.findall(text) for name, text in texts.items()}
    checks.add(
        "hygiene.no_absolute_paths",
        not any(path_hits.values()),
        "三件套内不得出现盘符绝对路径或 file://",
        path_hits,
    )
    checks.add(
        "hygiene.no_timestamps",
        not any(time_hits.values()),
        "三件套内不得出现 HH:MM:SS 运行时时间戳",
        time_hits,
    )


def _file_expected(spec):
    if not isinstance(spec, dict):
        return None
    allowed = [spec.get("sha256")]
    if spec.get("sha256_alt"):
        allowed.append(spec["sha256_alt"])
    return allowed


def _file_digest_ok(raw, spec):
    allowed = _file_expected(spec)
    if not allowed:
        return False
    return sha256_bytes(raw) in allowed


# ---------------------------------------------------------------------------
# 入口
# ---------------------------------------------------------------------------
def build_parser():
    parser = argparse.ArgumentParser(
        prog="review_decision",
        description="R2 只读核对：三件套 × 独立期望表（不重跑器官、不写文件）",
    )
    parser.add_argument("--matter", required=True, help="matter JSON 路径")
    parser.add_argument("--decision", required=True, help="decision JSON 路径")
    parser.add_argument("--verify", required=True, help="verify JSON 路径")
    parser.add_argument("--expected", default=DEFAULT_EXPECTED,
                        help="期望表 JSON（缺省 docs/r2-clauseproof-expected-values.json）")
    parser.add_argument("--json", action="store_true", help="机器可读输出")
    return parser


def _emit(payload, as_json):
    if as_json:
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return
    print("review_decision :: %s" % payload["status"])
    for item in payload["checks"]:
        print("[%s] %s" % (item["status"], item["id"]))
        if item["status"] != "PASS":
            print("    expected: %s" % json.dumps(item["expected"], ensure_ascii=False))
            print("    actual  : %s" % json.dumps(item["actual"], ensure_ascii=False))
        if item.get("note"):
            print("    note    : %s" % item["note"])
    if payload["status"] != "pass":
        print("未通过项：%s" % ", ".join(
            item["id"] for item in payload["checks"] if item["status"] != "PASS"))
    print("read_only=true；本工具不判断规则/数值正确性，详见 not_checks。")


def main(argv=None):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace") if hasattr(
        sys.stdout, "reconfigure") else None
    args = build_parser().parse_args(argv)
    checks = Checks()
    try:
        table, _table_raw = load_json(args.expected, "期望表")
        errors = _expected_errors(table)
        if errors:
            raise InputError("期望表自相矛盾：%s" % "；".join(errors[:5]))
        matter, matter_raw = load_json(args.matter, "matter")
        decision, decision_raw = load_json(args.decision, "decision")
        verify, verify_raw = load_json(args.verify, "verify")

        for kind, document in (("matter", matter), ("decision", decision),
                               ("decision-verify", verify)):
            problems = schema_errors(kind, document)
            checks.add("schema.%s" % kind, not problems,
                       "schema VALID（%s.schema.json）" % kind,
                       problems[:5] if problems else "VALID")
            if problems:
                raise InputError("%s schema 不合法：%s" % (kind, problems[0]))

        pack_id = detect_domain(matter, table)
        entry = table["domains"][pack_id]
        run_checks(checks, matter, matter_raw, decision, decision_raw,
                   verify, verify_raw, entry)
    except InputError as exc:
        checks.add("input.valid", False,
                   "三件套与期望表可读、schema 合法、领域已登记",
                   str(exc))
        payload = {
            "status": "invalid_input",
            "checks": checks.items,
            "read_only": True,
            "not_checks": NOT_CHECKS,
            "exit_code": 2,
        }
        _emit(payload, args.json)
        return 2

    failed = checks.failed()
    status = "fail" if failed else "pass"
    payload = {
        "status": status,
        "checks": checks.items,
        "read_only": True,
        "not_checks": NOT_CHECKS,
        "exit_code": 1 if failed else 0,
    }
    _emit(payload, args.json)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())