"""clauseproof 唯一入口：``clauseproof <subcommand> ...``。

子命令：

    clauseproof list [--json]
    clauseproof check <slug> --input <file|-> [--basis <file>] [--json]
    clauseproof matter init --request <file> --out <dir> [--json]
    clauseproof matter decide --matter <file> --basis <file> --out <dir> [--json]
    clauseproof decision assemble --matter <file> --basis <file> --out <dir> [--json]

R2.1a 的三个新命令只写 ``<out>/.staging/``；``decision verify`` 尚未实现。
退出码见 :mod:`clauseproof.core.ledger` 与 ``docs/r2-clauseproof-contract.md`` §5：
0 完成 / 1 交付不通过 / 2 输入不合法 / 3 契约违约。
"""

import argparse
import json
import os
import sys

from clauseproof import __version__
from clauseproof.core.basis import Basis, BasisMissing
from clauseproof.core.ledger import (
    EXIT_CONTRACT,
    EXIT_INPUT,
    EXIT_OK,
    ContractError,
    Report,
)
from clauseproof.core.registry import PackMissing, all_packs, get
from clauseproof.packs import load_builtin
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
)

PRODUCT = "clauseproof"


def build_parser() -> argparse.ArgumentParser:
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
        "decision", help="R2 判定书：assemble（组装并写 staging）")
    decision_actions = decision_parser.add_subparsers(
        dest="decision_command", metavar="{assemble}")
    decision_assemble = decision_actions.add_parser(
        "assemble", help="从 matter 与器官实跑结果组装 contract decision")
    decision_assemble.add_argument("--matter", required=True, help="matter JSON 路径")
    decision_assemble.add_argument("--basis", help="条文库 JSON 路径（必填）")
    decision_assemble.add_argument("--out", required=True, help="输出根目录（写入 .staging/）")
    decision_assemble.add_argument("--json", action="store_true", help="机器可读输出")
    return parser


def main(argv=None) -> int:
    load_builtin()
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command is None:
        parser.print_help()
        return EXIT_OK
    try:
        if args.command == "list":
            return _cmd_list(args)
        if args.command == "check":
            return _cmd_check(args)
        if args.command == "matter":
            if args.matter_command is None:
                print("matter 需要子命令：init 或 decide", file=sys.stderr)
                return EXIT_INPUT
            if args.matter_command == "init":
                return _cmd_matter_init(args)
            return _cmd_matter_decide(args)
        if args.command == "decision":
            if args.decision_command is None:
                print("decision 需要子命令：assemble", file=sys.stderr)
                return EXIT_INPUT
            return _cmd_decision_assemble(args)
    except R2ContractError as exc:
        print("契约违约：%s" % exc, file=sys.stderr)
        return EXIT_CONTRACT
    except R2InputError as exc:
        print("输入不合法：%s" % exc, file=sys.stderr)
        return EXIT_INPUT
    except (ContractError, PackMissing) as exc:
        # 契约违约：无锚点下判定、条文库自相矛盾、器官不存在
        print("%s: %s" % (type(exc).__name__, exc), file=sys.stderr)
        return EXIT_CONTRACT
    except (OSError, ValueError, BasisMissing) as exc:
        # 输入不合法：文件缺失、JSON 解析失败、必填字段缺
        print("输入不合法：%s" % exc, file=sys.stderr)
        return EXIT_INPUT
    return EXIT_INPUT


def _cmd_list(args) -> int:
    packs = all_packs()
    if args.json:
        print(json.dumps([pack.as_dict() for pack in packs], ensure_ascii=False, indent=2))
        return EXIT_OK
    if not packs:
        print("（未注册任何器官）")
        return EXIT_OK
    for pack in packs:
        print("%-28s %-10s %s" % (pack.slug, pack.version, pack.summary))
    return EXIT_OK


def _cmd_check(args) -> int:
    pack = get(args.slug)
    subject = _load_subject(args.input)
    missing = [name for name in pack.input_fields if name not in subject]
    if missing:
        raise ValueError("输入缺少必填字段：%s" % ", ".join(missing))
    basis = Basis.from_json(args.basis) if args.basis else Basis.empty()

    report = Report(
        product=PRODUCT,
        organ=pack.slug,
        organ_version=pack.version,
        subject=_subject_label(args.input),
        findings=tuple(pack.evaluate(subject, basis)),
    )
    if args.json:
        print(json.dumps(report.as_dict(), ensure_ascii=False, indent=2))
    else:
        for line in report.as_lines():
            print(line)
    return report.exit_code()


def _cmd_matter_init(args) -> int:
    matter, _path = r2_init_matter(args.request, args.out)
    payload = {
        "schema_version": "r2.0",
        "command": "matter init",
        "matter_id": matter["matter_id"],
        "status": matter["status"],
        "content_sha256": matter["content_sha256"],
        "storage": matter["storage"],
        "file": matter["storage"]["file_name"],
        "published": False,
        "exit_code": EXIT_OK,
    }
    if args.json:
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    else:
        print("matter init :: %s :: .staging/%s"
              % (matter["matter_id"], matter["storage"]["file_name"]))
        print("content_sha256=%s" % matter["content_sha256"])
        print("仅写 staging，未发布最终 matter")
    return EXIT_OK


def _cmd_matter_decide(args) -> int:
    matter = r2_load_matter(args.matter)
    basis = r2_load_basis(args.basis)
    payload, exit_code = r2_decide(matter, basis)
    if args.json:
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    else:
        print("matter decide :: %s :: %s"
              % (payload["matter_id"], payload["matter_sha256"]))
        for result in payload["results"]:
            summary = result["summary"]
            print("  %s %d/%s :: %d 条（pass=%d fail=%d na=%d blocked=%d）→ %s"
                  % (result["coordinate_role"], result["year"], result["region"],
                     result["record_count"], summary["pass_count"],
                     summary["fail_count"], summary["not_applicable_count"],
                     summary["blocked_count"], result["verdict"]))
        if payload["status"] == "blocked":
            print("阻断：open blocking pending；未出确定结论")
        print("判定：%s；退出码 %d" % (payload["verdict"], exit_code))
    return exit_code


def _cmd_decision_assemble(args) -> int:
    matter = r2_load_matter(args.matter)
    basis = r2_load_basis(args.basis)
    decision, exit_code = r2_assemble(matter, basis)
    _path = r2_write_decision(decision, args.out)
    verdicts = [result["verdict"] for result in decision["results"]]
    if decision["status"] == "blocked":
        verdict = "blocked"
    elif "fail" in verdicts:
        verdict = "fail"
    else:
        verdict = "pass"
    payload = {
        "schema_version": "r2.0",
        "command": "decision assemble",
        "decision_id": decision["decision_id"],
        "matter_id": decision["matter_id"],
        "status": decision["status"],
        "verdict": verdict,
        "content_sha256": decision["content_sha256"],
        "storage": decision["storage"],
        "file": decision["storage"]["file_name"],
        "record_counts": [len(result["records"]) for result in decision["results"]],
        "differences": len(decision["differences"]),
        "published": False,
        "exit_code": exit_code,
    }
    if args.json:
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    else:
        print("decision assemble :: %s :: .staging/%s"
              % (decision["decision_id"], decision["storage"]["file_name"]))
        print("status=%s verdict=%s records=%s differences=%d"
              % (decision["status"], verdict,
                 "/".join(str(n) for n in payload["record_counts"]),
                 len(decision["differences"])))
        print("content_sha256=%s" % decision["content_sha256"])
        print("仅写 staging，未发布最终 decision")
    return exit_code


def _load_subject(source: str) -> dict:
    if source == "-":
        data = json.load(sys.stdin)
    else:
        with open(source, "r", encoding="utf-8") as handle:
            data = json.load(handle)
    if not isinstance(data, dict):
        raise ValueError("输入必须是 JSON 对象")
    return data


def _subject_label(source: str) -> str:
    if source == "-":
        return "<stdin>"
    return os.path.basename(source)


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())