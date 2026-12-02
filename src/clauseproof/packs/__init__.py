"""器官目录：每个器官一个子包 ``<slug>/``。

器官**只实现判定**（``input → evaluate``），不声明自己在注册表里的身份，
也不在导入时挂钩子；唯一的声明点在 :mod:`clauseproof.packs.registry`。
"""

from clauseproof.packs.registry import BUILTIN_MODULES, load_builtin

__all__ = ["BUILTIN_MODULES", "load_builtin"]
