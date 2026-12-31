"""Pytest plugin: record every organ evaluate(subject, basis) call as a diff corpus case.

Usage (from the repo root, with the legacy source on PYTHONPATH):
    set CP_CORPUS_OUT=harness/corpus
    set PYTHONPATH=src;.
    python -m pytest tests -q -p harness.record_plugin --ignore=tests/test_m6_release.py
"""
import functools
import hashlib
import importlib
import json
import os
import pathlib

OUT = pathlib.Path(os.environ.get("CP_CORPUS_OUT", "harness/corpus"))
_seen = set()


def record(slug, subject, basis):
    try:
        if not isinstance(subject, dict):
            return
        if not hasattr(basis, "as_dict"):
            return
        basis_dict = basis.as_dict()
        subj_json = json.dumps(subject, ensure_ascii=False)
        basis_json = json.dumps(basis_dict, ensure_ascii=False)
    except Exception:
        return
    digest = hashlib.sha256(
        (slug + "\0" + subj_json + "\0" + basis_json).encode("utf-8")
    ).hexdigest()[:16]
    if digest in _seen:
        return
    _seen.add(digest)
    folder = OUT / slug
    folder.mkdir(parents=True, exist_ok=True)
    (folder / (digest + ".subject.json")).write_text(subj_json, encoding="utf-8")
    (folder / (digest + ".basis.json")).write_text(basis_json, encoding="utf-8")


def _wrap(fn, slug):
    if fn is None or getattr(fn, "_cp_recorded", False):
        return fn

    @functools.wraps(fn)
    def wrapped(subject, basis, *args, **kwargs):
        record(slug, subject, basis)
        return fn(subject, basis, *args, **kwargs)

    wrapped._cp_recorded = True
    return wrapped


def pytest_configure(config):
    import clauseproof.packs.registry as preg
    from clauseproof.core import registry as creg

    for name in preg.BUILTIN_MODULES:
        mod = importlib.import_module("clauseproof.packs." + name)
        slug = getattr(mod, "SLUG", name)
        for attr in ("evaluate", "evaluate_with_words"):
            fn = getattr(mod, attr, None)
            if fn is not None:
                setattr(mod, attr, _wrap(fn, slug))
    for slug, pack in list(getattr(creg, "_REGISTRY", {}).items()):
        wrapped = _wrap(pack.evaluate, slug)
        if wrapped is not pack.evaluate:
            try:
                object.__setattr__(pack, "evaluate", wrapped)
            except Exception:
                pass
