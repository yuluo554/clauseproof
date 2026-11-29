"""R2 产品层（R2.1a）：matter 初始化/判定与 decision 组装。

模块分工：

* :mod:`clauseproof.r2.canon` —— 规范化 JSON、哈希链、safeId；
* :mod:`clauseproof.r2.schema` —— 三份 schema 的必要子集校验；
* :mod:`clauseproof.r2.matter` —— 草稿门、staging、事实卡 → 器官 subject；
* :mod:`clauseproof.r2.decision` —— 主/对照各跑一次器官、组契约判定书。

R2.1a 不实现 ``decision verify``，不发布最终 matter/decision 文件；
最终发布留给 R2.1b 的 verify 门。
"""

from clauseproof.r2.errors import R2ContractError, R2Error, R2InputError

__all__ = ["R2Error", "R2InputError", "R2ContractError"]