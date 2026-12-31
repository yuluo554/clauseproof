#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Legacy-side benchmark worker (JSON line on stdout): pure / inproc timings."""
import argparse
import json
import os
import statistics
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mode", default="pure")
    ap.add_argument("--n", type=int, default=3)
    ap.add_argument("--slug", required=True)
    ap.add_argument("--input", required=True)
    ap.add_argument("--basis", required=True)
    ap.add_argument("--legacy", default=os.path.join(ROOT, "legacy"))
    a = ap.parse_args()
    sys.path.insert(0, os.path.join(a.legacy, "src"))
    os.environ["PYTHONUTF8"] = "1"
    from clauseproof.core.basis import Basis
    from clauseproof.core.ledger import Report
    from clauseproof.core.registry import get
    from clauseproof.io.jsonio import read_subject
    from clauseproof.packs.service import run_check
    timings = []
    if a.mode == "pure":
        subject = read_subject(a.input)
        basis = Basis.from_json(a.basis)
        pack = get(a.slug)
        pack.evaluate(subject, basis)  # warm-up
        for _ in range(a.n):
            t0 = time.perf_counter()
            findings = tuple(pack.evaluate(subject, basis))
            timings.append((time.perf_counter() - t0) * 1000.0)
            del findings
    else:
        run_check(a.slug, a.input, a.basis)  # warm-up
        for _ in range(a.n):
            t0 = time.perf_counter()
            report, code = run_check(a.slug, a.input, a.basis)
            payload = json.dumps(report.as_dict(), ensure_ascii=False, indent=2)
            timings.append((time.perf_counter() - t0) * 1000.0)
            del report, payload
    median = statistics.median(timings)
    print(json.dumps({"mode": a.mode, "n": a.n, "median_ms": round(median, 4), "runs_ms": [round(x, 4) for x in timings]}))


if __name__ == "__main__":
    main()
