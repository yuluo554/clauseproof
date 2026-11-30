"""R2 领域适配器实现（一个领域一个模块，便于逐域审阅）。

``income_tax`` 是 R2.1 单域映射的原样迁入（输出值不变）；
``labor_entitlement`` 是 R2.2a 新增第二核心域（经济补偿切片）。

适配器只做映射：不 import 器官的内部规则模块，只通过注册 Pack 的
``evaluate(subject, basis)`` 与 ``Basis`` 取数与锚定。
"""

__all__ = ["income_tax", "labor_entitlement"]