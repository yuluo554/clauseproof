#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Freeze check for the 147 data JSON files under src/clauseproof/packs/*/data/.

Usage:
  python tools/check_data_sha256.py            # verify against data/FROZEN-147.sha256
  python tools/check_data_sha256.py --write    # (re)generate the manifest
"""
import hashlib
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "data" / "FROZEN-147.sha256"


def data_files():
    return sorted((ROOT / "src" / "clauseproof" / "packs").glob("*/data/*.json"))


def main():
    files = data_files()
    if "--write" in sys.argv:
        lines = []
        total = 0
        for path in files:
            raw = path.read_bytes()
            total += len(raw)
            rel = path.relative_to(ROOT).as_posix()
            lines.append("%s  %s  %d" % (hashlib.sha256(raw).hexdigest(), rel, len(raw)))
        lines.append("# files=%d bytes=%d" % (len(files), total))
        MANIFEST.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        print("wrote %d entries (%d bytes)" % (len(files), total))
        return 0
    if not MANIFEST.is_file():
        print("manifest missing: %s" % MANIFEST, file=sys.stderr)
        return 1
    expected = {}
    for line in MANIFEST.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        digest, rel, size = line.split("  ")
        expected[rel.strip()] = (digest, int(size))
    actual = {}
    for path in files:
        raw = path.read_bytes()
        actual[path.relative_to(ROOT).as_posix()] = (hashlib.sha256(raw).hexdigest(), len(raw))
    bad = []
    for rel, (digest, size) in sorted(expected.items()):
        if rel not in actual:
            bad.append("MISSING %s" % rel)
        elif actual[rel] != (digest, size):
            bad.append("CHANGED %s (expected %s/%d, got %s/%d)" % (rel, digest, size, actual[rel][0], actual[rel][1]))
    for rel in sorted(set(actual) - set(expected)):
        bad.append("EXTRA %s" % rel)
    if bad:
        for line in bad:
            print(line, file=sys.stderr)
        print("DATA FREEZE FAILED: %d problem(s)" % len(bad), file=sys.stderr)
        return 1
    print("data freeze OK: %d JSON files, %d bytes" % (len(actual), sum(v[1] for v in actual.values())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
