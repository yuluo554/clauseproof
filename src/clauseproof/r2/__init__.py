"""R2 产品层（R2.1b）：matter 初始化/判定、decision 组装与独立重跑核验。

模块分工：

* :mod:`clauseproof.r2.canon` —— 规范化 JSON、哈希链、safeId；
* :mod:`clauseproof.r2.schema` —— 三份 schema 的必要子集校验；
* :mod:`clauseproof.r2.matter` —— 草稿门、staging、事实卡 → 器官 subject；
* :mod:`clauseproof.r2.decision` —— 主/对照各跑一次器官、组契约判定书；
* :mod:`clauseproof.r2.verify` —— 事实卡独立重跑、逐项比对、发布门。

R2.1a 的 ``matter init`` / ``matter decide`` / ``decision assemble`` 只写
``<out>/.staging/``；R2.1b 的 ``decision verify`` 只有独立重跑完全一致时才发布
最终三件套，失败只写 staging verify。
"""

from clauseproof.r2.errors import R2ContractError, R2Error, R2InputError

__all__ = ["R2Error", "R2InputError", "R2ContractError"]