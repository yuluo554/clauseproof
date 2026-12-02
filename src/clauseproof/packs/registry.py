"""唯一显式器官注册表：16 个器官在此集中声明，别处不得再登记。

纪律：

* 清单是**写死的固定元组**，不是 pkgutil / entry-points / 目录扫描；
* 目录名带连字符（数据路径冻结，名字不可改），因此只能用 ``importlib`` 按字符串
  导入——但导入哪些名字由本文件唯一决定，不存在"发现"逻辑；
* 器官模块只暴露 ``SLUG / VERSION(或 ORG_VERSION) / SUMMARY / INPUT_FIELDS / evaluate``，
  不再自行注册；身份与实现的分离让依赖方向保持单向。

新增/退役器官只改本文件一处；器官数由 ``list`` 与测试共同锁定。
"""

import importlib
from typing import Sequence, Tuple

from clauseproof.core.registry import Pack, all_packs, contains, register

#: 16 个内置器官，按 slug 字典序（输出可复现）。
BUILTIN_MODULES: Tuple[str, ...] = (
    "bid-conformity",
    "ebike-limits",
    "extreme-terms",
    "food-label",
    "ghg-ledger",
    "income-tax",
    "labeling-claims",
    "labor-entitlement",
    "lease-terms",
    "occupational-surveillance",
    "patent-annuity",
    "petfood-label",
    "pipl-audit",
    "policy-review",
    "safety-fee",
    "two-tickets",
)


def load_builtin() -> Sequence[Pack]:
    """把固定清单登记进注册表（幂等；已登记的同名器官不会被覆盖）。"""
    for name in BUILTIN_MODULES:
        if contains(name):
            continue
        module = importlib.import_module("clauseproof.packs." + name)
        version = getattr(module, "ORG_VERSION", None) or module.VERSION
        register(
            Pack(
                slug=module.SLUG,
                version=version,
                summary=module.SUMMARY,
                input_fields=module.INPUT_FIELDS,
                evaluate=module.evaluate,
            )
        )
    return all_packs()


load_builtin()

__all__ = ["BUILTIN_MODULES", "load_builtin"]
