#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Differential harness: legacy Python clauseproof vs Rust binary, byte-for-byte.

Compares stdout bytes, stderr bytes and the exit code for:
  * recorded corpus cases   (harness/corpus/<slug>/<hash>.subject.json + .basis.json)
  * repo samples            (samples/<slug>/*.json + packs/<slug>/data/clauses.json)
  * CLI surface cases       (list / list --json / version / contract / input errors)

Usage:
  python harness/diff_harness.py [--legacy <legacy checkout>] [--rust <rust exe>]
                                 [--slug <slug>] [--corpus] [--samples] [--cli]
                                 [--json out.json] [--md out.md] [--max-cases N]
"""
import argparse
import concurrent.futures as cf
import json
import os
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def run(cmd, cwd, env, stdin_bytes=None):
    p = subprocess.run(cmd, cwd=str(cwd), env=env, input=stdin_bytes, capture_output=True)
    return p.returncode, p.stdout, p.stderr


def first_diff(a, b):
    n = min(len(a), len(b))
    for i in range(n):
        if a[i] != b[i]:
            return i
    return None if len(a) == len(b) else n


def compare_case(case, legacy, rust_bin, py_env):
    slug = case["slug"]
    args = case["args"]
    stdin_bytes = case.get("stdin")
    py_args = ["python", "-m", "clauseproof.cli", *[a.replace("{CASE}", case["case_path"]) for a in args]]
    rs_args = [str(rust_bin), *[a.replace("{CASE}", case["case_path"]) for a in args]]
    lrc, lout, lerr = run(py_args, legacy, py_env, stdin_bytes)
    rrc, rout, rerr = run(rs_args, ROOT, dict(os.environ), stdin_bytes)
    ok = lrc == rrc and lout == rout and lerr == rerr
    res = {"id": case["id"], "slug": slug, "ok": ok, "legacy_rc": lrc, "rust_rc": rrc,
           "legacy_stdout": lout[:2000].decode("utf-8", "replace"),
           "rust_stdout": rout[:2000].decode("utf-8", "replace"),
           "legacy_stderr": lerr[:2000].decode("utf-8", "replace"),
           "rust_stderr": rerr[:2000].decode("utf-8", "replace")}
    if not ok:
        res["stdout_first_diff"] = first_diff(lout, rout)
        res["stderr_first_diff"] = first_diff(lerr, rerr)
        res["legacy_stdout_len"] = len(lout)
        res["rust_stdout_len"] = len(rout)
    return res


def corpus_cases(slugs):
    cases = []
    cdir = ROOT / "harness" / "corpus"
    if not cdir.is_dir():
        return cases
    for slug in sorted(p.name for p in cdir.iterdir() if p.is_dir()):
        if slugs and slug not in slugs:
            continue
        for subj in sorted((cdir / slug).glob("*.subject.json")):
            basis = subj.with_name(subj.name.replace(".subject.json", ".basis.json"))
            cid = "%s/%s" % (slug, subj.name[:8])
            cases.append({"id": cid, "slug": slug,
                          "args": ["check", slug, "--input", "{CASE}", "--basis", str(basis), "--json"],
                          "case_path": str(subj)})
    return cases


def sample_cases(slugs):
    cases = []
    sdir = ROOT / "samples"
    for organ_dir in sorted(p for p in sdir.iterdir() if p.is_dir()):
        slug = organ_dir.name
        if slugs and slug not in slugs:
            continue
        basis = ROOT / "src" / "clauseproof" / "packs" / slug / "data" / "clauses.json"
        for subj in sorted(organ_dir.glob("*.json")):
            base_args = ["check", slug, "--input", "{CASE}"]
            if basis.is_file():
                base_args += ["--basis", str(basis)]
            cases.append({"id": "sample/%s/%s/json" % (slug, subj.name), "slug": slug,
                          "args": base_args + ["--json"], "case_path": str(subj)})
            cases.append({"id": "sample/%s/%s/text" % (slug, subj.name), "slug": slug,
                          "args": base_args, "case_path": str(subj)})
    return cases


def cli_cases():
    cases = []
    sample = ROOT / "samples" / "income-tax" / "readme-example.json"
    basis = ROOT / "src" / "clauseproof" / "packs" / "income-tax" / "data" / "clauses.json"
    raw = [
        ("cli/list", ["list"]),
        ("cli/list-json", ["list", "--json"]),
        ("cli/version", ["--version"]),
        ("cli/no-args", []),
        ("cli/help", ["--help"]),
        ("cli/check-help", ["check", "--help"]),
        ("cli/list-help", ["list", "--help"]),
        ("cli/matter-help", ["matter", "--help"]),
        ("cli/matter-init-help", ["matter", "init", "--help"]),
        ("cli/matter-decide-help", ["matter", "decide", "--help"]),
        ("cli/decision-help", ["decision", "--help"]),
        ("cli/decision-assemble-help", ["decision", "assemble", "--help"]),
        ("cli/decision-verify-help", ["decision", "verify", "--help"]),
        ("cli/unknown-command", ["bogus"]),
        ("cli/unknown-slug", ["check", "no-such-organ", "--input", str(sample), "--basis", str(basis)]),
        ("cli/missing-input", ["check", "income-tax"]),
        ("cli/missing-args", ["check"]),
        ("cli/no-basis-contract", ["check", "extreme-terms", "--input", str(ROOT / "samples" / "extreme-terms" / "readme-example.json"), "--json"]),
        ("cli/matter-no-sub", ["matter"]),
        ("cli/decision-no-sub", ["decision"]),
        ("cli/check-ok-text", ["check", "income-tax", "--input", str(sample), "--basis", str(basis)]),
        ("cli/check-ok-json", ["check", "income-tax", "--input", str(sample), "--basis", str(basis), "--json"]),
    ]
    for cid, args in raw:
        cases.append({"id": cid, "slug": "_cli", "args": args, "case_path": str(sample)})
    stdin_bytes = sample.read_bytes()
    cases.append({"id": "cli/stdin-json", "slug": "_cli",
                  "args": ["check", "income-tax", "--input", "-", "--basis", str(basis), "--json"],
                  "case_path": str(sample), "stdin": stdin_bytes})
    bad = ROOT / "harness" / "tmp" / "bad-json.json"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text("{not json", encoding="utf-8")
    cases.append({"id": "cli/bad-json", "slug": "_cli",
                  "args": ["check", "income-tax", "--input", str(bad), "--basis", str(basis), "--json"],
                  "case_path": str(bad)})
    arr = ROOT / "harness" / "tmp" / "array.json"
    arr.write_text("[1, 2]", encoding="utf-8")
    cases.append({"id": "cli/not-object", "slug": "_cli",
                  "args": ["check", "income-tax", "--input", str(arr), "--basis", str(basis), "--json"],
                  "case_path": str(arr)})
    missing = ROOT / "harness" / "tmp" / "missing-fields.json"
    missing.write_text('{"foo": 1}', encoding="utf-8")
    cases.append({"id": "cli/missing-fields", "slug": "_cli",
                  "args": ["check", "income-tax", "--input", str(missing), "--basis", str(basis), "--json"],
                  "case_path": str(missing)})
    return cases


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--legacy", default=str(ROOT / "legacy"))
    ap.add_argument("--rust", default=str(ROOT / "target" / "release" / ("clauseproof.exe" if os.name == "nt" else "clauseproof")))
    ap.add_argument("--slug", action="append", default=[])
    ap.add_argument("--corpus", action="store_true")
    ap.add_argument("--samples", action="store_true")
    ap.add_argument("--cli", action="store_true")
    ap.add_argument("--workers", type=int, default=8)
    ap.add_argument("--json", default=None)
    ap.add_argument("--md", default=None)
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--max-fail", type=int, default=15)
    a = ap.parse_args()
    legacy = pathlib.Path(a.legacy).resolve()
    if not (legacy / "src" / "clauseproof").is_dir():
        print("legacy checkout not found at %s" % legacy, file=sys.stderr)
        return 2
    rust_bin = pathlib.Path(a.rust)
    if not rust_bin.is_file():
        print("rust binary not found at %s" % rust_bin, file=sys.stderr)
        return 2
    py_env = dict(os.environ)
    py_env["PYTHONPATH"] = str(legacy / "src")
    py_env["PYTHONUTF8"] = "1"
    py_env["PYTHONIOENCODING"] = "utf-8"
    py_env["PYTHONDONTWRITEBYTECODE"] = "1"
    slugs = set(a.slug) if a.slug else set()
    flags = a.corpus or a.samples or a.cli or bool(slugs)
    cases = []
    if a.corpus or (not flags):
        cases += corpus_cases(slugs)
    if a.samples or (not flags):
        cases += sample_cases(slugs)
    if a.cli or (not flags):
        cases += cli_cases()
    results = []
    with cf.ThreadPoolExecutor(max_workers=a.workers) as ex:
        futs = [ex.submit(compare_case, c, legacy, rust_bin, py_env) for c in cases]
        for f in cf.as_completed(futs):
            results.append(f.result())
    results.sort(key=lambda r: r["id"])
    passed = sum(1 for r in results if r["ok"])
    failed = [r for r in results if not r["ok"]]
    summary = {"total": len(results), "passed": passed, "failed": len(failed),
               "by_slug": {}, "failures": failed[:60]}
    for r in results:
        s = summary["by_slug"].setdefault(r["slug"], {"total": 0, "passed": 0})
        s["total"] += 1
        s["passed"] += 1 if r["ok"] else 0
    if a.json:
        pathlib.Path(a.json).write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    lines = ["# clauseproof differential (legacy Python vs Rust)", "",
             "- total: **%d**, passed: **%d**, failed: **%d**" % (len(results), passed, len(failed)), "",
             "| slug | passed / total |", "|---|---|"]
    for slug, s in summary["by_slug"].items():
        lines.append("| %s | %d / %d |" % (slug, s["passed"], s["total"]))
    if failed:
        lines += ["", "## Differences (first %d)" % a.max_fail, ""]
        for r in failed[:a.max_fail]:
            lines.append("### %s (legacy rc=%s, rust rc=%s)" % (r["id"], r["legacy_rc"], r["rust_rc"]))
            if r["legacy_stdout"] != r["rust_stdout"]:
                lines += ["", "stdout (legacy):", "```", r["legacy_stdout"][:1200], "```",
                          "stdout (rust):", "```", r["rust_stdout"][:1200], "```"]
            if r["legacy_stderr"] != r["rust_stderr"]:
                lines += ["", "stderr (legacy):", "```", r["legacy_stderr"][:600], "```",
                          "stderr (rust):", "```", r["rust_stderr"][:600], "```"]
    md = "\n".join(lines) + "\n"
    if a.md:
        pathlib.Path(a.md).write_text(md, encoding="utf-8")
    if not a.quiet:
        print(md[:6000] if failed else "\n".join(lines[:3]))
        for r in failed[:a.max_fail]:
            print("FAIL %s legacy_rc=%s rust_rc=%s" % (r["id"], r["legacy_rc"], r["rust_rc"]))
            if r["legacy_stdout"] != r["rust_stdout"]:
                print("  stdout legacy: %r" % r["legacy_stdout"][:300])
                print("  stdout rust  : %r" % r["rust_stdout"][:300])
            if r["legacy_stderr"] != r["rust_stderr"]:
                print("  stderr legacy: %r" % r["legacy_stderr"][:300])
                print("  stderr rust  : %r" % r["rust_stderr"][:300])
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
