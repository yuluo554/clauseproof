"""R2 产品层的两类失败：输入不合法（2）与契约违约（3）。

R2.1a 的聚合退出码按 ``docs/r2-clauseproof-contract.md`` §5 执行：

* :class:`R2InputError` → 2：缺事项日期/地区、坐标不是 2 项、两坐标相同、
  未知年度、主坐标与事项时点不一致、事实值非法；
* :class:`R2ContractError` → 3：schema/哈希/ID/文件名/staging 违约、
  ``accepted``/``final``、unverified 出确定结论、ruleset 身份不符。

``decision`` 的 `pass/fail` 与阻断 pending 属于**交付结论**（1），不是异常；
由命令返回聚合码，不在这里抛。
"""

from clauseproof.core.ledger import EXIT_CONTRACT, EXIT_INPUT


class R2Error(Exception):
    """R2 运行时错误基类；``exit_code`` 是 CLI 聚合码。"""

    exit_code = EXIT_CONTRACT


class R2InputError(R2Error):
    """输入不合法（聚合码 2）。"""

    exit_code = EXIT_INPUT


class R2ContractError(R2Error):
    """契约违约（聚合码 3）。"""

    exit_code = EXIT_CONTRACT


__all__ = ["R2Error", "R2InputError", "R2ContractError"]