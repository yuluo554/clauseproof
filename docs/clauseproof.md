# clauseproof · 产品层入口（R2.2a）

> **状态：R2.1a 已实现 `matter init` / `matter decide` / `decision assemble`；
> R2.1b 已实现 `decision verify` 与最终发布门；R2.2a 已增加第二核心域
> `labor-entitlement`（经济补偿切片）；R2.2b 已交付人读复核手册、独立期望表
> 与只读核对工具（复核本身由非作者审计执行，作者不自签）。**
> 前三命令只写 `<out>/.staging/`；`decision verify` 先写 staging verify，
> 独立重跑全部 matched 才发布最终三件套，失败不发布、不覆盖旧最终文件。
>
> 领域边界（R2.2a）：由两坐标共同的 `ruleset.pack_id` 识别，当前支持
> `income-tax`（年度册，`region=CN`，2019–2026）与 `labor-entitlement`
> （地区×年度，本切片只接 `severance`）；混用/未知 → 3。
> 不使用 `accepted`/`final` 状态，不发布法律意见。
> 所有样例均为合成契约示例，不构成法律或税务意见，不替代官方审查/申报。

## 1. 产品定位

**同一份事实，按事项发生时点与地区选对规则，并说明“误用另一版会差在哪”。**

差异化不是“也有条款锚点”，也不是泛化的“可复算/证据账本”，而是把
**适用性选择与异版后果**变成一等交付内容：

- 一个事项（`matter`）只带一份事实卡；
- 事项日期与地区决定主坐标；
- 对照坐标用于展示同一事实在另一版规则下的金额/结论差；
- 判定书必须写明未采用坐标及排除理由；
- 独立重跑（`decision-verify`）从事实卡重算，不得信任判定书里的数值。

## 2. 当前已实现 vs R2 目标

| 能力 | 当前状态 | R2 目标 | 说明 |
|---|---|---|---|
| `clauseproof list` | ✅ 已实现 | 保留为调试入口 | 16 个器官的 slug/版本/摘要 |
| `clauseproof check <organ>` | ✅ 已实现 | 保留为单器官调试入口 | 一次一个器官、一个 subject、一个 `Report` |
| `matter init` | ✅ R2.1a | 保留 | 校验草稿 → `.staging/<matter_id>.matter.json`，计算 `content_sha256`/`storage` |
| `matter decide` | ✅ R2.1a | 保留 | 领域门 + 事实完整性门 → 主/对照各跑一次该域器官；只输出摘要，不写文件 |
| `decision assemble` | ✅ R2.1a | 保留 | 从 matter + 器官实跑结果组装 contract decision → staging |
| `decision verify` | ✅ R2.1b | 保留 | 从事实卡独立重跑并逐项比对；matched 才原子发布最终三件套 |
| 领域适配器 | ✅ R2.2a | 保留 | 按 `pack_id` 分派 `income-tax` / `labor-entitlement`；记录/差异映射按域分离 |
| R2.0 契约 | ✅ R2.0 交付 | — | 三份 schema + 四份文档 + 一个真实规则差样本门 |

现有 `Report` 仍是单器官账本（`product/organ/organ_version/subject/records/summary`）；
R2.1a/R2.1b 在 `clauseproof.r2` 增加 matter/decision/verify 装配层，把事实卡适配到
器官 subject，但不把 `Report` 冒充判定书。R2 的核心对象是**一个事项**，不是某次器官调用。

### 2.1 R2.1 主链路（4 命令；verify 匹配才发布）

```bash
# 1) 草稿 → staging matter（不发布最终文件）
clauseproof matter init \
  --request samples/r2-contract/matter.example.json \
  --out .r2-out --json

# 2) 主/对照坐标各跑一次 income-tax；只输出摘要，不写文件
clauseproof matter decide \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json \
  --out .r2-out --json

# 3) 组装 contract decision → staging（不发布最终文件）
clauseproof decision assemble \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json \
  --out .r2-out --json

# 4) 从事实卡独立重跑并逐项比对；matched 才发布最终三件套
clauseproof decision verify \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json \
  --out .r2-out --json
```

样例（`samples/r2-contract/matter.example.json`）的实测输出：

| 命令 | 关键结果 | 聚合码 |
|---|---|---:|
| `matter init` | `content_sha256=89ad702f…2aa76`；只写 `.staging/M-2022-IT-001.matter.json` | 0 |
| `matter decide` | 主 2022：16 条 pass；对照 2023：16 条 pass | 0 |
| `decision assemble` | `status=staged`；2×16 records；16 differences（2 条规则参数差 + 14 条下游金额差）；应纳税额 11880.00 / 9480.00，差 −2400.00 | 0 |
| `decision verify` | `outcome=matched`；`recompute` 32/32；坐标 11880.00 / 9480.00；发布最终三件套 | 0 |

**R2.2a 第二域样例（`samples/r2-labor/`）**

```bash
BASIS=src/clauseproof/packs/labor-entitlement/data/clauses.json
clauseproof matter init --request samples/r2-labor/matter.labor.json --out .r2-lab --json
clauseproof matter decide --matter .r2-lab/.staging/M-2026-LAB-001.matter.json \
  --basis $BASIS --out .r2-lab --json
clauseproof decision assemble --matter .r2-lab/.staging/M-2026-LAB-001.matter.json \
  --basis $BASIS --out .r2-lab --json
clauseproof decision verify --matter .r2-lab/.staging/M-2026-LAB-001.matter.json \
  --basis $BASIS --out .r2-lab --json
```

| 坐标 | 口径 | 工作年限 | 月均 | 封顶基数 | 经济补偿 |
|---|---|---:|---:|---:|---:|
| 上海 310000 / 2026（主） | N+1 | 8.5 | 40000.00 | 37731.00（12577×3） | **360713.50** |
| 北京 110000 / 2026（对照） | N+1 | 8.5 | 40000.00 | 36348.00（12116×3） | **348958.00** |

差异 `delta = -11755.50`（对照 − 主），原因是社平工资/三倍封顶基数不同
（1383.00 × 8.5 = 11755.50），不是输入事实被改动。`decision verify` 实测
`outcome=matched`、`recompute 2/2`、坐标金额 360713.50 / 348958.00，发布三件套。
细节与边界见 [`docs/r2-labor-slice.md`](r2-labor-slice.md)。

**当前实现边界（R2.2a）**

- 领域由两坐标共同的 `ruleset.pack_id` 识别：`income-tax`（`region=CN`，年度 2019–2026）
  与 `labor-entitlement`（地区×年度，本切片只接 `severance`）；混用/未知 → 3，
  不「取第一个坐标的领域」；坐标年度/地区不在注册表 → 2/3，不默认最新年/最近地区。
- 事实卡必须含该域具名事实（income-tax 6 条；labor 20 条，含入职/解除日期、
  12 个月工资、解除情形等）；缺一条 → 2，不默认值、不跳过计算。
- 主坐标 `year/region` 必须与事项时点一致；两坐标相同、坐标非 2 项、未知年度 → 2。
- `blocking=true & status=open` 的 pending 存在 → `blocked`、聚合码 1；
  所有记录记 `blocked`、不写金额，不给出确定结论。`decision verify` 对合法阻断产物
  记 `recompute=blocked`、聚合码 1，不发布。
- schema/哈希/safeId/staging/ruleset 身份违约 → 3；`accepted`/`final` 与
  `pending` 出确定结论由契约自检拒绝（3）。
- `decision verify` 从 matter 的 `facts` 独立重跑（主/对照各一次器官），
  decision 的 `amount`/`result`/`differences` 只在重算完成后逐项比较时读取；
  `numbers_source=recomputed_from_matter_facts`、`trusted_decision_numbers=false`。
  verify 比对 **records + differences + applicability**：除逐条 `verdict`/`amount` 外，
  还核对 `differences`（`delta` 算术、`classification`、`cause` 各字段）与
  `applicability`（`adopted` 与选择/排除理由）；任何实质差异都记
  `recompute.status=mismatched`、聚合码 1，不发布。
- 先写 `.staging/<matter_id>.verify.json`；只有 `outcome=matched` 才用临时文件 +
  `os.replace` 原子发布 `<matter_id>.matter.json` / `.decision.json` / `.verify.json`，
  三件与 staging 逐字节一致；`mismatched` / `blocked` / `contract_violation`
  只写 staging verify，不发布、不覆盖旧最终文件；失败不删除旧最终文件。
  发布后 `decision.status` 仍为 `staged`，不会出现 `accepted`/`final`。
- 判定书里只允许出现本域记录（`organ_record_id` 前缀 `tax.` / `labor.` 与领域不符 → 3）；
  labor 条文库必须覆盖 `LCL-40`（N+1 口径）与 `LCL-47`（差异依据），缺其一 → 2。
- 不做 Markdown/DOCX、不改既有 `list`/`check` 语义；R2.2b 前不写人读复核手册、
  不做全量负控矩阵。

## 3. R2.0 已证明的真实规则差

本阶段从核心 7 中选了 `income-tax`，用同一事实卡在 2022/2023 两个规则坐标上实跑：

| 项目 | 主坐标 2022 | 对照坐标 2023 | 差（对照 − 主） |
|---|---|---|---|
| 子女教育 | 1000.00 元/孩/月；年额 12000.00 | 2000.00 元/孩/月；年额 24000.00 | +12000.00 |
| 赡养老人（独生） | 2000.00 元/月；年额 24000.00 | 3000.00 元/月；年额 36000.00 | +12000.00 |
| 专项附加扣除合计 | 3000.00 元/月；年额 36000.00 | 5000.00 元/月；年额 60000.00 | +24000.00 |
| 年度应纳税额 | 11880.00 | 9480.00 | **−2400.00** |
| 已预扣合计 | 11880.00 | 9480.00 | −2400.00 |

规则条目差异（两册均为 `status=已核对`）：

- 子女教育：2022 册 `S41 第五条第一款（每个子女每月1000元）` →
  2023 册 `S2023 第二条（1000→2000，自2023-01-01实施）`；
- 赡养老人：2022 册 `S41 第二十二条（一）（独生子女每月2000元）` →
  2023 册 `S2023 第三条（2000→3000，独生子女定额）`。

差异来自规则包参数本身，不是改输入事实。完整命令、输出、算术与条款版本见
[`docs/r2-case-gate.md`](r2-case-gate.md)；R2.1a/R2.1b 的运行时重算结果与上表一致
（2022 年 11880.00 / 2023 年 9480.00 / 差 −2400.00）。

## 4. R2 三个契约对象

| 对象 | 回答的问题 | 关键内容 | schema |
|---|---|---|---|
| `matter` | 这是什么事项、事实是什么、主/对照坐标是什么 | 事实及来源、事项日期/地区、问题清单、有序坐标对、待核对项 | [`docs/schemas/matter.schema.json`](schemas/matter.schema.json) |
| `decision` | 主坐标为何适用、对照为何未采用、逐项差多少 | 适用性/未采用理由、逐项结论与计算过程、差异分类、规则包身份、完整性 | [`docs/schemas/decision.schema.json`](schemas/decision.schema.json) |
| `decision-verify` | 独立重跑是否一致 | 从事实卡重算的数值、逐项比对、第一处分歧、聚合退出码 | [`docs/schemas/decision-verify.schema.json`](schemas/decision-verify.schema.json) |

契约细节（ID/文件名、哈希链、stale、失败暂存、退出码、verify 独立性）见
[`docs/r2-clauseproof-contract.md`](r2-clauseproof-contract.md)。

## 5. 器官三分（R2.3a 后活跃面 = 16 = 7 / 9）

| 分类 | 数量 | 名单 |
|---|---:|---|
| **主体核心** | **7** | `income-tax`、`labor-entitlement`、`food-label`、`occupational-surveillance`、`safety-fee`、`patent-annuity`、`ghg-ledger` |
| **可选扩展** | **9** | `labeling-claims`、`petfood-label`、`lease-terms`、`extreme-terms`、`bid-conformity`、`ebike-limits`、`pipl-audit`、`two-tickets`、`policy-review` |

R2.0 划出的「归档出活跃面 6」已在 **R2.3a（2026-11-30）** 执行退场：活跃注册表、
`packs/<slug>/`、随包数据、样例、器官文档与对应测试一并退出；Git 历史、Stage 2 台账、
历史审计与 waiver 不动。退场清单、逐项理由与边界见
[`docs/r2-organ-boundaries.md`](r2-organ-boundaries.md) §4；
可选 9 的逐器官对照评估（是否进主体 / 缺什么）见
[`docs/r2-optional-evaluation.md`](r2-optional-evaluation.md)。

## 6. 聚合工作流退出码（0/1/2/3）

| 码 | 含义 | 典型触发 |
|---|---|---|
| `0` | 完成且无必需阻断 | 必需结论全 `pass`、无 open blocking pending、主/对照对齐、verify matched |
| `1` | 交付不通过 | 必需结论 `fail`、open blocking pending、对照不一致、verify mismatched |
| `2` | 输入不合法 | 缺事项日期/地区、缺主坐标、主/对照坐标相同、未知坐标、事实值非法 |
| `3` | 契约违约 | schema 违约、哈希/ID/文件名/staging 违约、unverified 出确定结论、accepted/final、integrity 冒充 correctness、verify 信任 decision 数值、exit_code 越界 |

该聚合口径**不改变**既有单器官 `check` 的退出码语义（0/1/2/3 各自含义见各器官文档）。

## 7. 完整性（integrity）与复算（recompute）分开

- `integrity.scope` 只能是 `artifact_bytes_only`，`asserts_correctness` 恒为 `false`：
  字节哈希只能证明文件没被改，不能证明结论对。
- `recompute.scope` 是 `independent_rerun`：`decision-verify` 必须从 `matter` 事实卡重新执行，
  `numbers_source=recomputed_from_matter_facts`，`trusted_decision_numbers=false`。
- `decision` 自带的 `recompute.status` 只允许 `not_run`；
  `matched/mismatched/blocked` 只能由 `decision verify` 产出（R2.1b 已实现）。
- 发布门也按这层分离判定：`integrity.decision_sha256_matched=false`（字节被改）→ 1；
  字节完好但独立重跑不一致（`recompute=mismatched`）→ 1；两者互不替代。

## 8. Windows 前置约束

- `matter_id`、`decision_id`、`verify_id`、`fact_id`、`pack_id` 等落盘/路径 ID
  统一使用 `safeId`：只允许 ASCII 字母数字与 `._-`，不含冒号/斜杠/反斜杠；
- `safeId` 的 schema 直接拒绝 `CON`/`PRN`/`AUX`/`NUL`/`COM1-9`/`LPT1-9`
  的任意大小写及“保留名+扩展名”形态（如 `CON.txt`、`LPT9.x`）；
  `CONTRACT-001`、`COM10`、`NULL_POINT` 不被误伤；
- 文件名固定为 `<matter_id>.matter.json` / `<matter_id>.decision.json` /
  `<matter_id>.verify.json`，暂存区为 `.staging/` 下同名文件；
- 输出目录只允许这三类后缀；失败不得留下 `accepted`/`final` 半成品，也不得复用旧输出。

## 9. 文档索引

| 文档 | 内容 |
|---|---|
| [`docs/r2-clauseproof-contract.md`](r2-clauseproof-contract.md) | matter/decision/verify 字段、哈希链、stale、失败暂存、退出码 |
| [`docs/r2-clauseproof-review-manual.md`](r2-clauseproof-review-manual.md) | R2.2b 人读复核手册：复跑两域、定位全部差异、哈希链/发布门、负控、签字表 |
| [`docs/r2-clauseproof-expected-values.json`](r2-clauseproof-expected-values.json) | R2.2b 独立期望表（两域哈希/金额/差异；来源可追溯） |
| [`tools/review_decision.py`](../tools/review_decision.py) | R2.2b 只读核对工具（不写文件、不重跑器官；rc 0/1/2） |
| [`docs/r2-case-gate.md`](r2-case-gate.md) | R2.0 对照样本门：命令、输出、算术、规则条目、12 个负例、文件名断言 |
| [`docs/r2-organ-boundaries.md`](r2-organ-boundaries.md) | 核心 7 / 可选 9 / 归档 6 的逐项边界、退场门与 R2.3a 退场执行记录 |
| [`docs/r2-optional-evaluation.md`](r2-optional-evaluation.md) | R2.3a 可选 9 评估：真实对照场景 / 是否进主体 / 缺什么（不删除器官、不写成已验证） |
| [`samples/r2-contract/matter.example.json`](../samples/r2-contract/matter.example.json) | 合成契约示例（`provenance.synthetic=true`），不是真实案件 |

## 10. 非目标

- 不做通用法律问答，不自动联网承诺“最新法规”；
- 不生成法律意见，不替代律师、官方审查或专业签章；
- 不把内部阈值/数据契约冒充法规条款；
- 不把异版对照包装成避税或规避监管建议；
- 不让 LLM 决定适用条款、事实或最终结论；
- 不以覆盖行业数作为扩展目标。