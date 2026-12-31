#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Repository hygiene gate: no secrets, no large files, no build/temp artifacts tracked."""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MAX_BYTES = 1_500_000
FORBIDDEN_PREFIXES = ("target/", "harness/tmp/", ".venv", "bench/tmp/")
SECRET_PATTERNS = [
    re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
    re.compile(r"\bgh[pousr]_[A-Za-z0-9]{36,}\b"),
    re.compile(r"\bgithub_pat_[A-Za-z0-9_]{40,}\b"),
    re.compile(r"\bsk-[A-Za-z0-9]{32,}\b"),
    re.compile(r"\bAKIA[0-9A-Z]{16}\b"),
    re.compile(r"(?i)(?:api[_-]?key|secret|token|password)\s*[:=]\s*['\"][A-Za-z0-9_\-]{24,}['\"]"),
]
SKIP_SUFFIXES = (".png", ".jpg", ".jpeg", ".gif", ".ico", ".zip", ".gz", ".dll", ".exe", ".pyc")


def main():
    files = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True).stdout.split(b"\x00")
    files = [f.decode("utf-8") for f in files if f]
    problems = []
    for rel in files:
        norm = rel.replace("\\", "/")
        if any(norm.startswith(p) for p in FORBIDDEN_PREFIXES):
            problems.append("tracked build/temp artifact: %s" % norm)
            continue
        path = os.path.join(ROOT, rel)
        if not os.path.isfile(path):
            continue
        size = os.path.getsize(path)
        if size > MAX_BYTES:
            problems.append("large tracked file (%d bytes): %s" % (size, norm))
        if norm.endswith(SKIP_SUFFIXES):
            continue
        try:
            text = open(path, "r", encoding="utf-8").read()
        except (UnicodeDecodeError, OSError):
            continue
        for pat in SECRET_PATTERNS:
            if pat.search(text):
                problems.append("secret-like pattern %s in %s" % (pat.pattern, norm))
                break
    if problems:
        for p in problems:
            print("HYGIENE FAIL:", p)
        return 1
    print("hygiene OK: %d tracked files, max %d bytes, no forbidden paths/secrets" % (len(files), MAX_BYTES))
    return 0


if __name__ == "__main__":
    sys.exit(main())
