"""输出排版：CLI 只调度，所有文本/JSON 呈现集中在此。

字段与顺序是契约的一部分；改动须同步 ``docs/contracts.md`` 与 ``docs/migration.md``。
"""

from typing import Any, Iterable, Sequence

from clauseproof.core.ledger import Report
from clauseproof.io.jsonio import dump_json


def emit(payload: Any, lines: Iterable[str], as_json: bool) -> None:
    if as_json:
        print(dump_json(payload))
    else:
        for line in lines:
            print(line)


def list_output(packs: Sequence[Any], as_json: bool) -> None:
    if as_json:
        emit([pack.as_dict() for pack in packs], (), True)
        return
    if not packs:
        emit(None, ("（未注册任何器官）",), False)
        return
    emit(None, ("%-28s %-10s %s" % (p.slug, p.version, p.summary) for p in packs), False)


def check_output(report: Report, as_json: bool) -> None:
    if as_json:
        emit(report.as_dict(), (), True)
    else:
        emit(None, report.as_lines(), False)


def matter_init_output(matter: dict, as_json: bool) -> None:
    payload = {
        "schema_version": "r2.0",
        "command": "matter init",
        "matter_id": matter["matter_id"],
        "status": matter["status"],
        "content_sha256": matter["content_sha256"],
        "storage": matter["storage"],
        "file": matter["storage"]["file_name"],
        "published": False,
        "exit_code": 0,
    }
    lines = (
        "matter init :: %s :: .staging/%s" % (matter["matter_id"], matter["storage"]["file_name"]),
        "content_sha256=%s" % matter["content_sha256"],
        "仅写 staging，未发布最终 matter",
    )
    emit(payload, lines, as_json)


def matter_decide_output(payload: dict, as_json: bool) -> None:
    if as_json:
        emit(payload, (), True)
        return
    lines = ["matter decide :: %s :: %s" % (payload["matter_id"], payload["matter_sha256"])]
    for result in payload["results"]:
        summary = result["summary"]
        lines.append(
            "  %s %d/%s :: %d 条（pass=%d fail=%d na=%d blocked=%d）→ %s"
            % (result["coordinate_role"], result["year"], result["region"],
               result["record_count"], summary["pass_count"], summary["fail_count"],
               summary["not_applicable_count"], summary["blocked_count"], result["verdict"])
        )
    if payload["status"] == "blocked":
        lines.append("阻断：open blocking pending；未出确定结论")
    lines.append("判定：%s；退出码 %d" % (payload["verdict"], payload["exit_code"]))
    emit(None, lines, False)


def decision_assemble_output(decision: dict, exit_code: int, as_json: bool) -> None:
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
    lines = (
        "decision assemble :: %s :: .staging/%s"
        % (decision["decision_id"], decision["storage"]["file_name"]),
        "status=%s verdict=%s records=%s differences=%d"
        % (decision["status"], verdict,
           "/".join(str(n) for n in payload["record_counts"]),
           len(decision["differences"])),
        "content_sha256=%s" % decision["content_sha256"],
        "仅写 staging，未发布最终 decision",
    )
    emit(payload, lines, as_json)


def decision_verify_output(result: Any, as_json: bool) -> None:
    verify = result.verify
    payload = {
        "schema_version": "r2.0",
        "command": "decision verify",
        "verify_id": verify["verify_id"],
        "matter_id": verify["matter_id"],
        "decision_id": verify["decision_id"],
        "decision_sha256": verify["decision_sha256"],
        "integrity_decision_sha256_matched":
            verify["integrity"]["decision_sha256_matched"],
        "recompute_status": verify["recompute"]["status"],
        "records_compared": verify["recompute"]["records_compared"],
        "records_matched": verify["recompute"]["records_matched"],
        "coordinate_amounts": [
            item["recomputed_result_amount"] for item in verify["coordinate_results"]],
        "outcome": verify["outcome"],
        "stale": verify["stale"]["is_stale"],
        "storage": verify["storage"],
        "file": verify["storage"]["file_name"],
        "published": result.published,
        "published_files": result.published_files,
        "message": result.message,
        "exit_code": result.exit_code,
    }
    if as_json:
        emit(payload, (), True)
        return
    lines = [
        "decision verify :: %s :: .staging/%s"
        % (verify["verify_id"], verify["storage"]["file_name"]),
        "outcome=%s recompute=%s records=%d/%d integrity=%s stale=%s"
        % (verify["outcome"], verify["recompute"]["status"],
           verify["recompute"]["records_matched"], verify["recompute"]["records_compared"],
           verify["integrity"]["decision_sha256_matched"], verify["stale"]["is_stale"]),
        "坐标金额：%s" % " / ".join(payload["coordinate_amounts"]),
        "说明：%s" % result.message,
    ]
    if result.published:
        lines.append("已发布最终三件套：%s" % ", ".join(result.published_files))
    else:
        lines.append("未发布（只写 staging verify）")
    emit(None, lines, False)
