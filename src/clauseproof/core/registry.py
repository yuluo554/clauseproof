"""注册表机制（不是器官清单）。

本模块只提供 ``Pack`` 类型与注册表读写；**不认识任何器官、不做任何扫描**。
16 个器官的唯一显式声明集中在 :mod:`clauseproof.packs.registry`。
"""

import re
from dataclasses import dataclass
from typing import Callable, Iterable, Mapping, Sequence, Tuple

from clauseproof.core.basis import Basis
from clauseproof.core.ledger import Finding

SLUG_PATTERN = re.compile(r"^[a-z][a-z0-9-]*$")


class PackMissing(Exception):
    """注册表里没有这个器官。"""


@dataclass(frozen=True)
class Pack:
    """一个条文判定器官。"""

    slug: str
    version: str
    summary: str
    input_fields: Tuple[str, ...]
    evaluate: Callable[[Mapping, Basis], Iterable[Finding]]

    def __post_init__(self) -> None:
        if not SLUG_PATTERN.match(self.slug or ""):
            raise ValueError("器官 slug 非法（要求 ^[a-z][a-z0-9-]*$）：%r" % (self.slug,))
        for name, value in (("version", self.version), ("summary", self.summary)):
            if not value or not str(value).strip():
                raise ValueError("器官字段为空：%s" % name)
        if not self.input_fields:
            raise ValueError("器官 %s 未声明输入字段" % self.slug)
        if not callable(self.evaluate):
            raise ValueError("器官 %s 的 evaluate 不可调用" % self.slug)

    def as_dict(self) -> dict:
        return {
            "slug": self.slug,
            "version": self.version,
            "summary": self.summary,
            "input_fields": list(self.input_fields),
        }


_REGISTRY = {}


def register(pack: Pack, replace: bool = False) -> Pack:
    """登记一个器官；重复 slug 默认报错。"""
    if not isinstance(pack, Pack):
        raise ValueError("register 只接受 Pack 实例")
    if pack.slug in _REGISTRY and not replace:
        raise ValueError("器官重复注册：%s" % pack.slug)
    _REGISTRY[pack.slug] = pack
    return pack


def contains(slug: str) -> bool:
    return slug in _REGISTRY


def get(slug: str) -> Pack:
    try:
        return _REGISTRY[slug]
    except KeyError:
        raise PackMissing("未注册的器官：%s" % slug)


def all_packs() -> Sequence[Pack]:
    """按 slug 排序返回全部器官（顺序确定，输出可复现）。"""
    return tuple(_REGISTRY[slug] for slug in sorted(_REGISTRY))
