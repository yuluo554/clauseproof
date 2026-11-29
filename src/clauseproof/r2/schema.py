"""R2 契约 schema 校验（JSON Schema draft-07 的必要子集）。

运行时不引入第三方依赖（产品口径：零第三方运行时依赖）。三份 schema 只用到
本模块实现的这些关键字：

    type / const / enum / pattern / minLength / maxLength / minimum / maximum
    required / properties / additionalProperties / items / minItems / maxItems
    uniqueItems / allOf / oneOf / if / then / not / $ref / format(date)

schema 文件位于仓内 ``docs/schemas/``；安装态若未携带该目录，调用方仍应以
``r2.matter`` / ``r2.decision`` 的语义校验兜底（本模块返回空错误列表，不静默
把 schema 校验当成已通过——命令行会在语义校验层拒绝非法对象）。
"""

import json
import os
import re
from datetime import date
from typing import Any, Dict, List, Optional

_SCHEMA_DIR = os.path.join(
    os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(
        os.path.abspath(__file__))))),
    "docs",
    "schemas",
)


def schema_path(kind: str) -> str:
    return os.path.join(_SCHEMA_DIR, "%s.schema.json" % kind)


def load_schema(kind: str) -> Optional[dict]:
    path = schema_path(kind)
    if not os.path.isfile(path):
        return None
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def validate_document(kind: str, obj: Any) -> List[str]:
    """按仓内 schema 校验；schema 缺失时返回空列表（由语义层兜底）。"""
    schema = load_schema(kind)
    if schema is None:
        return []
    return validate(obj, schema)


# ---------------------------------------------------------------------------
# 校验器
# ---------------------------------------------------------------------------
def validate(obj: Any, schema: Any, root: Optional[dict] = None,
             path: str = "$") -> List[str]:
    """返回错误消息列表；空列表 = 通过。"""
    if root is None:
        root = schema
    if not isinstance(schema, dict):
        return []

    if "$ref" in schema:
        target = _resolve_ref(root, schema["$ref"])
        if target is None:
            return ["%s: 无法解析 $ref %s" % (path, schema["$ref"])]
        return validate(obj, target, root, path)

    errors: List[str] = []

    expected = schema.get("type")
    if expected is not None and not _type_matches(obj, expected):
        return ["%s: 类型应为 %s，实为 %s" % (path, expected, type(obj).__name__)]

    if "const" in schema and not _same(obj, schema["const"]):
        errors.append("%s: 应为常量 %r，实为 %r" % (path, schema["const"], obj))

    if "enum" in schema and not any(_same(obj, item) for item in schema["enum"]):
        errors.append("%s: 不在枚举 %r 中（实为 %r）" % (path, schema["enum"], obj))

    if isinstance(obj, str):
        pattern = schema.get("pattern")
        if pattern is not None and not re.search(pattern, obj):
            errors.append("%s: 不匹配 pattern %s（实为 %r）" % (path, pattern, obj))
        if "minLength" in schema and len(obj) < schema["minLength"]:
            errors.append("%s: 长度小于 %d" % (path, schema["minLength"]))
        if "maxLength" in schema and len(obj) > schema["maxLength"]:
            errors.append("%s: 长度大于 %d" % (path, schema["maxLength"]))
        if schema.get("format") == "date":
            try:
                date.fromisoformat(obj)
            except ValueError:
                errors.append("%s: 不是合法日期 %r" % (path, obj))

    if _is_number(obj):
        if "minimum" in schema and obj < schema["minimum"]:
            errors.append("%s: 小于 minimum %r" % (path, schema["minimum"]))
        if "maximum" in schema and obj > schema["maximum"]:
            errors.append("%s: 大于 maximum %r" % (path, schema["maximum"]))

    if isinstance(obj, list):
        if "minItems" in schema and len(obj) < schema["minItems"]:
            errors.append("%s: 元素少于 %d" % (path, schema["minItems"]))
        if "maxItems" in schema and len(obj) > schema["maxItems"]:
            errors.append("%s: 元素多于 %d" % (path, schema["maxItems"]))
        if schema.get("uniqueItems") is True:
            seen = {}
            for index, item in enumerate(obj):
                key = json.dumps(item, ensure_ascii=False, sort_keys=True,
                                 separators=(",", ":"))
                if key in seen:
                    errors.append("%s: 第 %d 项与第 %d 项重复" % (path, index, seen[key]))
                else:
                    seen[key] = index
        item_schema = schema.get("items")
        if isinstance(item_schema, dict):
            for index, item in enumerate(obj):
                errors.extend(validate(item, item_schema, root, "%s[%d]" % (path, index)))

    if isinstance(obj, dict):
        for name in schema.get("required", ()):
            if name not in obj:
                errors.append("%s: 缺少必填字段 %s" % (path, name))
        properties = schema.get("properties", {})
        for name, sub_schema in properties.items():
            if name in obj:
                errors.extend(validate(obj[name], sub_schema, root, "%s.%s" % (path, name)))
        if schema.get("additionalProperties") is False:
            extras = sorted(set(obj) - set(properties))
            for name in extras:
                errors.append("%s: 不允许的字段 %s" % (path, name))

    for sub_schema in schema.get("allOf", ()):
        errors.extend(validate(obj, sub_schema, root, path))

    if isinstance(schema.get("oneOf"), list):
        matched = 0
        for option in schema["oneOf"]:
            if not validate(obj, option, root, path):
                matched += 1
        if matched != 1:
            errors.append("%s: oneOf 命中 %d 项（应恰好 1 项）" % (path, matched))

    if isinstance(schema.get("if"), dict):
        if not validate(obj, schema["if"], root, path):
            then_schema = schema.get("then")
            if isinstance(then_schema, dict):
                errors.extend(validate(obj, then_schema, root, path))

    if isinstance(schema.get("not"), dict):
        if not validate(obj, schema["not"], root, path):
            errors.append("%s: 命中 not 排除条件" % path)

    return errors


def _resolve_ref(root: dict, ref: str) -> Optional[dict]:
    if not ref.startswith("#/"):
        return None
    node: Any = root
    for part in ref[2:].split("/"):
        part = part.replace("~1", "/").replace("~0", "~")
        if not isinstance(node, dict) or part not in node:
            return None
        node = node[part]
    return node if isinstance(node, dict) else None


def _type_matches(obj: Any, expected: Any) -> bool:
    if isinstance(expected, list):
        return any(_type_matches(obj, item) for item in expected)
    if expected == "object":
        return isinstance(obj, dict)
    if expected == "array":
        return isinstance(obj, list)
    if expected == "string":
        return isinstance(obj, str)
    if expected == "integer":
        return isinstance(obj, int) and not isinstance(obj, bool)
    if expected == "number":
        return _is_number(obj)
    if expected == "boolean":
        return isinstance(obj, bool)
    if expected == "null":
        return obj is None
    return True


def _is_number(obj: Any) -> bool:
    return isinstance(obj, (int, float)) and not isinstance(obj, bool)


def _same(left: Any, right: Any) -> bool:
    """JSON 语义相等：布尔与数字不互相等同。"""
    if isinstance(left, bool) or isinstance(right, bool):
        return isinstance(left, bool) and isinstance(right, bool) and left == right
    return left == right


__all__ = ["schema_path", "load_schema", "validate_document", "validate"]