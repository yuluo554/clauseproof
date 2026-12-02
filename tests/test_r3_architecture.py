"""R3 架构不回退门禁：依赖方向、唯一注册表、器官端到端覆盖。"""

from __future__ import annotations

import ast
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src", "clauseproof")
sys.path.insert(0, os.path.join(ROOT, "src"))

from clauseproof.packs.registry import BUILTIN_MODULES  # noqa: E402


def _py_files(base):
    out = []
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = [d for d in dirnames if d != "__pycache__"]
        out.extend(os.path.join(dirpath, name) for name in filenames if name.endswith(".py"))
    return sorted(out)


def _imports(path):
    tree = ast.parse(open(path, "r", encoding="utf-8").read())
    found = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom) and node.module:
            found.add(node.module)
        elif isinstance(node, ast.Import):
            found.update(alias.name for alias in node.names)
    return found


def test_cli_is_thin():
    path = os.path.join(SRC, "cli.py")
    lines = len(open(path, "r", encoding="utf-8").read().splitlines())
    assert lines <= 400, "cli.py 超过 400 行（实得 %d）" % lines
    source = open(path, "r", encoding="utf-8").read()
    assert "def run_check" not in source and "def _load_subject" not in source, \
        "CLI 混入了业务/IO 实现"


def test_core_does_not_import_organs():
    for path in _py_files(os.path.join(SRC, "core")):
        for module in _imports(path):
            assert not module.startswith("clauseproof.packs"), \
                "core 不得 import 器官：%s → %s" % (path, module)


def test_organs_do_not_import_each_other():
    packs = os.path.join(SRC, "packs")
    for path in _py_files(packs):
        rel = os.path.relpath(path, packs).replace(os.sep, "/")
        own = rel.split("/")[0]
        if own not in BUILTIN_MODULES:
            continue
        for module in _imports(path):
            if not module.startswith("clauseproof.packs."):
                continue
            other = module[len("clauseproof.packs."):].split(".")[0]
            assert other == own, "器官互相 import：%s → %s" % (rel, module)


def test_single_explicit_registry():
    assert len(BUILTIN_MODULES) == 16
    assert tuple(BUILTIN_MODULES) == tuple(sorted(BUILTIN_MODULES))
    registry = open(os.path.join(SRC, "packs", "registry.py"), "r", encoding="utf-8").read()
    assert "import importlib" in registry and "import pkgutil" not in registry
    assert "entry_points(" not in registry
    for path in _py_files(os.path.join(SRC, "packs")):
        if path.endswith(os.path.join("packs", "registry.py")):
            continue
        text = open(path, "r", encoding="utf-8").read()
        assert "register(" not in text, "器官不得自行注册：%s" % path


def test_each_organ_has_end_to_end_test():
    for slug in BUILTIN_MODULES:
        path = os.path.join(ROOT, "tests", "test_%s.py" % slug.replace("-", "_"))
        assert os.path.isfile(path), "器官缺端到端测试文件：%s" % slug
        tree = ast.parse(open(path, "r", encoding="utf-8").read())
        tests = [n for n in tree.body if isinstance(n, ast.FunctionDef)
                 and n.name.startswith("test_")]
        assert tests, "器官测试文件无测试函数：%s" % slug
