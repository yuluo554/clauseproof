# clauseproof — 条文判定引擎（Rust 重写版）

[![CI](https://github.com/yuluo554/clauseproof/actions/workflows/ci.yml/badge.svg)](https://github.com/yuluo554/clauseproof/actions/workflows/ci.yml)

把中文法规 / 国标条文与事实卡变成可复算判定 + 条款锚点；纯本地、零网络、零 LLM。
本仓库已完成 **全部 16 个器官 + R2 matter/decision 链的 Rust 1:1 重写**（与旧 Python 逐字节等价），
旧 Python 实现保留在 `legacy` 分支与旧 tag 中，不再作为主入口。

## 1. 30 秒上手（Rust 入口）

需要 Rust ≥ 1.80（Windows / Linux 均可）：

```bash
cargo build --release
./target/release/clauseproof list
./target/release/clauseproof check policy-review \
  --input samples/policy-review/policy-case-01.json \
  --basis src/clauseproof/packs/policy-review/data/clauses.json
./target/release/clauseproof check income-tax \
  --input samples/income-tax/readme-example.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json --json
```

R2 事项链（先生成 staging matter，再判定、组装、独立重跑发布）：

```bash
./target/release/clauseproof matter init --request samples/r2-labor/matter.labor.json --out out
./target/release/clauseproof matter decide --matter out/.staging/M-2026-LAB-001.matter.json \
  --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out out --json
./target/release/clauseproof decision assemble --matter out/.staging/M-2026-LAB-001.matter.json \
  --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out out
./target/release/clauseproof decision verify --matter out/.staging/M-2026-LAB-001.matter.json \
  --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out out
```

旧 Python 入口（`pip install -e ".[dev]"` / `python -m clauseproof.cli`）仍在源码树中，供差分对照使用。

## 2. 命令参考

| 命令 | 说明 |
|---|---|
| `clauseproof list [--json]` | 16 个固定注册器官 |
| `clauseproof check <slug> --input <file\|-> [--basis <file>] [--json]` | 单器官判定；退出码 0/1/2/3；支持 stdin |
| `clauseproof matter init --request <file> --out <dir> [--json]` | 校验 matter 草稿并写 `.staging/<matter_id>.matter.json` |
| `clauseproof matter decide --matter <file> --basis <file> --out <dir> [--json]` | 主/对照坐标各跑一次器官（只读，不写文件） |
| `clauseproof decision assemble --matter <file> --basis <file> --out <dir> [--json]` | 组装契约判定书并写 staging |
| `clauseproof decision verify --matter <file> --basis <file> --out <dir> [--decision <file>] [--json]` | 事实卡独立重跑、逐项比对，全一致才原子发布三件套 |
| `clauseproof --version / --help` | 版本与帮助文本（与 legacy 逐字节一致） |

退出码：`0` 完成无阻断 / `1` 存在阻断（fail 或 blocked pending）/ `2` 输入不合法 / `3` 契约违约。
所有器官共享同一错误契约：判决行 `rule_id@anchor`，锚点来自随包条文库，无条款锚点不得下确定判定。

## 3. 16 个器官

| 器官 slug | 用途 | 数据口径 |
|---|---|---|
| `bid-conformity` | 政府采购/招投标符合性校核 | 招标文件参数卡 + 法规条号 |
| `ebike-limits` | 电动自行车整车/电池/充电器限值 | GB 17761/43854/42296 双版本 + 状态门控 |
| `extreme-terms` | 极限/违禁用语扫描 | 词表 + Aho-Corasick 单遍扫描 + 条款锚点 |
| `food-label` | 预包装食品标签 GB 7718 双版本审查 | GB 7718-2011/-2025 + 规则包 |
| `ghg-ledger` | 组织温室气体排放核算三维判定 | GB/T 32150 双标尺 × 年度 × 行业（40 个规则包） |
| `income-tax` | 个税累计预扣 / 年度汇算 / 年终奖择优 / 七项专项附加 | 2019–2026 八册年度规则包 |
| `labeling-claims` | AI 生成内容标识合规审查 | GB 45438 + 管理办法双规则包 |
| `labor-entitlement` | 经济补偿 / 加班费 / 未休年休假 / 二倍工资 | 地区×年度参数包（4 地区×2 年）+ 全国法定常数 |
| `lease-terms` | 住房租赁合同条款审查 | 北京/上海/全国规则包 |
| `occupational-surveillance` | 职业健康监护判定 | GBZ 188 双版本矩阵 + 危害因素 |
| `patent-annuity` | 专利年费 + 费减 + 滞纳金 + 组合测算 | 年费标准表 + 费减政策 |
| `petfood-label` | 宠物食品标签与营养声称 | 公告条款 + 检查单四态 |
| `pipl-audit` | 个人信息保护合规审计 | 检查单四态 + 门槛结果 |
| `policy-review` | 隐私政策风险条款审查 | 10 类模式 / 5 部依据 / 165 条锚点 |
| `safety-fee` | 安全生产费用提取与使用核查 | 财资〔2022〕136 号 / 财企〔2012〕16 号双版本 |
| `two-tickets` | 电力两票（操作票/工作票）审查 | 规则包 + 依据闸 |

数据结构：`crates/`

| crate | 职责 |
|---|---|
| `clauseproof-core` | 条文库 Basis、Finding/Record、147 份冻结数据编译内嵌、CPython Decimal 复刻（`pydec`）与 pyutil |
| `clauseproof-organs` | 16 个器官（`src/organs/*.rs`）+ 显式 registry |
| `clauseproof-r2` | R2 matter / decision / verify、canon（规范化 JSON + 哈希链）、schema 校验、两领域适配器 |
| `clauseproof-cli` | 单一二进制 `clauseproof`（含 `examples/inproc_bench.rs`） |
| `vendor/organ-core` | 共享账本/JSON/退出码框架 |

## 4. 差分与测试

| 检查 | 结果 |
|---|---|
| 器官 + CLI 差分（`harness/diff_harness.py`，samples + 录制 corpus + CLI 表面/错误/退出码/stdin） | **420 / 420** 逐字节一致（stdout / stderr / 退出码） |
| R2 差分（`harness/r2_harness.py`：两个域 init→decide→assemble→verify、blocking pending、篡改/重放负向） | **32 / 32** 逐字节一致，产物文件逐字节一致 |
| `cargo test --workspace` | 19 项测试全绿（16 器官金标结论/关键数字/错误门 + pydec 5 项 + R2 5 项链路/篡改/阻断） |
| `cargo clippy --all-targets -- -D warnings` | 0 告警 |
| `cargo fmt --all -- --check` | 通过 |
| `python tools/check_data_sha256.py` | **147 个冻结 JSON（3,463,323 B）sha256 全部一致** |
| 旧 Python 测试套件（`pytest tests`，legacy 轨） | CI 继续运行 |

所有器官/CLI 的文本、JSON 键序、浮点格式、错误文案与退出码均以 legacy Python 为 oracle 逐字节比对；
文本扫描类（`extreme-terms` / `policy-review`）均为单遍扫描（Aho-Corasick + 缓存自动机 / RegexSet + 折叠阴影一次构造）。

## 5. 基准（三口径，n=3 中位数，本机 Windows）

口径定义（`harness/bench_harness.py`）：
- **pure**：仅器官 `evaluate(subject, basis)`（subject/basis 预加载，预热后计时）
- **inproc**：同进程完整 check 工作（读文件 + JSON 解析 + 条文库解析 + evaluate + 账本 + JSON 渲染）
- **cold**：新进程启动完整 CLI（`check --json`，stdout 丢弃）

| case | 输入 | pure legacy→Rust (ms) | pure × | inproc legacy→Rust (ms) | inproc × | cold legacy→Rust (ms) | cold × |
|---|---|---|---|---|---|---|---|
| policy-review-2.46MB | 2,481,578 B | 2022.98 → 29.12 | 69.5× | 2091.82 → 37.37 | 56.0× | 2242.05 → 79.61 | 28.2× |
| extreme-terms-300KB | 303,881 B | 16.36 → 0.82 | 20.0× | 17.62 → 1.69 | 10.4× | 220.31 → 32.29 | 6.8× |
| short/bid-conformity | 12,612 B | 1.34 → 0.04 | 33.8× | 2.15 → 0.23 | 9.2× | 210.73 → 35.96 | 5.9× |
| short/ebike-limits | 612 B | 0.19 → 0.15 | 1.3× | 0.58 → 0.36 | 1.6× | 202.70 → 31.00 | 6.5× |
| short/extreme-terms | 119 B | 0.18 → 0.06 | 2.9× | 0.48 → 0.21 | 2.3× | 191.83 → 33.75 | 5.7× |
| short/food-label | 6,738 B | 0.40 → 2.16 | 0.2× | 0.97 → 2.55 | 0.4× | 209.56 → 40.22 | 5.2× |
| short/ghg-ledger | 564 B | 0.17 → 0.11 | 1.6× | 0.43 → 0.24 | 1.8× | 198.67 → 38.74 | 5.1× |
| short/income-tax | 543 B | 1.38 → 0.36 | 3.8× | 1.53 → 0.70 | 2.2× | 211.34 → 34.30 | 6.2× |
| short/labeling-claims | 581 B | 0.07 → 0.42 | 0.2× | 0.48 → 0.73 | 0.7× | 201.41 → 33.08 | 6.1× |
| short/labor-entitlement | 910 B | 0.96 → 0.14 | 6.7× | 1.09 → 0.43 | 2.5× | 208.12 → 35.71 | 5.8× |
| short/lease-terms | 2,513 B | 0.11 → 0.21 | 0.5× | 0.49 → 0.59 | 0.8× | 202.21 → 33.56 | 6.0× |
| short/occupational-surveillance | 1,316 B | 12.97 → 0.30 | 43.2× | 14.12 → 0.62 | 22.6× | 228.95 → 39.15 | 5.9× |
| short/patent-annuity | 1,922 B | 1.21 → 0.16 | 7.7× | 1.60 → 0.46 | 3.5× | 207.85 → 33.58 | 6.2× |
| short/petfood-label | 1,033 B | 0.12 → 0.09 | 1.3× | 0.50 → 0.42 | 1.2× | 203.02 → 32.33 | 6.3× |
| short/pipl-audit | 934 B | 0.14 → 0.22 | 0.6× | 0.68 → 0.58 | 1.2× | 202.36 → 33.71 | 6.0× |
| short/policy-review | 339 B | 0.25 → 1.03 | 0.2× | 1.26 → 1.80 | 0.7× | 203.85 → 46.65 | 4.4× |
| short/safety-fee | 323 B | 0.18 → 0.11 | 1.6× | 0.78 → 0.50 | 1.6× | 196.33 → 31.35 | 6.3× |
| short/two-tickets | 3,381 B | 0.09 → 0.36 | 0.3× | 0.62 → 0.71 | 0.9× | 202.68 → 38.60 | 5.3× |

原始数据：`bench/results/bench_results.json`。

### 100× 达标结论（如实）

- **policy-review 2.46MB**：Rust pure **29.1 ms**（≤96 ms 目标达成；相对任务给定 Python 基线 9.58 s 约 **329×**）。
  但本机同输入实测 legacy pure 基线是 **2.02 s**，相对它为 **69.5×（未达 100×）**；inproc 56×、cold 28×。
  瓶颈：15 条 Unicode 正则的 RegexSet 单遍扫描约占 25 ms（~85%），阴影构造/记录构造剩余 ~4 ms；单遍扫描已是必需下界。
- **extreme-terms 300KB**：Rust pure **0.82 ms**（≤1.4 ms 目标达成；相对任务给定 Python 基线 139.9 ms 约 **170×**）。
  本机同输入实测 legacy pure 16.36 ms，相对它为 **20×（未达 100×）**；inproc 10.4×、cold 6.8×。
  命中稀疏时瓶颈是 Aho-Corasick 单遍扫描；密集命中（人为每行触发）实测仅 1.1–3.2×，瓶颈在逐命中 Finding/证据构造。
- **其余短文本**：pure 0.2–43×（`occupational-surveillance`、`bid-conformity`、`patent-annuity`、`labor-entitlement` 较快；`food-label`/`labeling-claims`/`policy-review` 短输入因每次调用重建库/规则结构略慢于 Python，已如实登记）；
  冷启动：Rust 31–80 ms vs Python 190–230 ms（5–7×），受 Windows 进程创建地板（~30 ms）限制，短文本冷启动不可能达到 100×。

## 6. 数据冻结与边界

- 147 个规则/参数 JSON（3,463,323 B）逐文件 sha256 冻结于 `data/FROZEN-147.sha256`，构建期编译内嵌；改数据不属本产品范围。
- 迁移对照：`docs/migration.md`（旧→新命令映射）；`legacy` 分支与旧 tag 保留原 Python 实现，不删除、不改写历史。
- 不替代专家论证或法律意见；不宣称法规原文现行有效（锚点来自随包条文库）。
- 隐私：数据只在本地处理，不上传；`pipl-audit` 仅做规则判定，不宣称合规结论。
- 无密钥、无大文件入库（`tools/check_hygiene.py` 守门）；`target/` 与 `harness/tmp/` 不入库。

## 7. 许可

MIT — 见 [LICENSE](LICENSE)。
