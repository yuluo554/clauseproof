"""判定调度：把注册表、条文库与账本组装成一次 ``check`` 运行。

这里没有 argparse、没有打印、没有 CLI 概念；CLI 只把已校验的参数交进来。
"""

from typing import Tuple

from clauseproof.core.basis import Basis
from clauseproof.core.ledger import Report
from clauseproof.core.registry import get
from clauseproof.io.jsonio import read_subject, subject_label

PRODUCT = "clauseproof"


def run_check(slug: str, source: str, basis_path: str = None) -> Tuple[Report, int]:
    """执行一次器官判定，返回 ``(账本, 退出码)``。"""
    pack = get(slug)
    subject = read_subject(source)
    missing = [name for name in pack.input_fields if name not in subject]
    if missing:
        raise ValueError("输入缺少必填字段：%s" % ", ".join(missing))
    basis = Basis.from_json(basis_path) if basis_path else Basis.empty()
    report = Report(
        product=PRODUCT,
        organ=pack.slug,
        organ_version=pack.version,
        subject=subject_label(source),
        findings=tuple(pack.evaluate(subject, basis)),
    )
    return report, report.exit_code()
