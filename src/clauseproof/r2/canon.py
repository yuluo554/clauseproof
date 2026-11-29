"""R2 规范化 JSON、哈希链与 safeId 的唯一实现。

契约（``docs/r2-clauseproof-contract.md`` §1.3）：

    json.dumps(obj, ensure_ascii=False, sort_keys=True,
               separators=(",", ":")).encode("utf-8")

``content_sha256`` 覆盖对象去掉自身 ``content_sha256`` 后的规范化 JSON；
``artifact_sha256`` 再额外去掉 ``integrity.artifact_sha256``。
``facts_sha256`` 只覆盖事实数组（不含 year/region/ruleset）。
"""

import copy
import hashlib
import json
import re
from datetime import date
from decimal import Decimal, ROUND_HALF_UP
from typing import Any, Optional

SAFE_ID_PATTERN = re.compile(
    r"^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,62}[A-Za-z0-9])?$"
)
RESERVED_NAME_PATTERN = re.compile(
    r"^([Cc][Oo][Nn]|[Pp][Rr][Nn]|[Aa][Uu][Xx]|[Nn][Uu][Ll]|"
    r"[Cc][Oo][Mm][1-9]|[Ll][Pp][Tt][1-9])(\..*)?$"
)
_AMOUNT_PATTERN = re.compile(r"^-?[0-9]+\.[0-9]{2}$")
_DATE_PATTERN = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
_CENT = Decimal("0.01")


def canonical_bytes(obj: Any) -> bytes:
    """契约规定的规范化 JSON 字节（UTF-8、键排序、紧凑分隔符、无尾随换行）。"""
    return json.dumps(
        obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode("utf-8")


def sha256_json(obj: Any) -> str:
    return hashlib.sha256(canonical_bytes(obj)).hexdigest()


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def content_sha256(obj: Any) -> str:
    """对象内容哈希：去掉自身 ``content_sha256`` 后规范化。"""
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    return sha256_json(body)


def artifact_sha256(obj: Any) -> str:
    """工件字节哈希：再去掉 ``integrity.artifact_sha256``，只证明字节未改。"""
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    integrity = body.get("integrity")
    if isinstance(integrity, dict):
        integrity.pop("artifact_sha256", None)
    return sha256_json(body)


def facts_sha256(facts: Any) -> str:
    return sha256_json(facts)


def is_safe_id(value: Any) -> bool:
    if not isinstance(value, str):
        return False
    if not SAFE_ID_PATTERN.match(value):
        return False
    return not RESERVED_NAME_PATTERN.match(value)


def is_date_string(value: Any) -> bool:
    if not isinstance(value, str) or not _DATE_PATTERN.match(value):
        return False
    try:
        date.fromisoformat(value)
    except ValueError:
        return False
    return True


def is_amount_string(value: Any) -> bool:
    return isinstance(value, str) and bool(_AMOUNT_PATTERN.match(value))


def money(value: Any) -> Optional[str]:
    """把 JSON 数值/字符串金额规范成两位小数；不可解析 → None。"""
    if value is None or value == "":
        return None
    try:
        number = Decimal(str(value))
    except (ArithmeticError, ValueError):
        return None
    if not number.is_finite():
        return None
    return str(number.quantize(_CENT, rounding=ROUND_HALF_UP))


def money_delta(primary: Any, contrast: Any) -> Optional[str]:
    """``contrast − primary``，两位小数；任一侧不可解析 → None。"""
    left = money(primary)
    right = money(contrast)
    if left is None or right is None:
        return None
    return money(Decimal(right) - Decimal(left))


__all__ = [
    "SAFE_ID_PATTERN",
    "RESERVED_NAME_PATTERN",
    "canonical_bytes",
    "sha256_json",
    "sha256_file",
    "content_sha256",
    "artifact_sha256",
    "facts_sha256",
    "is_safe_id",
    "is_date_string",
    "is_amount_string",
    "money",
    "money_delta",
]