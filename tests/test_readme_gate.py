"""R3 README / 迁移面门禁。

锁四件事：
  1. README ≤120 行且七段模板齐全；
  2. README 演示命令必须真在 `clauseproof.cli.build_parser()` 里注册；
  3. 旧 `python -m medreview.cli` 的 5 个命令必须在 README / docs/migration.md 登记去向；
  4. 安装面（extras、包布局、随包数据、路径引用）与旧门一致，不因重写而漂移。
"""

from __future__ import annotations

import ast
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src")
if SRC not in sys.path:
    sys.path.insert(0, SRC)

from clauseproof import cli  # noqa: E402

STDLIB_3_8 = frozenset("""
abc argparse array ast base64 bz2 calendar cmath collections concurrent
configparser contextlib copy csv ctypes dataclasses datetime decimal difflib
dis email enum errno faulthandler fnmatch fractions functools gc getopt gzip
hashlib heapq hmac html http importlib inspect io ipaddress itertools json
linecache locale logging lzma math mimetypes mmap multiprocessing numbers
operator os pathlib pickle pkgutil platform pprint queue random re shlex shutil
signal socket sqlite3 ssl stat statistics string struct subprocess sys tarfile
tempfile textwrap threading time token tokenize traceback types typing unittest
urllib uuid warnings weakref zipfile zoneinfo
__future__ _thread
""".split())
DIST_TO_IMPORT = {"pytest": "pytest", "pyyaml": "yaml"}
LOCAL_MODULES = frozenset({"check_workflows", "clauseproof"})
TOOLS_MODULES = frozenset({"gen_ruleset", "gen_cases", "make_snapshots",
                           "audit_repo", "make_release"})


def read(path):
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def _readme_commands():
    text = read(os.path.join(ROOT, "README.md"))
    blocks = re.findall(r"```[a-zA-Z]*\n(.*?)```", text, re.S)
    calls = []
    for block in blocks:
        for line in block.split("\n"):
            line = line.strip()
            if line.startswith("#"):
                continue
            match = re.search(r"\bclauseproof\s+([a-z][a-z-]*)", line)
            if not match:
                continue
            calls.append((match.group(1), re.findall(r"(?<!\w)(--[a-z][a-z0-9-]*)", line)))
    return calls


def _parser_commands():
    parser = cli.build_parser()
    out = {}
    for action in parser._actions:
        if hasattr(action, "choices") and action.choices and action.dest == "command":
            for name, sub in action.choices.items():
                flags = set()
                for sub_action in sub._actions:
                    flags.update(sub_action.option_strings)
                out[name] = flags
    return out


def test_readme_is_short_and_has_seven_sections():
    text = read(os.path.join(ROOT, "README.md"))
    assert len(text.splitlines()) <= 120, "README 超过 120 行"
    for marker in ("# clauseproof", "30 秒上手", "能力表", "命令参考",
                   "产物示例", "边界与不宣称", "许可"):
        assert marker in text, "README 缺七段模板段落：%s" % marker


def test_readme_demo_commands_exist_in_parser():
    calls = _readme_commands()
    assert calls, "README 没有任何可直接复制的 clauseproof 命令——假门"
    registered = _parser_commands()
    for sub, flags in calls:
        assert sub in registered, "README 提到未注册的子命令：%s" % sub
        for flag in flags:
            assert flag in registered[sub], "README 在 `%s` 上用了未注册旗标：%s" % (sub, flag)


def test_all_parser_commands_are_documented():
    text = read(os.path.join(ROOT, "README.md"))
    for sub in _parser_commands():
        assert re.search(r"\bclauseproof\s+%s\b" % re.escape(sub), text), \
            "子命令未写入 README：%s" % sub


def test_legacy_commands_are_registered_not_silently_deleted():
    readme = read(os.path.join(ROOT, "README.md"))
    migration = read(os.path.join(ROOT, "docs", "migration.md"))
    for verb in ("check", "scan", "rules", "bench", "selftest"):
        assert ("python -m medreview.cli %s" % verb) in readme, \
            "README 命令表缺旧 medreview 命令：%s" % verb
        assert ("medreview.cli %s" % verb) in migration, \
            "docs/migration.md 缺旧命令去向：%s" % verb
    assert "04a426a" in migration and "eeeb59d" in migration, \
        "裸命令退场证据缺失"


def test_organ_matrix_covers_all_sixteen():
    from clauseproof.packs.registry import BUILTIN_MODULES

    text = read(os.path.join(ROOT, "README.md"))
    table = text.split("## 2. 能力表", 1)[1].split("## 3.", 1)[0]
    rows = [row for row in table.splitlines() if row.startswith("| ")][2:]
    assert len(rows) <= 8, "能力表超过 8 行"
    for slug in BUILTIN_MODULES:
        assert slug in table, "能力表未覆盖器官：%s" % slug
    for command in ("list", "check", "matter", "decision"):
        assert command in text, "README 缺 CLI 能力：%s" % command


def _collect_imports(directory):
    found = set()
    for name in sorted(os.listdir(directory)):
        if not name.endswith(".py"):
            continue
        tree = ast.parse(read(os.path.join(directory, name)))
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".")[0])
            elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                found.add(node.module.split(".")[0])
    return found


def _declared_extras():
    text = read(os.path.join(ROOT, "pyproject.toml"))
    extras = {}
    for match in re.finditer(r'^([a-z0-9-]+)\s*=\s*\[([^\]]*)\]', text, re.M):
        if match.group(1) in ("dependencies", "requires"):
            continue
        dists = re.findall(r'"([A-Za-z0-9_.-]+)', match.group(2))
        extras[match.group(1)] = {
            d.split(">")[0].split("=")[0].split("<")[0].strip().lower() for d in dists}
    return extras


def test_tests_imports_are_covered():
    imports = _collect_imports(os.path.join(ROOT, "tests"))
    assert imports, "未收集到任何 import——假门"
    dev = {DIST_TO_IMPORT.get(d, d) for d in _declared_extras().get("dev", set())}
    unresolved = []
    for module in sorted(imports):
        if module in STDLIB_3_8 or module == "medreview":
            continue
        if module in LOCAL_MODULES or module in TOOLS_MODULES or module in dev:
            continue
        unresolved.append(module)
    assert not unresolved, "测试 import 的库不在 dev extra：%s" % unresolved


def test_readme_extras_match_pyproject():
    text = read(os.path.join(ROOT, "README.md"))
    names = set()
    for match in re.finditer(r'pip install[^\n]*\[\s*([a-z0-9,\s-]+)\]', text):
        names.update(n.strip() for n in match.group(1).split(",") if n.strip())
    assert names, "README 没有 extras 安装行——假门"
    assert not names - set(_declared_extras()), "README 用了未声明的 extra"


def test_package_layout_and_data_are_intact():
    text = read(os.path.join(ROOT, "pyproject.toml"))
    match = re.search(r'where\s*=\s*\[([^\]]*)\]', text)
    assert match, "pyproject 未声明 packages.find.where"
    roots = [p.strip().strip("\"'") for p in match.group(1).split(",") if p.strip()]
    found = []
    for root in roots:
        base = os.path.join(ROOT, root)
        assert os.path.isdir(base), "packages.find.where 指向不存在目录：%s" % root
        found.extend(name for name in sorted(os.listdir(base))
                     if os.path.isfile(os.path.join(base, name, "__init__.py")))
    for package in ("clauseproof", "medreview"):
        assert package in found, "包未被收集：%s" % package
    refs = os.path.join(SRC, "medreview", "references")
    for name in ("ruleset.json", "clauses.json", "manifest.json"):
        assert os.path.isfile(os.path.join(refs, name)), "随包数据缺失：%s" % name
    assert os.path.isfile(os.path.join(SRC, "medreview", "bench", "__init__.py"))
    assert not os.path.isdir(os.path.join(ROOT, "benchmark"))


def test_readme_named_paths_exist():
    text = read(os.path.join(ROOT, "README.md"))
    paths = set(re.findall(r"(?<![\w/])((?:src|tests|tools|data|docs|\.github)/[\w./-]+)", text))
    assert paths, "README 未引用任何仓库路径——假门"
    missing = sorted(p for p in paths if not os.path.exists(os.path.join(ROOT, p)))
    assert not missing, "README 引用了不存在的路径：%s" % missing
