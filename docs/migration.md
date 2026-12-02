# 迁移映射（旧 → 新）

## 结论摘要

* 产品入口 `clauseproof` 的 6 个命令**全部保留，参数与产物不变**；CLI 内部拆为 `cli.py`（解析/调度）+ `packs/service.py`（判定调度）+ `io/`（读入/呈现）。
* 旧 `python -m medreview.cli` 的 `check / scan / rules / bench / selftest` **未退场**，原样保留、CI 与测试继续覆盖；不得静默删除。
* 已退场的只有 **console script `medreview`**：`[project.scripts]` 自 2026-11-25 起只剩 `clauseproof`。证据见下节。

## 产品入口映射

| 旧 | 新 | 行为差异 |
|---|---|---|
| `clauseproof list [--json]` | 同 | 无；仍 16 器官、字典序 |
| `clauseproof check <slug> --input <f\|-> [--basis <f>] [--json]` | 同 | 无；判定实现从 `cli.py` 移入 `packs/service.py` |
| `clauseproof matter init --request <f> --out <d>` | 同 | 无 |
| `clauseproof matter decide --matter <f> --basis <f> --out <d>` | 同 | 无 |
| `clauseproof decision assemble --matter <f> --basis <f> --out <d>` | 同 | 无 |
| `clauseproof decision verify --matter <f> --basis <f> --out <d> [--decision <f>]` | 同 | 无 |
| `clauseproof --version` | 同 | 无 |

## 旧 `medreview` 入口逐项去向

| 旧命令 | 去向 | 状态证据 |
|---|---|---|
| `python -m medreview.cli check [--text\|--text-file] [--channel] [--subject] [--scenario] [--proof] [--proof-file] [--hint] [--format markdown\|json] [--out]` | 保留原入口；代码仍在 `src/medreview/cli.py` | CI 非调用但测试覆盖：`tests/test_m1_semantics.py`、`test_m3_semantics.py` |
| `python -m medreview.cli scan [--dir] [--format] [--out]` | 保留原入口 | `tests/test_m5_delivery.py::test_skill_declares_scan_batch_both_formats`、`docs/SKILL.md` |
| `python -m medreview.cli rules [--format]` | 保留原入口 | `src/medreview/cli.py` 派发表；规则集在随包 `references/` |
| `python -m medreview.cli bench [--only ...]` | 保留原入口；真值库仍在 `src/medreview/fixtures/cases.json` | `.github/workflows/ci.yml` 仍执行 `python -m medreview.cli bench`；`tests/test_m4_benchmark.py` |
| `python -m medreview.cli selftest` | 保留原入口 | `.github/workflows/ci.yml` 仍执行 `python -m medreview.cli selftest`；`tests/test_skeleton.py::test_selftest_all_green` |
| `medreview --help`（裸命令） | **已退场**；用 `clauseproof` 或 `python -m medreview.cli` | `pyproject.toml [project.scripts]` 仅 `clauseproof`；`tests/test_entry_surface.py` 为防回退门 |

退役提交证据（本地 `git log`）：

```
04a426a 轨AD-B: 退役旧入口 medreview（[project.scripts]=1）
eeeb59d 轨AD-B: 修 CI 旧入口 smoke（medreview → clauseproof / 模块）
```

提交正文明确写的是**删 `[project.scripts]` 的 medreview，保留 `python -m medreview.cli` 模块方式**；没有任何提交删除 `src/medreview` 或其 5 个命令。因此本轮不主张这 5 个命令退场。

## 结构 / 接口变化

* 注册表：器官不再在导入时自注册；唯一声明在 `src/clauseproof/packs/registry.py`。对调用方无影响（`get/all_packs/list` 输出不变）。
* 代码分层：`cli.py` 从 348 行降为约 166 行，业务计算/文件读取/输出排版分别移到 `packs/service.py`、`core/`、`io/`。
* JSON/文本产物**未改**（黄金样例与 R2 主链输出逐字一致），故无结构迁移项；契约见 `docs/contracts.md`。
* 过程文档：`plan/` 26 个文件已归档到 ops `_workspace/r3-archive/clauseproof/plan/` 并从产品仓移除；`SKILL.md` 移入 `docs/SKILL.md`（测试与契约引用，内容未改）；README 重写为 ≤120 行七段式。
