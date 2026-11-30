"""R2 matter：草稿校验、staging 落盘、事实卡到器官 subject 的适配。

三条口径不可混：

1. **输入门（2）**：缺事项日期/地区、坐标不是恰好 2 项、两坐标相同、领域坐标
   取值非法（年度未注册、地区未登记）、主坐标 year/region 与事项时点不一致、
   事实值非法、事实卡缺该领域必需事实；
2. **契约门（3）**：schema、safeId/保留名、哈希、staging 文件名、规则包身份、
   两坐标 ``pack_id`` 混用/未知领域；
3. **事实完整性**：由领域适配器声明必需事实；缺一条 → 2（无法重算，不得硬编码
   或默认最新年度）。事实卡里不放地区/年度（地区/年度只由坐标提供），
   保证 ``facts_sha256`` 跨坐标一致。

R2.2a 起领域由 ``coordinates[].ruleset.pack_id`` 识别（``income-tax`` /
``labor-entitlement``）；本模块只做通用门与分派，专业规则一律在器官里。
"""

import copy
import json
import os
from pathlib import Path
from typing import Any, Dict, List, Tuple

from clauseproof.r2.adapters.income_tax import (
    ALLOWED_YEARS,
    REQUIRED_FACTS,
)
from clauseproof.r2.canon import (
    content_sha256,
    facts_sha256,
    is_date_string,
    is_safe_id,
    money,
)
from clauseproof.r2.domains import (
    DomainAdapter,
    get_domain,
    resolve_adapter,
    shared_pack_id,
)
from clauseproof.r2.errors import R2ContractError, R2InputError
from clauseproof.r2.schema import validate_document

SCHEMA_VERSION = "r2.0"
#: 兼容常量：R2.1 单域实现时的唯一领域。R2.2a 起领域由 ``pack_id`` 识别。
SUPPORTED_PACK = "income-tax"

_FACT_KINDS = ("amount", "count", "ratio", "date", "boolean", "text")


def safe_path(path: Any, base: Any = None) -> Path:
    """解析路径；给出 base 时要求结果落在 base 内（拒绝越界写入）。"""
    resolved = Path(os.fspath(path)).expanduser().resolve()
    if base is not None:
        root = Path(os.fspath(base)).expanduser().resolve()
        if resolved != root and root not in resolved.parents:
            raise R2InputError("路径越出允许目录：%s" % resolved)
    return resolved


def read_json(path: str) -> Any:
    target = safe_path(path)
    try:
        text = target.read_text(encoding="utf-8")
    except OSError as exc:
        raise R2InputError("无法读取 %s：%s" % (path, exc))
    try:
        return json.loads(text)
    except ValueError as exc:
        raise R2InputError("%s 不是合法 JSON：%s" % (path, exc))


def write_json(path: Any, obj: Any, base: Any = None) -> Path:
    target = safe_path(path, base=base)
    text = json.dumps(obj, ensure_ascii=False, indent=2) + "\n"
    target.write_text(text, encoding="utf-8", newline="\n")
    return target


# ---------------------------------------------------------------------------
# 输入门（2）
# ---------------------------------------------------------------------------
def validate_fact_value(fact: Any) -> None:
    """事实值非法 → 2；事实结构错误留给 schema（3）。"""
    if not isinstance(fact, dict):
        raise R2InputError("facts 的元素必须是对象")
    kind = fact.get("kind")
    value = fact.get("value")
    if kind == "amount":
        normalized = money(value) if isinstance(value, str) else None
        if normalized is None or normalized != value:
            raise R2InputError("事实 %s：amount 必须是两位小数金额字符串"
                               % fact.get("fact_id"))
    elif kind == "count":
        if not isinstance(value, int) or isinstance(value, bool) or value < 0:
            raise R2InputError("事实 %s：count 必须是非负整数" % fact.get("fact_id"))
    elif kind == "ratio":
        if not isinstance(value, str):
            raise R2InputError("事实 %s：ratio 必须是 0–1 字符串" % fact.get("fact_id"))
        try:
            ratio = float(value)
        except ValueError:
            raise R2InputError("事实 %s：ratio 必须是 0–1 字符串" % fact.get("fact_id"))
        if not 0.0 <= ratio <= 1.0:
            raise R2InputError("事实 %s：ratio 超出 0–1" % fact.get("fact_id"))
    elif kind == "date":
        if not is_date_string(value):
            raise R2InputError("事实 %s：date 必须是 YYYY-MM-DD" % fact.get("fact_id"))
    elif kind == "boolean":
        if not isinstance(value, bool):
            raise R2InputError("事实 %s：boolean 必须是布尔值" % fact.get("fact_id"))
    elif kind == "text":
        if not isinstance(value, str) or not value:
            raise R2InputError("事实 %s：text 必须是非空字符串" % fact.get("fact_id"))
    elif kind is not None:
        raise R2ContractError("事实 %s：kind 非法 %r" % (fact.get("fact_id"), kind))


def validate_input_gates(obj: Any, require_domain_facts: bool = False) -> int:
    """输入门；返回事项日期所属年度。只抛 2（结构/取值）或 3（领域/重复 fact_id）。"""
    if not isinstance(obj, dict):
        raise R2InputError("matter 必须是 JSON 对象")

    event = obj.get("event")
    if not isinstance(event, dict):
        raise R2InputError("缺少事项 event（event_date/region）")
    event_date = event.get("event_date")
    if not event_date:
        raise R2InputError("缺少事项日期 event.event_date")
    if not is_date_string(event_date):
        raise R2InputError("event.event_date 必须是 YYYY-MM-DD")
    if not event.get("region"):
        raise R2InputError("缺少事项地区 event.region")

    coordinates = obj.get("coordinates")
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        raise R2InputError("coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）")
    if coordinates[0] == coordinates[1]:
        raise R2InputError("主坐标与对照坐标不得相同")
    for index, coordinate in enumerate(coordinates):
        if not isinstance(coordinate, dict):
            raise R2InputError("coordinates[%d] 必须是对象" % index)

    # 领域只看 pack_id：两坐标必须相同且已注册（混用 → 3，不取第一个）。
    adapter = resolve_adapter(obj)
    adapter.check_event(event)
    for index, coordinate in enumerate(coordinates):
        adapter.check_coordinate(index, coordinate, event)
    adapter.check_primary(event, coordinates[0])

    facts = obj.get("facts")
    if not isinstance(facts, list) or not facts:
        raise R2InputError("facts 必须是非空数组")
    seen: Dict[str, int] = {}
    for index, fact in enumerate(facts):
        validate_fact_value(fact)
        fact_id = fact.get("fact_id")
        if isinstance(fact_id, str):
            if fact_id in seen:
                raise R2ContractError("fact_id 重复：%s" % fact_id)
            seen[fact_id] = index

    if require_domain_facts:
        adapter.require_fact_values(facts)
    return int(str(event_date)[:4])


def require_income_tax_fact_values(facts: List[dict]) -> None:
    """兼容 R2.1：income-tax 需要六条具名事实且 kind/unit 匹配。"""
    get_domain(SUPPORTED_PACK).require_fact_values(facts)


# ---------------------------------------------------------------------------
# 规则包身份（3）
# ---------------------------------------------------------------------------
def pack_id_of(obj: dict) -> str:
    """matter/草稿的两坐标共同 ``pack_id``（混用/未知 → 3）。"""
    if not isinstance(obj, dict):
        raise R2InputError("matter 必须是 JSON 对象")
    return shared_pack_id(obj.get("coordinates"))


def adapter_of(obj: dict) -> DomainAdapter:
    """matter/草稿的领域适配器。"""
    return resolve_adapter(obj)


def verify_ruleset_identities(coordinates: List[dict]) -> None:
    """兼容 R2.1：按 income-tax 随包注册表核对规则包身份。"""
    get_domain(SUPPORTED_PACK).verify_identities(coordinates)


# ---------------------------------------------------------------------------
# matter init
# ---------------------------------------------------------------------------
def normalize_draft(draft: Any) -> dict:
    """草稿 → 可落盘 matter（补 stale/storage/content_sha256，再校验 schema）。"""
    validate_input_gates(draft, require_domain_facts=False)
    adapter_of(draft).verify_identities(draft["coordinates"])

    provided_hash = draft.get("content_sha256")
    provided_storage = draft.get("storage")
    matter = copy.deepcopy(draft)
    matter.pop("content_sha256", None)
    matter.pop("storage", None)
    if "stale" not in matter:
        matter["stale"] = {"is_stale": False}

    matter_id = matter.get("matter_id")
    if not is_safe_id(matter_id):
        raise R2ContractError("matter_id 不是合法 safeId：%r" % (matter_id,))
    expected_storage = {
        "staging_dir": ".staging",
        "file_name": "%s.matter.json" % matter_id,
    }
    if provided_storage is not None and provided_storage != expected_storage:
        raise R2ContractError("storage 与契约暂存位不符：%r" % (provided_storage,))
    matter["storage"] = expected_storage

    computed = content_sha256(matter)
    if provided_hash is not None and provided_hash != computed:
        raise R2ContractError("提供的 content_sha256 与重算值不符")
    matter["content_sha256"] = computed

    errors = validate_document("matter", matter)
    if errors:
        raise R2ContractError("matter schema 违约：%s" % errors[0])
    return matter


def init_matter(request_path: str, out_dir: str) -> Tuple[dict, Path]:
    draft = read_json(request_path)
    matter = normalize_draft(draft)
    staging = safe_path(os.path.join(out_dir, ".staging"))
    staging.mkdir(parents=True, exist_ok=True)
    target = safe_path(staging / matter["storage"]["file_name"], base=staging)
    write_json(target, matter, base=staging)
    return matter, target


# ---------------------------------------------------------------------------
# 读取既有 matter（staging 或最终路径均可）
# ---------------------------------------------------------------------------
def load_matter(path: str) -> dict:
    matter = read_json(path)
    validate_input_gates(matter, require_domain_facts=False)
    errors = validate_document("matter", matter)
    if errors:
        raise R2ContractError("matter schema 违约：%s" % errors[0])
    if not is_safe_id(matter.get("matter_id")):
        raise R2ContractError("matter_id 不是合法 safeId")
    expected_storage = {
        "staging_dir": ".staging",
        "file_name": "%s.matter.json" % matter["matter_id"],
    }
    if matter.get("storage") != expected_storage:
        raise R2ContractError("matter.storage 与契约暂存位不符")
    if matter.get("content_sha256") != content_sha256(matter):
        raise R2ContractError("matter.content_sha256 与内容不符")
    adapter_of(matter).verify_identities(matter["coordinates"])
    return matter


def event_year(matter: dict) -> int:
    return int(matter["event"]["event_date"][:4])


def open_blocking_pending(matter: dict) -> List[dict]:
    return [
        item for item in matter.get("pending", ())
        if item.get("blocking") is True and item.get("status") == "open"
    ]


# ---------------------------------------------------------------------------
# 事实卡 → 器官 subject（兼容 R2.1 的 income-tax 便捷入口）
# ---------------------------------------------------------------------------
def subject_from_facts(facts: List[dict], year: int) -> dict:
    """同一事实卡 → income-tax 器官 subject；唯一随坐标变化的是 ``year``。

    事实值原样进入 subject，不做单位换算、不按年度改值。两个坐标的 subject
    去掉 ``year`` 后必须逐字段相等（由 :func:`assert_same_facts` 在运行时复核）。
    """
    return get_domain(SUPPORTED_PACK).build_subject(
        facts, {"year": year, "region": "CN"})


def assert_same_facts(facts: List[dict], years: Tuple[int, ...]) -> None:
    """兼容 R2.1：income-tax 主/对照 subject 除 year 外必须逐字段相同（3）。"""
    adapter = get_domain(SUPPORTED_PACK)
    coordinates = [{"year": year, "region": "CN"} for year in years]
    adapter.assert_same_facts(facts, coordinates)


__all__ = [
    "SCHEMA_VERSION",
    "SUPPORTED_PACK",
    "ALLOWED_YEARS",
    "REQUIRED_FACTS",
    "safe_path",
    "read_json",
    "write_json",
    "validate_fact_value",
    "validate_input_gates",
    "require_income_tax_fact_values",
    "verify_ruleset_identities",
    "pack_id_of",
    "adapter_of",
    "normalize_draft",
    "init_matter",
    "load_matter",
    "event_year",
    "open_blocking_pending",
    "subject_from_facts",
    "assert_same_facts",
    "facts_sha256",
]