"""R2.1a matter：草稿校验、staging 落盘、事实卡到 income-tax 的适配。

三条口径不可混：

1. **输入门（2）**：缺事项日期/地区、坐标不是恰好 2 项、两坐标相同、未知年度
   （2019–2026 之外）、主坐标 year/region 与事项时点不一致、事实值非法；
2. **契约门（3）**：schema、safeId/保留名、哈希、staging 文件名、规则包身份；
3. **事实完整性**：``income-tax`` 需要六条具名事实；缺一条 → 2（无法重算，不得
   硬编码或默认最新年度）。

R2.1a 只写 ``<out>/.staging/<matter_id>.matter.json``，不发布最终文件。
"""

import copy
import json
import os
from pathlib import Path
from typing import Any, Dict, List, Tuple

from clauseproof.r2.canon import (
    content_sha256,
    facts_sha256,
    is_date_string,
    is_safe_id,
    money,
    sha256_file,
)
from clauseproof.r2.errors import R2ContractError, R2InputError
from clauseproof.r2.schema import validate_document

SCHEMA_VERSION = "r2.0"
SUPPORTED_PACK = "income-tax"
ALLOWED_YEARS = (2019, 2020, 2021, 2022, 2023, 2024, 2025, 2026)

#: income-tax 的具名事实（R2.1a 只支持这一组；顺序固定，便于报错可读）。
REQUIRED_FACTS = (
    ("FACT-MONTHLY-GROSS", "amount", "CNY"),
    ("FACT-MONTH-COUNT", "count", "months"),
    ("FACT-SPECIAL-DEDUCTION", "amount", "CNY"),
    ("FACT-CHILD-COUNT", "count", "persons"),
    ("FACT-CHILD-SHARE", "ratio", "ratio"),
    ("FACT-ELDERLY-ONLY-CHILD", "boolean", None),
)

_FACT_KINDS = ("amount", "count", "ratio", "date", "boolean", "text")


def _tax_registry():
    from importlib import import_module

    return import_module("clauseproof.packs.income-tax.registry")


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


def validate_input_gates(obj: Any, require_income_tax_facts: bool = False) -> int:
    """输入门；返回事项日期所属年度。只抛 2（结构/取值）或 3（重复 fact_id）。"""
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
    region = event.get("region")
    if not region:
        raise R2InputError("缺少事项地区 event.region")
    if region != "CN":
        raise R2InputError("R2.1a 仅支持 event.region=CN（不做第二地区）")

    coordinates = obj.get("coordinates")
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        raise R2InputError("coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）")
    if coordinates[0] == coordinates[1]:
        raise R2InputError("主坐标与对照坐标不得相同")
    for index, coordinate in enumerate(coordinates):
        if not isinstance(coordinate, dict):
            raise R2InputError("coordinates[%d] 必须是对象" % index)
        year = coordinate.get("year")
        if not isinstance(year, int) or isinstance(year, bool):
            raise R2InputError("coordinates[%d].year 必须是整数" % index)
        if year not in ALLOWED_YEARS:
            raise R2InputError("coordinates[%d].year=%d 未注册（允许 2019–2026）"
                               % (index, year))
        if coordinate.get("region") != "CN":
            raise R2InputError("coordinates[%d].region=%r 未注册（R2.1a 仅 CN）"
                               % (index, coordinate.get("region")))
    primary = coordinates[0]
    event_year = int(event_date[:4])
    if primary["year"] != event_year:
        raise R2InputError("主坐标 year=%d 与事项日期 %s 不一致"
                           % (primary["year"], event_date))
    if primary["region"] != region:
        raise R2InputError("主坐标 region=%r 与事项地区 %r 不一致"
                           % (primary["region"], region))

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

    if require_income_tax_facts:
        require_income_tax_fact_values(facts)
    return event_year


def require_income_tax_fact_values(facts: List[dict]) -> None:
    """事实完整性门：income-tax 需要六条具名事实且 kind/unit 匹配。"""
    index = {fact.get("fact_id"): fact for fact in facts if isinstance(fact, dict)}
    missing = [name for name, _kind, _unit in REQUIRED_FACTS if name not in index]
    if missing:
        raise R2InputError("事实卡缺少 income-tax 必需事实：%s" % ", ".join(missing))
    for name, kind, unit in REQUIRED_FACTS:
        fact = index[name]
        if fact.get("kind") != kind:
            raise R2InputError("事实 %s 的 kind 应为 %s，实为 %r"
                               % (name, kind, fact.get("kind")))
        if unit is not None and fact.get("unit") != unit:
            raise R2InputError("事实 %s 的 unit 应为 %s，实为 %r"
                               % (name, unit, fact.get("unit")))


# ---------------------------------------------------------------------------
# 规则包身份（3）
# ---------------------------------------------------------------------------
def verify_ruleset_identities(coordinates: List[dict]) -> None:
    registry = _tax_registry()
    try:
        manifest = registry.manifest()
    except (OSError, ValueError) as exc:
        raise R2ContractError("income-tax manifest 不可读：%s" % exc)
    entries = {int(entry["year"]): entry for entry in manifest.get("packs", ())}
    version = manifest.get("version")
    data_dir = registry.DATA_DIR
    for index, coordinate in enumerate(coordinates):
        ruleset = coordinate.get("ruleset")
        if not isinstance(ruleset, dict):
            raise R2ContractError("coordinates[%d] 缺少 ruleset 身份" % index)
        if ruleset.get("pack_id") != SUPPORTED_PACK:
            raise R2ContractError(
                "coordinates[%d].ruleset.pack_id=%r 不是 R2.1a 支持的 %s"
                % (index, ruleset.get("pack_id"), SUPPORTED_PACK))
        entry = entries.get(int(coordinate["year"]))
        if entry is None:
            raise R2InputError("coordinates[%d].year 无已注册规则包" % index)
        if ruleset.get("pack_file") != entry.get("file"):
            raise R2ContractError(
                "coordinates[%d].ruleset.pack_file=%r 与注册表 %r 不符"
                % (index, ruleset.get("pack_file"), entry.get("file")))
        if ruleset.get("pack_version") != version:
            raise R2ContractError(
                "coordinates[%d].ruleset.pack_version=%r 与规则包快照 %r 不符"
                % (index, ruleset.get("pack_version"), version))
        pack_path = safe_path(os.path.join(data_dir, entry["file"]), base=data_dir)
        actual = sha256_file(pack_path)
        if actual != entry.get("sha256"):
            raise R2ContractError(
                "随包规则包 %s 字节与 manifest 登记不符" % entry["file"])
        if ruleset.get("pack_sha256") != actual:
            raise R2ContractError(
                "coordinates[%d].ruleset.pack_sha256 与真实文件不符"
                % index)


# ---------------------------------------------------------------------------
# matter init
# ---------------------------------------------------------------------------
def normalize_draft(draft: Any) -> dict:
    """草稿 → 可落盘 matter（补 stale/storage/content_sha256，再校验 schema）。"""
    validate_input_gates(draft, require_income_tax_facts=False)
    verify_ruleset_identities(draft["coordinates"])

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
    validate_input_gates(matter, require_income_tax_facts=False)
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
    verify_ruleset_identities(matter["coordinates"])
    return matter


def event_year(matter: dict) -> int:
    return int(matter["event"]["event_date"][:4])


def open_blocking_pending(matter: dict) -> List[dict]:
    return [
        item for item in matter.get("pending", ())
        if item.get("blocking") is True and item.get("status") == "open"
    ]


# ---------------------------------------------------------------------------
# 事实卡 → income-tax subject（两个坐标只改变 year）
# ---------------------------------------------------------------------------
def subject_from_facts(facts: List[dict], year: int) -> dict:
    """同一事实卡 → 器官 subject；唯一随坐标变化的是 ``year``。

    事实值原样进入 subject，不做单位换算、不按年度改值。两个坐标的 subject
    去掉 ``year`` 后必须逐字段相等（由 :func:`assert_same_facts` 在运行时复核）。
    """
    index = {fact["fact_id"]: fact for fact in facts}
    return {
        "year": int(year),
        "uniform_month": {
            "gross": index["FACT-MONTHLY-GROSS"]["value"],
            "special_deduction": index["FACT-SPECIAL-DEDUCTION"]["value"],
        },
        "month_count": index["FACT-MONTH-COUNT"]["value"],
        "special_additional_claims": [
            {
                "item": "child_education",
                "children": index["FACT-CHILD-COUNT"]["value"],
                "share_ratio": index["FACT-CHILD-SHARE"]["value"],
            },
            {
                "item": "support_elderly",
                "only_child": index["FACT-ELDERLY-ONLY-CHILD"]["value"],
            },
        ],
    }


def assert_same_facts(facts: List[dict], years: Tuple[int, ...]) -> None:
    """自证：主/对照 subject 除 year 外逐字段相同，否则契约违约（3）。"""
    subjects = []
    for year in years:
        subject = subject_from_facts(facts, year)
        subject.pop("year")
        subjects.append(subject)
    for other in subjects[1:]:
        if other != subjects[0]:
            raise R2ContractError("主/对照 subject 除 year 外不一致：事实值被改动")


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
    "normalize_draft",
    "init_matter",
    "load_matter",
    "event_year",
    "open_blocking_pending",
    "subject_from_facts",
    "assert_same_facts",
    "facts_sha256",
]