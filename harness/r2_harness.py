#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""R2 differential harness: legacy Python vs Rust binary for the matter/decision chain.

Covers both built-in domains (labor-entitlement, income-tax):
  * full pipeline: matter init -> matter decide -> decision assemble -> decision verify
    (text + --json; stdout/stderr/exit code and every produced file compared byte-for-byte)
  * blocking pending matter (blocked decision, verify without comparison)
  * negative gates: missing --basis, wrong basis version, unknown pack_id,
    tampered decision (with/without reseal)

Usage: python harness/r2_harness.py [--legacy <legacy checkout>] [--rust <rust exe>]
"""
import argparse
import copy
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TMP = ROOT / "harness" / "tmp"


def run(cmd, cwd, env):
    p = subprocess.run(cmd, cwd=str(cwd), env=env, capture_output=True)
    return p.returncode, p.stdout, p.stderr


def canonical(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def sha256_json(obj):
    return hashlib.sha256(canonical(obj)).hexdigest()


def content_sha256(obj):
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    return sha256_json(body)


def artifact_sha256(obj):
    body = copy.deepcopy(obj)
    body.pop("content_sha256", None)
    if isinstance(body.get("integrity"), dict):
        body["integrity"].pop("artifact_sha256", None)
    return sha256_json(body)


def reseal(decision):
    decision["integrity"]["artifact_sha256"] = artifact_sha256(decision)
    decision["content_sha256"] = content_sha256(decision)


def files_of(d):
    res = {}
    for p in sorted(d.rglob("*")):
        if p.is_file():
            res[str(p.relative_to(d)).replace("\\", "/")] = p.read_bytes()
    return res


class Harness:
    def __init__(self, legacy, rust):
        self.legacy = legacy
        self.rust = rust
        self.env = dict(os.environ)
        self.env["PYTHONPATH"] = str(legacy / "src")
        self.env["PYTHONUTF8"] = "1"
        self.env["PYTHONIOENCODING"] = "utf-8"
        self.env["PYTHONDONTWRITEBYTECODE"] = "1"
        self.total = 0
        self.passed = 0
        self.failures = []

    def compare(self, case_id, args_l, args_r):
        self.total += 1
        lrc, lout, lerr = run(["python", "-m", "clauseproof.cli", *args_l], self.legacy, self.env)
        rrc, rout, rerr = run([str(self.rust), *args_r], ROOT, self.env)
        if lrc == rrc and lout == rout and lerr == rerr:
            self.passed += 1
            return True
        msg = "FAIL %s legacy_rc=%s rust_rc=%s" % (case_id, lrc, rrc)
        if lout != rout:
            msg += "\n  stdout legacy: %r\n  stdout rust  : %r" % (lout[:400], rout[:400])
        if lerr != rerr:
            msg += "\n  stderr legacy: %r\n  stderr rust  : %r" % (lerr[:400], rerr[:400])
        self.failures.append(msg)
        print(msg)
        return False

    def compare_files(self, case_id, out_l, out_r):
        self.total += 1
        fl, fr = files_of(out_l), files_of(out_r)
        if set(fl) != set(fr):
            msg = "FAIL %s file sets differ: %s vs %s" % (case_id, sorted(fl), sorted(fr))
            self.failures.append(msg)
            print(msg)
            return False
        for key in sorted(fl):
            if fl[key] != fr[key]:
                msg = "FAIL %s file bytes differ: %s" % (case_id, key)
                self.failures.append(msg)
                print(msg)
                return False
        self.passed += 1
        return True

    def pipeline(self, name, draft_path, basis):
        draft = json.loads(pathlib.Path(draft_path).read_text(encoding="utf-8"))
        mid = draft["matter_id"]
        out_l = TMP / ("r2h_legacy_" + name)
        out_r = TMP / ("r2h_rust_" + name)
        for d in (out_l, out_r):
            if d.exists():
                shutil.rmtree(d)
            d.mkdir(parents=True)
        mf = "/.staging/" + mid + ".matter.json"

        def step(label, tail, out_dir, prefix=None):
            args = [a.replace("{OUT}", str(out_dir)).replace("{MF}", str(out_dir) + mf) for a in tail]
            return args

        steps = [
            ("init", ["matter", "init", "--request", str(draft_path), "--out", "{OUT}"]),
            ("decide", ["matter", "decide", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}"]),
            ("decide-json", ["matter", "decide", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}", "--json"]),
            ("assemble", ["decision", "assemble", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}"]),
            ("assemble-json", ["decision", "assemble", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}", "--json"]),
            ("verify", ["decision", "verify", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}"]),
            ("verify-json", ["decision", "verify", "--matter", "{MF}", "--basis", str(basis), "--out", "{OUT}", "--json"]),
        ]
        for label, tail in steps:
            self.compare("%s/%s" % (name, label), step("", tail, out_l), step("", tail, out_r))
        self.compare_files(name, out_l, out_r)
        return out_l, out_r, mid

    def negative_with_decision(self, name, basis, out_l, out_r, mid, mutate, do_reseal, label):
        # copy staging decision, apply mutation to both sides, run verify --decision
        for tag, out, side in (("legacy", out_l, "l"), ("rust", out_r, "r")):
            dec_path = out / ".staging" / (mid + ".decision.json")
            dec = json.loads(dec_path.read_text(encoding="utf-8"))
            mutate(dec)
            if do_reseal:
                reseal(dec)
            bad = out / ".staging" / (mid + ".tampered.json")
            bad.write_text(json.dumps(dec, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
        args_l = ["decision", "verify", "--matter", str(out_l / ".staging" / (mid + ".matter.json")), "--basis", str(basis),
                  "--out", str(out_l), "--decision", str(out_l / ".staging" / (mid + ".tampered.json")), "--json"]
        args_r = ["decision", "verify", "--matter", str(out_r / ".staging" / (mid + ".matter.json")), "--basis", str(basis),
                  "--out", str(out_r), "--decision", str(out_r / ".staging" / (mid + ".tampered.json")), "--json"]
        self.compare("%s/%s" % (name, label), args_l, args_r)


def tamper_amount(dec):
    for result in dec.get("results", []):
        for record in result.get("records", []):
            if "amount" in record:
                record["amount"] = "999999.99" if record["amount"] != "999999.99" else "999999.98"
                return
    raise AssertionError("no record with amount")


def tamper_no_reseal(dec):
    for result in dec.get("results", []):
        for record in result.get("records", []):
            if "amount" in record:
                record["amount"] = "123.45"
                return


def tamper_status_accepted(dec):
    dec["status"] = "accepted"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--legacy", default=str(ROOT / "legacy"))
    ap.add_argument("--rust", default=str(ROOT / "target" / "release" / ("clauseproof.exe" if os.name == "nt" else "clauseproof")))
    a = ap.parse_args()
    legacy = pathlib.Path(a.legacy).resolve()
    h = Harness(legacy, pathlib.Path(a.rust))
    b_lab = ROOT / "src" / "clauseproof" / "packs" / "labor-entitlement" / "data" / "clauses.json"
    b_tax = ROOT / "src" / "clauseproof" / "packs" / "income-tax" / "data" / "clauses.json"
    lab_draft = ROOT / "samples" / "r2-labor" / "matter.labor.json"
    tax_draft = ROOT / "samples" / "r2-contract" / "matter.example.json"

    lab_l, lab_r, lab_mid = h.pipeline("labor", lab_draft, b_lab)
    tax_l, tax_r, tax_mid = h.pipeline("tax", tax_draft, b_tax)

    # negative gates (no file mutation)
    mf_l = str(lab_l / ".staging" / (lab_mid + ".matter.json"))
    mf_r = str(lab_r / ".staging" / (lab_mid + ".matter.json"))
    h.compare("neg/missing-basis",
              ["matter", "decide", "--matter", mf_l, "--out", str(lab_l)],
              ["matter", "decide", "--matter", mf_r, "--out", str(lab_r)])
    h.compare("neg/wrong-basis-version",
              ["matter", "decide", "--matter", mf_l, "--basis", str(b_tax), "--out", str(lab_l)],
              ["matter", "decide", "--matter", mf_r, "--basis", str(b_tax), "--out", str(lab_r)])
    h.compare("neg/assemble-missing-basis",
              ["decision", "assemble", "--matter", mf_l, "--out", str(lab_l)],
              ["decision", "assemble", "--matter", mf_r, "--out", str(lab_r)])

    # unknown pack_id draft init
    bad_draft = json.loads(pathlib.Path(lab_draft).read_text(encoding="utf-8"))
    for c in bad_draft["coordinates"]:
        c["ruleset"]["pack_id"] = "bogus"
    bd = TMP / "r2h_bad_pack.json"
    bd.write_text(json.dumps(bad_draft, ensure_ascii=False, indent=2), encoding="utf-8")
    h.compare("neg/unknown-pack-init",
              ["matter", "init", "--request", str(bd), "--out", str(TMP / "r2h_bad_l")],
              ["matter", "init", "--request", str(bd), "--out", str(TMP / "r2h_bad_r")])

    # blocking pending matter
    pend = json.loads(pathlib.Path(lab_draft).read_text(encoding="utf-8"))
    pend["pending"] = [{"pending_id": "P-1", "description": "待补工资条原件", "blocking": True, "status": "open"}]
    pd = TMP / "r2h_pending.json"
    pd.write_text(json.dumps(pend, ensure_ascii=False, indent=2), encoding="utf-8")
    h.pipeline("pending", pd, b_lab)

    # tampered decisions
    h.negative_with_decision("tax", b_tax, tax_l, tax_r, tax_mid, tamper_amount, True, "tamper-amount-reseal")
    h.negative_with_decision("tax", b_tax, tax_l, tax_r, tax_mid, tamper_no_reseal, False, "tamper-no-reseal")
    h.negative_with_decision("tax", b_tax, tax_l, tax_r, tax_mid, tamper_status_accepted, True, "status-accepted")
    h.negative_with_decision("labor", b_lab, lab_l, lab_r, lab_mid, tamper_amount, True, "tamper-amount-reseal")

    print("# R2 differential (legacy Python vs Rust)")
    print()
    print("- total: **%d**, passed: **%d**, failed: **%d**" % (h.total, h.passed, h.total - h.passed))
    return 0 if h.passed == h.total else 1


if __name__ == "__main__":
    sys.exit(main())
