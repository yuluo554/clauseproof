# clauseproof R2.0 · 对照样本与判定书契约

> **状态：R2.0 契约已锁定；R2.1a 已实现 `matter init` / `matter decide` /
> `decision assemble`，R2.1b 已实现 `decision verify` 与最终发布门；
> R2.2a 已增加第二核心域 `labor-entitlement`（经济补偿切片）；
> R2.2b 已交付人读复核手册、独立期望表与只读核对工具（复核本身由非作者审计执行）。**
> 本文锁定 `matter` / `decision` / `decision-verify` 三个对象的字段、哈希、文件名、
> 失败暂存与聚合退出码。R2.1a/R2.1b 只增加运行时与测试，不改本节锁定的字段、负例或聚合码；
> R2.2a 只把「单域硬编码」泛化为按 `ruleset.pack_id` 分派的领域适配器，
> **不改三个对象与三份 schema**。
> schema 位于 [`docs/schemas/`](schemas/)，R2.0 的实测证据见 [`docs/r2-case-gate.md`](r2-case-gate.md)；
> R2.1a/R2.1b 的实现边界与命令示例见 [`docs/clauseproof.md`](clauseproof.md)；
> R2.2a 第二域切片见 [`docs/r2-labor-slice.md`](r2-labor-slice.md)。
> R2.2b 复核手册见 [`docs/r2-clauseproof-review-manual.md`](r2-clauseproof-review-manual.md)，
> 期望表见 [`docs/r2-clauseproof-expected-values.json`](r2-clauseproof-expected-values.json)，
> 只读工具见 [`tools/review_decision.py`](../tools/review_decision.py)。

## 0. 适用范围

| 项 | R2.0 / R2.1a / R2.1b / R2.2a 口径 |
|---|---|
| 产品亮点 | 同一事实按事项时点/地区选择规则坐标，并说明主坐标与对照坐标的结论差 |
| 契约对象 | `matter`、`decision`、`decision-verify`（三份 schema 自 R2.0 起未改） |
| schema 版本 | `schema_version = "r2.0"` |
| 已实现命令 | `list` / `check`（记录级，未改）；R2.1a：`matter init`、`matter decide`、`decision assemble`；R2.1b：`decision verify` |
| 未实现命令 | 无（verify 已实现；R2.3/R2.4 主线未开始；R2.2b 手册/工具已交付，复核由审计执行） |
| 领域（R2.2a） | `income-tax`（年度册；`region=CN`，2019–2026）与 `labor-entitlement`（地区×年度；本切片只接 `severance`） |
| 领域识别 | 只认 `coordinates[].ruleset.pack_id`：两坐标必须相同且已注册；混用/未知 → 3（不取第一个） |
| 落盘边界 | `matter init` / `matter decide` / `decision assemble` 只写 `.staging/`；`decision verify` 先写 staging verify，matched 才发布最终三件套 |
| 判定书状态 | 禁止 `accepted` / `final`；发布后 `decision.status` 仍为 `staged` |
| 样例 | 合成契约示例，`provenance.synthetic=true`，不是法律意见/真实案件 |

**发布语义（R2.1b）**：`decision verify` 先写
`<out>/.staging/<matter_id>.verify.json`；只有 `integrity` 与独立重跑全部
`matched` 时，才用临时文件 + `os.replace` 原子发布
`<matter_id>.matter.json` / `<matter_id>.decision.json` / `<matter_id>.verify.json`
三件套，三件与 staging 逐字节一致。`mismatched` / `blocked` / `contract_violation`
只写 staging verify：不发布、不覆盖旧最终文件；失败不删除旧最终文件。
`accepted` / `final` 仍在禁止之列，发布不会改写 `decision.status`。
“全部 matched”指独立重跑除逐条 `records` 的 `verdict`/`amount` 外，还核对了
`differences`（对照差）与 `applicability`（适用性）；任何实质差异都不得发布。

## 1. 通用约定

### 1.1 稳定 ID 与 Windows 保留名

`matter_id`、`decision_id`、`verify_id`、`question_id`、`fact_id`、`source.ref_id`、
`pending_id`、`difference_id`、`record_key`、`pack_id`、`verifier_id` 使用同一个 `safeId` 定义：

```text
^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,62}[A-Za-z0-9])?$
```

并额外拒绝（任意大小写、可带扩展名）：

```text
CON / PRN / AUX / NUL / COM1-9 / LPT1-9
```

schema 里用 `not.pattern` 落实，不是只写在文档里：

```json
"not": {
  "pattern": "^([Cc][Oo][Nn]|[Pp][Rr][Nn]|[Aa][Uu][Xx]|[Nn][Uu][Ll]|[Cc][Oo][Mm][1-9]|[Ll][Pp][Tt][1-9])(\\..*)?$"
}
```

因此 `CON`、`con`、`CON.txt`、`LPT9.x`、`COM1` 被拒绝；
`CONTRACT-001`、`COM10`、`NULL_POINT` 不被误伤。

> `basis_ref.clause_id` 是法条/规则条目标识（可含冒号与中文），只用于溯源，
> **不参与**文件名或路径组装，因此不使用 `safeId`。所有会进入文件名/路径的 ID 都是 `safeId`。

### 1.2 文件名、暂存区与后缀白名单

逻辑 ID 与文件名分离。文件名一律以 `matter_id` 为基名：

| 对象 | 最终文件名 | 暂存文件名 |
|---|---|---|
| matter | `<matter_id>.matter.json` | `.staging/<matter_id>.matter.json` |
| decision | `<matter_id>.decision.json` | `.staging/<matter_id>.decision.json` |
| verify | `<matter_id>.verify.json` | `.staging/<matter_id>.verify.json` |

规则：

1. 文件名不得含冒号（Windows 盘符/ADS 风险）；`safeId` 已排除冒号、斜杠、反斜杠。
2. 三个文件同基名；`decision_id` / `verify_id` 是对象身份，不改变文件名。
3. 输出目录只允许 `.matter.json` / `.decision.json` / `.verify.json` 三类后缀；
   暂存区 `.staging/` 下镜像同名文件。不允许 `.json`、`.tmp`、`.bak` 等旁路后缀。
4. 失败时只允许留下 `.staging/` 下的未完成文件；不得把半成品发布到最终目录。

### 1.3 规范化 JSON 与哈希链

规范化：UTF-8；`sort_keys=true`；分隔符 `,` 与 `:`；`ensure_ascii=false`；无尾随换行。
等价于：

```python
json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
```

| 字段 | 覆盖范围 | 用途 |
|---|---|---|
| `facts_sha256` | 规范化后的 `facts` 数组（不含 year/region/ruleset） | 证明主/对照消费同一事实卡 |
| `content_sha256` | 对象去掉自身 `content_sha256` 后的规范化 JSON | 对象内容身份 |
| `integrity.artifact_sha256` | 对象去掉 `content_sha256` 与 `integrity.artifact_sha256` 后的规范化 JSON | 字节完整性，不证明正确性 |
| `matter_sha256` | `matter.content_sha256` | decision/verify 对齐事项 |
| `decision_sha256` | `decision.content_sha256` | verify 对齐判定书 |
| `stale.based_on_*` | 上述内容哈希 | 判断是否过期 |

`facts_sha256` 不包含坐标 year/region/ruleset：同一事实卡在两个坐标上必须得到同一哈希；
坐标进入 `coordinates[i]` 与器官适配层的 `subject.year`，不进入事实值。

### 1.4 stale

| 对象 | stale 判定 |
|---|---|
| `matter` | `stale.is_stale=true` 表示事实卡在声明后又被改动；可带 `reason` / `against_sha256` |
| `decision` | `stale.based_on_matter_sha256 != 当前 matter.content_sha256` → stale |
| `verify` | `stale.based_on_decision_sha256 != 当前 decision.content_sha256` → stale |

stale 的 decision/verify 不得被当作当前结论使用；必须重新组装/重跑。

## 2. `matter`（事项事实卡）

schema：[`docs/schemas/matter.schema.json`](schemas/matter.schema.json)

| 字段 | 必填 | 规则 |
|---|---|---|
| `schema_version` | ✅ | 常量 `"r2.0"` |
| `matter_id` | ✅ | `safeId`；稳定、可复现；不随文件名变化 |
| `status` | ✅ | `draft` / `staged` / `locked` |
| `event.event_date` | ✅ | `YYYY-MM-DD`；事项发生时点；不得缺省 |
| `event.region` | ✅ | `CN`（全国）或六位行政区划代码；不得缺省 |
| `questions` | ✅ | 至少 1 条；`question_id` + `text` |
| `facts` | ✅ | 至少 1 条；事实值、单位、来源、定位、取得日期 |
| `coordinates` | ✅ | **有序坐标对，恰好 2 项**：`[0]` 主坐标，`[1]` 对照坐标；`uniqueItems=true`，两项完全相同必须被拒绝 |
| `pending` | ✅ | 待核对/缺证项；`blocking` + `status` |
| `provenance` | 可选 | `synthetic` + `purpose`；契约示例必须 `synthetic=true` 且 `purpose="contract-example"`，并置 `not_legal_advice=true` / `not_real_case=true` |
| `stale` | ✅ | `is_stale`；可选 `reason` / `against_sha256` |
| `storage` | ✅ | `staging_dir=".staging"` + `file_name`（`.matter.json`） |
| `content_sha256` | ✅ | 见 §1.3 |

事实对象：

| 字段 | 必填 | 规则 |
|---|---|---|
| `fact_id` | ✅ | `safeId` |
| `kind` | ✅ | `amount` / `count` / `ratio` / `date` / `boolean` / `text` |
| `value` | ✅ | `amount` 为两位小数金额字符串；`count` 为非负整数；`ratio` 为 0–1 字符串；`date` 为日期；`boolean` 为布尔；`text` 为非空字符串 |
| `unit` | 条件 | `amount→CNY`；`count→months/persons`；`ratio→ratio`；其余按需 |
| `source.source_type` | ✅ | `user_provided` / `official_document` / `system_record` |
| `source.ref_id` | ✅ | `safeId` |
| `source.locator` | ✅ | 来源内定位；不得含冒号或反斜杠 |
| `source.retrieved_at` | ✅ | `YYYY-MM-DD` |

坐标对象：

| 字段 | 必填 | 规则 |
|---|---|---|
| `year` | ✅ | 整数；schema 允许 2019–2100，具体注册表由产品层校验（income-tax 2019–2026；labor 按地区×年度册登记） |
| `region` | ✅ | `CN` 或六位行政区划代码（income-tax 只允许 `CN`；labor 只允许已登记地区码） |
| `ruleset.pack_id` | ✅ | `safeId`；两坐标必须相同且已注册（`income-tax` / `labor-entitlement`） |
| `ruleset.pack_version` | ✅ | `YYYY-MM-DD`（本条数据核对日期） |
| `ruleset.pack_file` | ✅ | 文件名（`.json`），不含路径/冒号；必须与坐标地区×年度（labor）或年度（tax）逐一相符 |
| `ruleset.pack_sha256` | ✅ | 64 位十六进制；规则包位级身份 |

## 3. `decision`（复核判定书）

schema：[`docs/schemas/decision.schema.json`](schemas/decision.schema.json)

| 字段 | 必填 | 规则 |
|---|---|---|
| `schema_version` | ✅ | 常量 `"r2.0"` |
| `decision_id` | ✅ | `safeId` |
| `matter_id` | ✅ | `safeId`；必须与来源 matter 一致（产品层校验） |
| `matter_sha256` | ✅ | 必须等于 `matter.content_sha256` |
| `status` | ✅ | `draft` / `staged` / `blocked` / `incomplete` / `rejected`；**不含 `accepted` / `final`** |
| `coordinates` | ✅ | 与 matter 一致的有序坐标对；`uniqueItems=true` |
| `facts` | ✅ | 与 matter 同一事实卡（去坐标后的快照） |
| `facts_sha256` | ✅ | `facts` 数组规范化哈希 |
| `applicability` | ✅ | `primary` / `contrast` 两项；见下 |
| `results` | ✅ | 恰好 2 项，顺序对应坐标；每项含逐项 `records` 与 `summary` |
| `differences` | ✅ | 至少 1 项；按 `record_key` 对齐主/对照记录 |
| `pending` | ✅ | 待核对/缺证项 |
| `integrity` | ✅ | `scope="artifact_bytes_only"`、`asserts_correctness=false`、`artifact_sha256` |
| `recompute` | ✅ | `scope="independent_rerun"`；R2.0 的 decision 只允许 `status="not_run"` |
| `stale` | ✅ | `is_stale` + `based_on_matter_sha256` |
| `disclaimer` | ✅ | 非法律意见/非官方结论声明 |
| `storage` | ✅ | `.staging` + `.decision.json` |
| `content_sha256` | ✅ | 见 §1.3 |

适用性对象：

| 字段 | 必填 | 规则 |
|---|---|---|
| `adopted` | ✅ | 主坐标 `true`；对照坐标 `false` |
| `selection_reason` | ✅ | 为何选/为何对照 |
| `not_adopted_reason` | 条件 | `adopted=false` 时必填；缺该理由必须被拒绝 |

逐项记录（`results[].records[]`）：

| 字段 | 必填 | 规则 |
|---|---|---|
| `record_key` | ✅ | `safeId`；主/对照按此对齐 |
| `organ_record_id` | ✅ | 器官账本原始记录 ID（可含冒号/中文，只作溯源） |
| `verdict` | ✅ | `pass` / `fail` / `not_applicable` / `blocked` |
| `message` | ✅ | 人读结论 |
| `amount` | 条件 | 有金额时两位小数字符串 |
| `basis_ref.clause_id` | ✅ | 条款/条目 ID |
| `basis_ref.path` | ✅ | 条款路径 |
| `basis_ref.version` | ✅ | 条款版本日期 |
| `basis_ref.status` | ✅ | `verified` / `pending`；`pending` 时 `verdict` 只能是 `blocked` / `not_applicable`（schema 强制） |
| `calculation.formula` | ✅ | 可读公式 |
| `calculation.substitution` | ✅ | 代入过程 |
| `calculation.intermediate` | 可选 | 中间量列表 |
| `calculation.result` | ✅ | 结果 |
| `calculation.rounding` | ✅ | `ROUND_HALF_UP` / `none` |
| `evidence` | 可选 | 器官证据对象 |

差异对象：

| 字段 | 必填 | 规则 |
|---|---|---|
| `difference_id` | ✅ | `safeId` |
| `record_key` | ✅ | 必须能在两个坐标的记录中找到 |
| `classification` | ✅ | `rule_parameter_changed` / `policy_applicability_changed` / `rule_added` / `rule_removed` / `conclusion_changed` / `downstream_amount_changed` / `unchanged` |
| `primary` / `contrast` | ✅ | 各自 `amount`（可选）+ `verdict` |
| `delta` | 条件 | `contrast − primary`，两位小数 |
| `cause.kind` | ✅ | `rule_parameter_changed` / `policy_applicability_changed` / `rule_added` / `rule_removed` / `downstream` / `none` |
| `cause.explanation` | ✅ | 差异来自哪条规则/参数 |
| `cause.primary_basis` / `contrast_basis` | ✅ | 两侧条款锚点与版本 |

## 4. `decision-verify`（独立重跑回执）

schema：[`docs/schemas/decision-verify.schema.json`](schemas/decision-verify.schema.json)

| 字段 | 必填 | 规则 |
|---|---|---|
| `schema_version` | ✅ | 常量 `"r2.0"` |
| `verify_id` | ✅ | `safeId` |
| `matter_id` / `matter_sha256` | ✅ | 对齐来源 matter |
| `decision_id` / `decision_sha256` | ✅ | 对齐被核 decision |
| `numbers_source` | ✅ | 常量 `"recomputed_from_matter_facts"` |
| `trusted_decision_numbers` | ✅ | 常量 `false`；禁止把 decision 数值当输入 |
| `integrity.scope` | ✅ | 常量 `"artifact_bytes_only"` |
| `integrity.decision_sha256_matched` | ✅ | decision 内容哈希是否匹配 |
| `integrity.asserts_correctness` | ✅ | 常量 `false` |
| `recompute.mode` | ✅ | 常量 `"independent_rerun"` |
| `recompute.status` | ✅ | `matched` / `mismatched` / `blocked` |
| `recompute.records_compared` / `records_matched` | ✅ | 比对计数 |
| `recompute.first_divergence` | 可选 | 第一处分歧：`record_key` + `field` + `expected` + `actual` |
| `coordinate_results` | ✅ | 恰好 2 项；每项由独立重跑产生：year/region/ruleset/facts_sha256/recomputed_result_amount/recomputed_verdict/exit_code/records_compared/records_matched |
| `exit_code` | ✅ | `0` / `1` / `2` / `3` |
| `outcome` | ✅ | `matched` / `mismatched` / `invalid_input` / `contract_violation` |
| `stale` | ✅ | `is_stale` + `based_on_decision_sha256` |
| `storage` | ✅ | `.staging` + `.verify.json` |
| `content_sha256` | ✅ | 见 §1.3 |

`outcome` 与 `exit_code` 由 schema 的 `oneOf` 强制一一对应：

| outcome | exit_code |
|---|---:|
| `matched` | `0` |
| `mismatched` | `1` |
| `invalid_input` | `2` |
| `contract_violation` | `3` |

**verify 不得信任 decision 的数值**：`numbers_source` 必须指向事实卡重跑；
`trusted_decision_numbers` 恒 `false`；`coordinate_results[].recomputed_result_amount`
由独立重跑产生后，才允许与 decision 比对。比对一致只说明“重跑一致”，
不说明规则本身正确，也不说明事实真实。

**verify 的比较面（R2.1b-fix1）**：独立重跑除逐条 `records` 的 `verdict`/`amount`
外，还从同一事实卡重算并核对 `differences`（`delta` 算术、`classification`、
`cause.kind/explanation/primary_basis/contrast_basis`）与 `applicability`
（`adopted`、`selection_reason`、`not_adopted_reason`）。任一项不符即
`recompute.status=mismatched`、`outcome=mismatched`、聚合码 1，并写
`first_divergence` 指向首个差异；此时不得发布、不得覆盖旧最终文件。

## 5. 聚合工作流退出码

| 码 | 含义 | 触发（R2 口径） |
|---|---|---|
| `0` | 完成且无必需阻断 | 必需结论全 `pass`；无 open blocking pending；主/对照记录对齐；verify `matched` |
| `1` | 交付不通过 | 必需结论 `fail`；open blocking pending；对照不一致/金额差未能解释；verify `mismatched` |
| `2` | 输入不合法 | 缺事项日期/地区；缺主坐标；主/对照坐标相同；未知坐标；事实值非法（金额/日期/比例） |
| `3` | 契约违约 | schema 违约；哈希/ID/文件名/staging 违约；unverified 出确定结论；`accepted`/`final`；`integrity.scope=correctness`；verify 信任 decision 数值；`exit_code` 越界 |

该聚合口径不改变既有单器官 `check` 的退出码；各器官文档中的 0/1/2/3 语义保持不变。

> **pending 的两种形态（必须区分）**
> - **合法存在的 open blocking pending**：事项尚未闭合、产物没有写确定结论 →
>   交付不通过，聚合码 **1**；
> - **已产出的非法产物**：`basis_ref.status=pending` 与确定 `verdict=pass/fail`
>   同时出现 → 违约产物，聚合码 **3**（schema `if/then` 拒绝发布）。
> 负例 6 属后者，因此是 3，不是 1。

## 6. 失败暂存与恢复

1. **先写暂存区**：所有对象先写 `.staging/<matter_id>.<kind>.json`，再做 schema、
   语义、哈希与（verify 的）独立重跑校验。
2. **通过才发布**：校验全部通过后，原子改名为 `<matter_id>.<kind>.json`；
   未通过不得发布，不得把 `draft/staged` 伪装成 `accepted/final`。
3. **失败不覆盖旧输出**：失败运行只影响本次 `.staging/` 文件；不得复用上一次的
   decision/verify 充当本次结果。旧最终文件若存在，只能通过哈希/stale 判断为过期，
   不得静默当作当前结论。
4. **恢复**：修正输入事实或坐标后整批重跑；重跑生成新的 `content_sha256`；
   旧输出保留但标记 stale，或按产品策略清理，不得复用。
5. **重试/异常路径**：暂存写入失败、发布改名失败、校验中断都必须显式失败；
   不得留下可被误读为完成的最终文件。

## 7. 完整性 vs 复算

| 维度 | `integrity` | `recompute` |
|---|---|---|
| 回答 | 文件字节是否被改 | 从事实卡重算是否得到同一结论 |
| 依据 | `artifact_sha256` / `decision_sha256` | 独立执行器官 + 逐项比对 |
| 失败含义 | 工件被篡改/版本不符 | 数值或结论不一致 |
| 能否互相替代 | **否** | **否** |
| 禁止 | `scope=correctness`、`asserts_correctness=true` | 抄 decision 数值、`trusted_decision_numbers=true` |

## 8. R2.0 负向契约门（12 项）

R2.0 以 12 个负例锁定契约；逐项变异、拒绝层与实际错误见
[`docs/r2-case-gate.md`](r2-case-gate.md) §7。摘要：

1. 缺事项日期；2. 缺主坐标；3. 主/对照坐标相同；4. 未知坐标；
5. 主/对照事实不一致；6. unverified 却出确定结论；7. 缺未采用理由；
8. decision 状态 `accepted`/`final`；9. `integrity.scope` 冒充 correctness；
10. verify `trusted_decision_numbers=true`；11. verify `exit_code=5`；
12. 保留名 `matter_id=CON`。

12/12 必须被拒绝；任一未拒绝即契约门失败，不得进入 R2.1。

## 9. 合成示例与真实事项

| `provenance` | 要求 |
|---|---|
| `purpose="contract-example"` | 必须 `synthetic=true`；必须 `not_legal_advice=true`；必须 `not_real_case=true`；不得含真实机构/个人信息 |
| `purpose="real-matter"` | `synthetic=false`；事实来源必须可定位；不得把真实敏感案件提交到仓内 |

仓内只提交 `samples/r2-contract/matter.example.json`（合成契约示例）；
decision/verify 正例在 R2.0 验证脚本的临时目录中生成，不随仓提交，避免被误读为已发布判定书。

## 10. 未实现与进入 R2.1 的条件

R2.0 完成不代表产品可用。进入 R2.1 必须同时满足：

- 本契约与三份 schema 通过审计；
- 至少一组 **已核对规则包** 的真实规则差样本成立（本阶段：income-tax 2022/2023，差 2400.00）；
- 12/12 负例拒绝、3/3 文件名断言、3/3 schema/正例通过；
- 全量测试与推送 sha 的 CI 全绿；
- 审计独立复核通过。

R2.1a 已实现 `matter init/decide` 与 `decision assemble`；R2.1b 已实现
`decision verify` 与最终发布门：只有独立重跑 matched 才发布最终三件套，
判定书状态仍为 `staged`。发布能力不等于真实案件可用；仓内样例仍是合成契约示例，
不构成法律意见，也不替代官方申报或审查。
## 11. R2.2a：领域适配器与第二核心域（labor-entitlement）

R2.1 的 matter/decision/verify 是 `income-tax` 单域硬编码。R2.2a 把「领域」抽成
**适配器**：`src/clauseproof/r2/domains.py`（接口 + 注册表）与
`src/clauseproof/r2/adapters/{income_tax,labor_entitlement}.py`（两域映射）。
**三份 schema 与三个契约对象一字未改**；R2.1 的 income-tax 输出逐字节不变。

### 11.1 领域如何识别

- 只看 `coordinates[].ruleset.pack_id`，**不新增 `domain` 字段**；
- 两个坐标的 `pack_id` 必须相同且已注册（`income-tax` / `labor-entitlement`）；
  混用 → 3（明确拒绝「取第一个坐标的领域」，不跨域混算）；未知 → 3；
- 同一 `pack_id` 下，地区/年度由**坐标**提供：`income-tax` 只提供 `year`
  （`region` 固定 `CN`）；`labor-entitlement` 提供 `region` + `year`。
  事实卡里不放地区/年度，`facts_sha256` 因此跨坐标一致。

### 11.2 两域共享什么、不共享什么

| 层 | 共享 | 说明 |
|---|---|---|
| `matter` / `decision` / `decision-verify` 对象 | ✅ | 字段、哈希链、文件名、staging/发布门、聚合退出码 0/1/2/3 |
| 输入门结构（日期/地区必填、恰好 2 坐标、坐标不得相同、事实值类型） | ✅ | 取值是否合法由适配器判定 |
| 事实完整性门 | ❌ | 各域自己的具名事实（income-tax 6 条；labor 20 条） |
| 规则包身份校验 | ❌ | income-tax 走 `packs/income-tax/data/manifest.json`；labor 走 `packs/labor-entitlement/data/manifest.json` |
| 事实卡 → 器官 subject | ❌ | 各域 append 坐标字段的方式不同（`year` / `employment.region_code, year`） |
| 记录金额 / 算式 / 差异分类 / 差异依据 / 适用性措辞 | ❌ | 全部在适配器里，按领域分离 |
| 专业规则（判定内核） | ❌ | 只在器官 `evaluate(subject, basis)`；r2 层不 import 规则函数 |

记录身份按领域生成：income-tax `rule_id` → `-`（例 `tax-result`，与 R2.1 一致）；
labor → `_`（例 `labor_severance`）。判定书里出现它域记录
（`organ_record_id` 前缀不符）→ 契约违约 3。

### 11.3 两个切片（本批）

| 域 | 坐标 | 事实卡 | 记录锚点 | 坐标级金额 |
|---|---|---|---|---|
| `income-tax` | `year` 2022 / 2023（`region=CN`） | 6 条（工资/月数/专扣/子女/分摊/独生子女） | `tax.result`（LCL 无关，条款来自个税规则包） | `tax.result.annual_tax` |
| `labor-entitlement` | `region` 310000 / 110000 × `year` 2026 | 20 条（入职/解除日期、12 个月工资、工时制、年限、书面合同、年休假、解除情形、30 日通知） | `labor.severance@LCL-40`（N+1），`basis_ids` 含 `LCL-40`/`LCL-47` | `labor.severance.amount` |

labor 切片只接 `severance`（`modules=["severance"]`）；`overtime` /
`annual_leave` / `double_wage` 不在本批。

### 11.4 本批负控（R2.2b 做全量矩阵）

| 编号 | 场景 | 期望 | 实测（`tests/test_r2_labor_slice.py`） |
|---|---|---|---|
| A | 两坐标 `pack_id` 混用（tax/labor 任一方向）| 3 | `matter decide` / `matter init` 拒绝；判定书混入它域记录 → verify `contract_violation` 3 |
| B | pending 地区×年度（440000/2026）作主/对照 | 2 | decide/assemble 2、无 decision；verify 2（不得 matched） |
| C | labor 条文库删 `LCL-47` | 2 | decide/assemble 2；`basis_ref.status=pending` + `pass` → schema/契约 3 |
| D | 改 `pack_sha256` / `pack_file` / `pack_version` | 3 | init 与 decide 均 3；坐标 2025 不被“最新年”覆盖 |
| E | 删 `FACT-TERMINATE-DATE` 或全部 `FACT-WAGE-*` | 2 | decide/assemble 2、无 decision（缺证不默认） |
| F | income-tax 回归 | 值不变 | 16/16、`11880.00`/`9480.00`/`-2400.00`、32/32 matched，三件套字节与 R2.1 基线一致 |
| G | 确定性 | 字节一致 | 双跑三件套字节一致；无绝对路径/时间戳 |

### 11.5 边界与非目标

- ❌ 本批不写人读复核手册、不宣称非作者复核（R2.2b）；
- ❌ 不做 pending/伪条款/跨册的全量负控矩阵（本批只覆盖 A–G 每条至少一项）；
- ❌ 不新增第二地区/年度默认值：未知年度或未登记地区一律 2/3，不做“取最新年”；
- ❌ `M0` 类（历史器官）不受影响，`labor-entitlement` 器官内核与 `data/**` 未改；
- ⚠️ 广东（440000）/江苏（320000）参数包仍为 `status=pending`：可写进 matter 身份，
  但决定/组装/核验一律被器官 status 门控拦截（2），不得出金额；
- ⚠️ 样例 `M-2026-LAB-001` 为合成契约示例，不构成法律意见，也不是真实案件：
  经济补偿数值只用于证明「同一事实 × 两个已核对地区坐标」的契约链路。

## 12. R2.2b：人读复核手册与只读核对工具

R2.2b **不改** `matter` / `decision` / `decision-verify` 三份 schema、产品代码、
样例、CI 与 R2.2a 的 26 项测试；只新增复核交付面：

| 交付 | 路径 | 作用 |
|---|---|---|
| 人读复核手册 | [`docs/r2-clauseproof-review-manual.md`](r2-clauseproof-review-manual.md) | 非作者复核人按文档复跑两域、定位 labor 全部差异、核哈希链/发布门、执行负控并签字 |
| 独立期望表 | [`docs/r2-clauseproof-expected-values.json`](r2-clauseproof-expected-values.json) | 两域文件/content/artifact/pack 哈希与关键值；来源写 `sources`（labor 参数包+公式；income-tax R2.1 基线） |
| 只读核对工具 | [`tools/review_decision.py`](../tools/review_decision.py) | 三件套 × 期望表对账；`rc=0` 全过 / `1` 有差异 / `2` 输入不合法；不写文件、不重跑器官、不复用 `r2.canon/decision/verify` |
| 守门测试 | `tests/test_r2_review_manual.py` | 27 项：期望表溯源、两域 rc0、8 类篡改 rc1、输入非法 rc2、只读 manifest、手册值与命令复现 |

边界：

- **手册完成 ≠ 复核通过**。本批不宣称“第二复核已完成/通过”；
  实际复核由非作者审计/复核人执行并签署。
- 工具只做**对账**：不判断规则/数值正确性、不校验事实真实性、不校验条文原文；
  `integrity` 只证明字节未改，`recompute` 只证明独立重跑一致。
- 复核范围仍只覆盖 labor `severance` 切片与 income-tax 2022/2023 回归；
  广东/江苏 pending 参数包不出金额；样例不是法律意见。
