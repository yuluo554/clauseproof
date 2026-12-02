"""唯一入口：参数解析 + 调度（业务在 ``core/`` ``packs/`` ``r2/``，呈现与 IO 在 ``io/``）。

    clauseproof list [--json]
    clauseproof check <slug> --input <file|-> [--basis <file>] [--json]
    clauseproof matter init --request <file> --out <dir> [--json]
    clauseproof matter decide --matter <file> --basis <file> --out <dir> [--json]
    clauseproof decision assemble --matter <file> --basis <file> --out <dir> [--json]
    clauseproof decision verify --matter <file> --basis <file> --out <dir>
                                [--decision <file>] [--json]

退出码：0 完成 / 1 交付不通过 / 2 输入不合法 / 3 契约违约。
契约见 ``docs/contracts.md``，旧入口迁移见 ``docs/migration.md``。
"""

import argparse
import sys

from clauseproof import __version__
from clauseproof.core.basis import BasisMissing
from clauseproof.core.ledger import EXIT_CONTRACT, EXIT_INPUT, EXIT_OK, ContractError
from clauseproof.core.registry import PackMissing, all_packs
from clauseproof.io import render
from clauseproof.packs.registry import load_builtin  # noqa: F401  导入即装载固定清单
from clauseproof.packs.service import run_check
from clauseproof.r2 import R2ContractError, R2InputError
from clauseproof.r2.decision import (
    assemble as r2_assemble,
    decide as r2_decide,
    load_basis as r2_load_basis,
    write_decision as r2_write_decision,
)
from clauseproof.r2.matter import (
    init_matter as r2_init_matter,
    load_matter as r2_load_matter,
    pack_id_of as r2_pack_id_of,
)
from clauseproof.r2.verify import (
    default_decision_path as r2_default_decision_path,
    read_decision as r2_read_decision,
    verify_and_publish as r2_verify_and_publish,
)

PRODUCT = "clauseproof"


def build_parser() -> argparse.ArgumentParser:
    """只声明参数，不含任何判定逻辑。"""
    parser = argparse.ArgumentParser(
        prog="clauseproof",
        description="条文判定引擎：中文法规/国标条文 → 可复算判定 + 条款锚点",
    )
    parser.add_argument("--version", action="version", version="%s %s" % (PRODUCT, __version__))
    subparsers = parser.add_subparsers(dest="command")

    list_parser = subparsers.add_parser("list", help="列出已注册的器官")
    list_parser.add_argument("--json", action="store_true", help="机器可读输出")

    check_parser = subparsers.add_parser("check", help="用某个器官做一次判定")
    check_parser.add_argument("slug", help="器官 slug")
    check_parser.add_argument("--input", required=True, help="输入 JSON 路径；- 表示 stdin")
    check_parser.add_argument("--basis", help="条文库 JSON 路径（缺省=空条文库）")
    check_parser.add_argument("--json", action="store_true", help="机器可读输出")

    matter_parser = subparsers.add_parser(
        "matter", help="R2 事项：init（写 staging）/ decide（只读判定）")
    matter_actions = matter_parser.add_subparsers(
        dest="matter_command", metavar="{init,decide}")
    matter_init = matter_actions.add_parser(
        "init", help="校验 matter 草稿并写入 .staging/<matter_id>.matter.json")
    matter_init.add_argument("--request", required=True, help="matter 草稿 JSON 路径")
    matter_init.add_argument("--out", required=True, help="输出根目录（写入 .staging/）")
    matter_init.add_argument("--json", action="store_true", help="机器可读输出")

    matter_decide = matter_actions.add_parser(
        "decide", help="主/对照坐标各跑一次器官，只输出摘要，不写文件")
    matter_decide.add_argument("--matter", required=True, help="matter JSON 路径（staging 或最终）")
    matter_decide.add_argument("--basis", help="条文库 JSON 路径（必填；按 pack.evaluate 调用）")
    matter_decide.add_argument("--out", required=True, help="输出根目录（decide 不写文件）")
    matter_decide.add_argument("--json", action="store_true", help="机器可读输出")

    decision_parser = subparsers.add_parser(
        "decision", help="R2 判定书：assemble（组装并写 staging）/ verify（独立重跑并发布）")
    decision_actions = decision_parser.add_subparsers(
        dest="decision_command", metavar="{assemble,verify}")
    decision_assemble = decision_actions.add_parser(
        "assemble", help="从 matter 与器官实跑结果组装 contract decision")
    decision_assemble.add_argument("--matter", required=True, help="matter JSON 路径")
    decision_assemble.add_argument("--basis", help="条文库 JSON 路径（必填）")
    decision_assemble.add_argument("--out", required=True, help="输出根目录（写入 .staging/）")
    decision_assemble.add_argument("--json", action="store_true", help="机器可读输出")

    decision_verify = decision_actions.add_parser(
        "verify", help="从事实卡独立重跑、逐项比对；matched 才发布最终三件套")
    decision_verify.add_argument("--matter", required=True, help="matter JSON 路径")
    decision_verify.add_argument("--out", required=True, help="输出根目录（staging + 最终发布）")
    decision_verify.add_argument("--basis", help="条文库 JSON 路径（必填；按 pack.evaluate 调用）")
    decision_verify.add_argument(
        "--decision", help="被核 decision 路径（缺省 .staging/<matter_id>.decision.json）")
    decision_verify.add_argument("--json", action="store_true", help="机器可读输出")
    return parser


def main(argv=None) -> int:
    """解析参数 → 调度子命令；错误统一映射为退出码，不打印裸栈。"""
    load_builtin()
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command is None:
        parser.print_help()
        return EXIT_OK
    try:
        if args.command == "list":
            render.list_output(all_packs(), args.json)
            return EXIT_OK
        if args.command == "check":
            report, code = run_check(args.slug, args.input, args.basis)
            render.check_output(report, args.json)
            return code
        if args.command == "matter":
            if args.matter_command is None:
                print("matter 需要子命令：init 或 decide", file=sys.stderr)
                return EXIT_INPUT
            if args.matter_command == "init":
                matter, _path = r2_init_matter(args.request, args.out)
                render.matter_init_output(matter, args.json)
                return EXIT_OK
            matter = r2_load_matter(args.matter)
            basis = r2_load_basis(args.basis, r2_pack_id_of(matter))
            payload, code = r2_decide(matter, basis)
            render.matter_decide_output(payload, args.json)
            return code
        if args.command == "decision":
            if args.decision_command is None:
                print("decision 需要子命令：assemble 或 verify", file=sys.stderr)
                return EXIT_INPUT
            matter = r2_load_matter(args.matter)
            basis = r2_load_basis(args.basis, r2_pack_id_of(matter))
            if args.decision_command == "verify":
                decision_path = args.decision or r2_default_decision_path(
                    args.out, matter["matter_id"])
                decision, decision_bytes = r2_read_decision(decision_path)
                result = r2_verify_and_publish(
                    matter, basis, decision, decision_bytes, args.out)
                render.decision_verify_output(result, args.json)
                return result.exit_code
            decision, code = r2_assemble(matter, basis)
            r2_write_decision(decision, args.out)
            render.decision_assemble_output(decision, code, args.json)
            return code
    except R2ContractError as exc:
        print("契约违约：%s" % exc, file=sys.stderr)
        return EXIT_CONTRACT
    except R2InputError as exc:
        print("输入不合法：%s" % exc, file=sys.stderr)
        return EXIT_INPUT
    except (ContractError, PackMissing) as exc:
        print("%s: %s" % (type(exc).__name__, exc), file=sys.stderr)
        return EXIT_CONTRACT
    except (OSError, ValueError, BasisMissing) as exc:
        print("输入不合法：%s" % exc, file=sys.stderr)
        return EXIT_INPUT
    return EXIT_INPUT


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())
