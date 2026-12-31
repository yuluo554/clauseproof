#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Benchmark harness: legacy Python vs Rust, three metrics.

  cold   : fresh OS process end-to-end (check --json, stdout discarded), median of n runs
  inproc : same process, full check work (file read + JSON parse + basis + evaluate + report + JSON render)
  pure   : organ evaluate() only (subject + basis preloaded)

Long-text cases (generated deterministically under harness/tmp/bench/):
  policy-review    ~2.46 MB policy text
  extreme-terms    ~300 KB promotional text

Usage: python harness/bench_harness.py [--legacy <dir>] [--rust <exe>] [--n-long 3] [--n-short 4]
                                       [--json bench/results/bench_results.json]
"""
import argparse
import json
import os
import pathlib
import statistics
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
BENCH_DIR = ROOT / "harness" / "tmp" / "bench"

SHORT_CASES = [
    ("bid-conformity", "subject-demo-goods-1.json"),
    ("ebike-limits", "profile-readme.json"),
    ("extreme-terms", "readme-example.json"),
    ("food-label", "label-clean.json"),
    ("ghg-ledger", "profile-power-2024.json"),
    ("income-tax", "readme-example.json"),
    ("labeling-claims", "card-text-basic.json"),
    ("labor-entitlement", "case-readme.json"),
    ("lease-terms", "card-demo-bj.json"),
    ("occupational-surveillance", "case-full.json"),
    ("patent-annuity", "case-full.json"),
    ("petfood-label", "card-ok.json"),
    ("pipl-audit", "card-allpass.json"),
    ("policy-review", "policy-clean.json"),
    ("safety-fee", "profile-coal.json"),
    ("two-tickets", "ticket-operating-readme.json"),
]


def basis_of(slug):
    return ROOT / "src" / "clauseproof" / "packs" / slug / "data" / "clauses.json"


def gen_inputs():
    BENCH_DIR.mkdir(parents=True, exist_ok=True)
    # policy-review ~2.46 MB: clean policy paragraphs + sparse risky paragraphs
    clean = "我们仅收集您的手机号用于账号登录，并采取加密与访问控制措施保护您的个人信息。\n"
    risky = (
        "二、我们可能向第三方合作伙伴共享您的设备信息用于服务优化。\n"
        "三、为完成身份核验，我们会收集您的人脸识别特征。\n"
        "四、我们不会向第三方出售您的医疗健康信息。\n"
    )
    target_policy = 2_460_000
    parts = ["示例平台隐私政策\n"]
    size = len(parts[0].encode("utf-8"))
    i = 0
    while size < target_policy:
        if i % 200 == 0:
            block = risky
        else:
            block = clean
        parts.append(block)
        size += len(block.encode("utf-8"))
        i += 1
    policy_path = BENCH_DIR / "policy-2.46MB.json"
    policy_path.write_text(json.dumps({"case_id": "bench-policy-long", "text": "".join(parts)}, ensure_ascii=False), encoding="utf-8")

    # extreme-terms ~300 KB: filler text + sparse trigger words
    filler = "本产品采用优质材料，符合国家标准要求，质量稳定可靠。\n"
    trigger = "本款产品是全效之王，销量第一。\n"
    target_et = 300_000
    parts = ["产品宣传文案集合\n"]
    size = len(parts[0].encode("utf-8"))
    i = 0
    while size < target_et:
        block = trigger if i % 500 == 0 else filler
        parts.append(block)
        size += len(block.encode("utf-8"))
        i += 1
    et_path = BENCH_DIR / "extreme-300KB.json"
    et_path.write_text(json.dumps({"text": "".join(parts), "note": "bench long text"}, ensure_ascii=False), encoding="utf-8")
    return policy_path, et_path


def run_worker(legacy, mode, slug, inp, basis, n):
    cmd = [sys.executable, str(ROOT / "harness" / "bench_worker.py"), "--mode", mode, "--slug", slug,
           "--input", str(inp), "--basis", str(basis), "--legacy", str(legacy), "--n", str(n)]
    p = subprocess.run(cmd, cwd=str(ROOT), capture_output=True)
    if p.returncode != 0:
        raise RuntimeError("legacy worker failed: %s" % p.stderr.decode("utf-8", "replace")[:500])
    return json.loads(p.stdout.decode("utf-8"))["median_ms"]


def run_rust_inproc(rust, mode, slug, inp, basis, n):
    bench = rust.parent / "examples" / ("inproc_bench.exe" if os.name == "nt" else "inproc_bench")
    if not bench.is_file():
        bench = rust.parent / ("inproc_bench.exe" if os.name == "nt" else "inproc_bench")
    cmd = [str(bench), "--mode", mode, "--slug", slug, "--input", str(inp), "--basis", str(basis), "--n", str(n)]
    p = subprocess.run(cmd, cwd=str(ROOT), capture_output=True)
    if p.returncode != 0:
        raise RuntimeError("rust inproc_bench failed: %s" % p.stderr.decode("utf-8", "replace")[:500])
    return json.loads(p.stdout.decode("utf-8"))["median_ms"]


def run_cold(cmd_prefix, cwd, env, args, n):
    times = []
    for _ in range(n):
        t0 = time.perf_counter()
        p = subprocess.run([*cmd_prefix, *args], cwd=str(cwd), env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        dt = (time.perf_counter() - t0) * 1000.0
        if p.returncode not in (0, 1):
            raise RuntimeError("cold run failed rc=%s: %s" % (p.returncode, " ".join(cmd_prefix)))
        times.append(dt)
    return statistics.median(times)


def bench_case(legacy, rust, legacy_env, rust_env, name, slug, inp, basis, n):
    print("bench %s (%s) n=%d ..." % (name, slug, n), flush=True)
    leg_pure = run_worker(legacy, "pure", slug, inp, basis, n)
    leg_inproc = run_worker(legacy, "inproc", slug, inp, basis, n)
    rs_pure = run_rust_inproc(rust, "pure", slug, inp, basis, n)
    rs_inproc = run_rust_inproc(rust, "inproc", slug, inp, basis, n)
    args = ["check", slug, "--input", str(inp), "--basis", str(basis), "--json"]
    leg_cold = run_cold([sys.executable, "-m", "clauseproof.cli"], legacy, legacy_env, args, n)
    rs_cold = run_cold([str(rust)], ROOT, rust_env, args, n)
    return {
        "name": name,
        "slug": slug,
        "input": str(inp),
        "input_bytes": inp.stat().st_size if hasattr(inp, "stat") else os.path.getsize(inp),
        "n": n,
        "legacy_pure_ms": round(leg_pure, 3),
        "rust_pure_ms": round(rs_pure, 3),
        "speedup_pure": round(leg_pure / rs_pure, 2) if rs_pure > 0 else None,
        "legacy_inproc_ms": round(leg_inproc, 3),
        "rust_inproc_ms": round(rs_inproc, 3),
        "speedup_inproc": round(leg_inproc / rs_inproc, 2) if rs_inproc > 0 else None,
        "legacy_cold_ms": round(leg_cold, 3),
        "rust_cold_ms": round(rs_cold, 3),
        "speedup_cold": round(leg_cold / rs_cold, 2) if rs_cold > 0 else None,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--legacy", default=str(ROOT / "legacy"))
    ap.add_argument("--rust", default=str(ROOT / "target" / "release" / ("clauseproof.exe" if os.name == "nt" else "clauseproof")))
    ap.add_argument("--n-long", type=int, default=3)
    ap.add_argument("--n-short", type=int, default=4)
    ap.add_argument("--json", default=str(ROOT / "bench" / "results" / "bench_results.json"))
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    legacy = pathlib.Path(a.legacy).resolve()
    rust = pathlib.Path(a.rust).resolve()
    if not (ROOT / "target" / "release" / "examples" / ("inproc_bench.exe" if os.name == "nt" else "inproc_bench")).is_file():
        subprocess.run(["cargo", "build", "--release", "--example", "inproc_bench"], cwd=str(ROOT), check=True)
    legacy_env = dict(os.environ)
    legacy_env["PYTHONPATH"] = str(legacy / "src")
    legacy_env["PYTHONUTF8"] = "1"
    legacy_env["PYTHONDONTWRITEBYTECODE"] = "1"
    rust_env = dict(os.environ)
    policy_path, et_path = gen_inputs()
    cases = []
    if not a.only or a.only == "long":
        cases.append(("policy-review-2.46MB", "policy-review", policy_path, basis_of("policy-review"), a.n_long))
        cases.append(("extreme-terms-300KB", "extreme-terms", et_path, basis_of("extreme-terms"), a.n_long))
    if not a.only or a.only == "short":
        for slug, fname in SHORT_CASES:
            inp = ROOT / "samples" / slug / fname
            cases.append(("short/" + slug, slug, inp, basis_of(slug), a.n_short))
    results = []
    for name, slug, inp, basis, n in cases:
        results.append(bench_case(legacy, rust, legacy_env, rust_env, name, slug, inp, basis, n))
    payload = {"cases": results}
    out = pathlib.Path(a.json)
    if not out.is_absolute():
        out = ROOT / out
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print()
    print("| case | input | pure leg→rust (ms) | pure × | inproc leg→rust (ms) | inproc × | cold leg→rust (ms) | cold × |")
    print("|---|---|---|---|---|---|---|---|")
    for r in results:
        print("| %s | %d B | %.2f → %.2f | %.1f× | %.2f → %.2f | %.1f× | %.2f → %.2f | %.2fx |" % (
            r["name"], r["input_bytes"], r["legacy_pure_ms"], r["rust_pure_ms"], r["speedup_pure"],
            r["legacy_inproc_ms"], r["rust_inproc_ms"], r["speedup_inproc"],
            r["legacy_cold_ms"], r["rust_cold_ms"], r["speedup_cold"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
