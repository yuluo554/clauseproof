"""R2.1a ``matter init``：草稿门、staging、哈希与确定性。

只写 tmp 目录；不改 ``samples/r2-contract/matter.example.json``。
"""

import copy
import json
import os
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from clauseproof import cli  # noqa: E402
from clauseproof.r2 import R2ContractError, R2InputError  # noqa: E402
from clauseproof.r2.canon import content_sha256  # noqa: E402
from clauseproof.r2.matter import normalize_draft  # noqa: E402
from clauseproof.r2.schema import validate_document  # noqa: E402

SAMPLE = ROOT / "samples" / "r2-contract" / "matter.example.json"
SAMPLE_SHA = "89ad702fe297aa05e3230ca596e7ab8dfd752788ebf4918ed43696f0fd22aa76"
MATTER_ID = "M-2022-IT-001"


def sample_draft():
    draft = json.loads(SAMPLE.read_text(encoding="utf-8"))
    draft.pop("content_sha256", None)
    draft.pop("storage", None)
    return draft


def write_json(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf-8")
    return path


def run_init(tmp_path, draft, out_name="out"):
    request = write_json(tmp_path / "request.json", draft)
    out = tmp_path / out_name
    rc = cli.main([
        "matter", "init", "--request", str(request), "--out", str(out), "--json",
    ])
    return rc, out


def staging_files(out):
    staging = out / ".staging"
    if not staging.is_dir():
        return []
    return sorted(p.name for p in staging.iterdir())


# ---------------------------------------------------------------------------
# 正例
# ---------------------------------------------------------------------------
def test_init_writes_staging_only_and_expected_hash(tmp_path, capsys):
    rc, out = run_init(tmp_path, sample_draft())
    assert rc == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["file"] == MATTER_ID + ".matter.json"
    assert payload["published"] is False

    target = out / ".staging" / (MATTER_ID + ".matter.json")
    assert target.is_file()
    matter = json.loads(target.read_text(encoding="utf-8"))
    assert matter["content_sha256"] == SAMPLE_SHA
    assert matter["content_sha256"] == content_sha256(matter)
    assert matter["storage"] == {
        "staging_dir": ".staging",
        "file_name": MATTER_ID + ".matter.json",
    }
    assert validate_document("matter", matter) == []
    assert staging_files(out) == [MATTER_ID + ".matter.json"]
    assert not (out / (MATTER_ID + ".matter.json")).exists()


def test_init_accepts_matching_optional_hash_and_storage(tmp_path):
    draft = json.loads(SAMPLE.read_text(encoding="utf-8"))
    rc, out = run_init(tmp_path, draft)
    assert rc == 0
    matter = json.loads(
        (out / ".staging" / (MATTER_ID + ".matter.json")).read_text(encoding="utf-8"))
    assert matter["content_sha256"] == SAMPLE_SHA


def test_init_is_byte_deterministic(tmp_path):
    draft = sample_draft()
    rc1, out1 = run_init(tmp_path, draft, "out1")
    rc2, out2 = run_init(tmp_path, draft, "out2")
    assert (rc1, rc2) == (0, 0)
    first = (out1 / ".staging" / (MATTER_ID + ".matter.json")).read_bytes()
    second = (out2 / ".staging" / (MATTER_ID + ".matter.json")).read_bytes()
    assert first == second

    # 同一 out 连跑两次也不改变字节
    rc3, out3 = run_init(tmp_path, draft, "out1")
    assert rc3 == 0
    assert (out3 / ".staging" / (MATTER_ID + ".matter.json")).read_bytes() == first


def test_init_fills_missing_stale(tmp_path):
    draft = sample_draft()
    draft.pop("stale")
    rc, out = run_init(tmp_path, draft)
    assert rc == 0
    matter = json.loads(
        (out / ".staging" / (MATTER_ID + ".matter.json")).read_text(encoding="utf-8"))
    assert matter["stale"] == {"is_stale": False}
    assert validate_document("matter", matter) == []


# ---------------------------------------------------------------------------
# 输入门（2）
# ---------------------------------------------------------------------------
def _mutations():
    def drop_date(draft):
        draft["event"].pop("event_date")

    def drop_region(draft):
        draft["event"].pop("region")

    def one_coordinate(draft):
        draft["coordinates"] = draft["coordinates"][:1]

    def same_coordinates(draft):
        draft["coordinates"] = [copy.deepcopy(draft["coordinates"][0]),
                                copy.deepcopy(draft["coordinates"][0])]

    def year_2027(draft):
        draft["coordinates"][1]["year"] = 2027
        draft["coordinates"][1]["ruleset"]["pack_file"] = "ruleset-2027.json"

    def primary_mismatch(draft):
        draft["coordinates"][0]["year"] = 2023

    def bad_amount(draft):
        draft["facts"][0]["value"] = "20000"

    def bad_ratio(draft):
        draft["facts"][4]["value"] = "1.5"

    def bad_count(draft):
        draft["facts"][1]["value"] = -1

    return [
        ("missing-event-date", drop_date),
        ("missing-region", drop_region),
        ("one-coordinate", one_coordinate),
        ("identical-coordinates", same_coordinates),
        ("unknown-year-2027", year_2027),
        ("primary-mismatch", primary_mismatch),
        ("invalid-amount", bad_amount),
        ("invalid-ratio", bad_ratio),
        ("invalid-count", bad_count),
    ]


@pytest.mark.parametrize("name,mutate", _mutations(), ids=[m[0] for m in _mutations()])
def test_init_input_gates_return_2(tmp_path, name, mutate):
    draft = sample_draft()
    mutate(draft)
    rc, out = run_init(tmp_path, draft)
    assert rc == 2, name
    assert staging_files(out) == []


def test_input_gates_raise_typed_errors():
    draft = sample_draft()
    draft["event"].pop("event_date")
    with pytest.raises(R2InputError) as excinfo:
        normalize_draft(draft)
    assert excinfo.value.exit_code == 2
    assert "event.event_date" in str(excinfo.value)


# ---------------------------------------------------------------------------
# 契约门（3）
# ---------------------------------------------------------------------------
def test_reserved_matter_id_is_contract_violation(tmp_path, capsys):
    draft = sample_draft()
    draft["matter_id"] = "CON"
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []
    assert "safeId" in capsys.readouterr().err


def test_pack_sha256_mismatch_is_contract_violation(tmp_path, capsys):
    draft = sample_draft()
    draft["coordinates"][0]["ruleset"]["pack_sha256"] = "0" * 64
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []
    assert "pack_sha256" in capsys.readouterr().err


def test_mismatched_content_hash_is_contract_violation(tmp_path):
    draft = sample_draft()
    draft["content_sha256"] = "0" * 64
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []


def test_non_canonical_storage_is_contract_violation(tmp_path):
    draft = sample_draft()
    draft["storage"] = {"staging_dir": "elsewhere", "file_name": "x.matter.json"}
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []


def test_status_accepted_is_contract_violation(tmp_path):
    draft = sample_draft()
    draft["status"] = "accepted"
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []


def test_duplicate_fact_id_is_contract_violation(tmp_path):
    draft = sample_draft()
    draft["facts"][1]["fact_id"] = draft["facts"][0]["fact_id"]
    rc, out = run_init(tmp_path, draft)
    assert rc == 3
    assert staging_files(out) == []


def test_normalize_rejects_unsafe_id_with_typed_error():
    draft = sample_draft()
    draft["matter_id"] = "LPT9.txt"
    with pytest.raises(R2ContractError) as excinfo:
        normalize_draft(draft)
    assert excinfo.value.exit_code == 3


# ---------------------------------------------------------------------------
# 入口面
# ---------------------------------------------------------------------------
def _command_parser(parser, name):
    for action in parser._actions:
        if getattr(action, "choices", None) and action.dest == "command":
            return action.choices[name]
    raise AssertionError("主 parser 缺少 subparsers")


def test_matter_init_is_registered_with_help():
    parser = cli.build_parser()
    matter = _command_parser(parser, "matter")
    assert "init" in matter.format_help() and "decide" in matter.format_help()
    for action in matter._actions:
        if getattr(action, "choices", None):
            init_help = action.choices["init"].format_help()
            break
    else:
        raise AssertionError("matter 缺少二级 subparsers")
    assert "--request" in init_help
    assert "--out" in init_help
    assert "--json" in init_help