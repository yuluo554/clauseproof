# clauseproof R2.0 · 对照样本与判定书契约门（实测）

> **结论：通过。** 从核心 7 中选定 `income-tax`，用同一事实卡在 2022/2023 两个
> **已核对**规则坐标上实跑，得到真实规则差 **2400.00 元**；差异可定位到两册规则包的
> 具体条目与条款。三份 schema、三个正例、12 个负例、3 项文件名断言全部闭合。
>
> 本阶段**未实现** `matter` / `decision` / `decision-verify` 命令；本文只证明契约与样本门。
> 所有命令与输出为本机实测，临时文件位于 `%TEMP%/clauseproof-r20/`，不改既有 samples。

## 1. 为什么选 income-tax

核心 7 中 `income-tax` 同时满足：

1. 有 2019–2026 八册随包规则包，年度坐标明确；
2. 2022→2023 存在**已核对**的专项附加扣除提标，直接改变金额；
3. 同一事实卡只需改变 `year` 坐标即可复现，不需要改金额/日期/申报项；
4. 差异可逐条定位到 `ruleset-*.json` 的 `value`、`ref.source`、`ref.clause`；
5. 两册相关条目 `status=已核对`，不存在 pending 依据。

`labor-entitlement` 也有地区×年度参数，但其差异更依赖地区参数包选择；本阶段保留为
第二域候选，不在 R2.0 伪造对照。核心 7 的完整边界见
[`docs/r2-organ-boundaries.md`](r2-organ-boundaries.md)。

## 2. 同一事实卡与坐标

事项：2022 纳税年度综合所得与专项附加扣除复核。

| 事实 | 值 | 来源定位 |
|---|---|---|
| 月工资薪金（gross） | `20000.00` 元 | `payroll/2022/monthly-gross` |
| 月数 | `12` | `payroll/2022/month-count` |
| 月专项扣除（社保等） | `0.00` 元 | `payroll/2022/special-deduction` |
| 子女教育孩数 | `1` | `claims/child-education/children` |
| 子女教育分摊比例 | `1.0`（100%） | `claims/child-education/share-ratio` |
| 赡养老人是否独生 | `true` | `claims/support-elderly/only-child` |

- 事项日期：`2022-12-31`；地区：`CN`（个人所得税为全国口径）。
- 主坐标：`year=2022`，`ruleset-2022.json`。
- 对照坐标：`year=2023`，`ruleset-2023.json`；**仅作误用对照，不适用本案**。
- 事实卡（不含 year/region/ruleset）规范化哈希：
  `bdb05c27c29096769ef183d3c191dd9425f3796ce46a0470b15bd2d61e8a24ba`。

### 2.1 事实未变证明

两个器官 subject 只在 `year` 上不同：

```diff
--- facts/matter-2022.json
+++ facts/matter-2023.json
@@ -1,5 +1,5 @@
 {
-  "year": 2022,
+  "year": 2023,
   "uniform_month": {"gross": "20000.00", "special_deduction": "0.00"},
   "month_count": 12,
   "special_additional_claims": [
     {"item": "child_education", "children": 1, "share_ratio": "1.0"},
     {"item": "support_elderly", "only_child": true}
   ]
 }
```

去掉 `year` 后两份 subject 的规范化 JSON 逐字节相同；金额、月数、扣除项、分摊比例、
独生标志均未改变。`year` 是规则坐标，进入 `coordinates[i].year`，不是事实值。

## 3. 规则包身份

| 坐标 | 规则包 | 文件 | sha256 |
|---|---|---|---|
| 2022 | `income-tax` / `2026-10-07` | `ruleset-2022.json` | `26840cab2aa720d7133604bb6a2dfcd97de8b416cd8d4fc9c6958c144837bd01` |
| 2023 | `income-tax` / `2026-10-07` | `ruleset-2023.json` | `03c0d7fedaf44af1514fe5c3b66355d6c7ab2dcce609533a5952edd95d804861` |
| 条文库 | `--basis clauses.json` | `clauses.json` | `46e9394405f255774f656afc4cd76ba4f5326a36c3e75144b5f4b36b7f244b75` |

条文库版本（`clauses.json.version`）= `2026-10-07`；所有相关条目版本均为 `2026-10-07`。

## 4. 命令、rc 与关键输出

命令模板（在产品仓根目录执行；`%TEMP%/clauseproof-r20/` 下为临时事实卡）：

```bash
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=src .venv/Scripts/python.exe -m clauseproof.cli \
  check income-tax \
  --input "$TEMP/clauseproof-r20/facts/matter-2022.json" \
  --basis src/clauseproof/packs/income-tax/data/clauses.json
```

2023 坐标仅把 `--input` 换成 `matter-2023.json`。每个坐标各跑两次，`rc` 均为 `0`。

| 坐标 | 运行 | rc | 文本输出 sha256 | JSON 输出 sha256 |
|---|---|---:|---|---|
| 2022 | run1 / run2 | 0 / 0 | `e4115f155f4b5af266d316cc794cbb6a851c36c16fcd4195e299c4fb8aa91e3b`（两次一致） | `72a09f933cfc4441a9074c9c9c72100cbe2e157f7f6d0da41e7605df2197f126`（两次一致） |
| 2023 | run1 / run2 | 0 / 0 | `471ae07ef0c0aa0a268c8d8fa6cd5789c25e02e76c60b523c7bb9add08050b56`（两次一致） | `22358dcae31938482d385fdf0e1bc5cff8427d7e94063a24573be66e88dacb84`（两次一致） |

### 4.1 2022（主坐标）关键行

```text
[pass] tax.claim:child_education — 子女教育（预扣+汇算）：1000.00 元/孩/月 × 1 孩 × 分摊 100% → 年额 12000.00 元 :: 个人所得税专项附加扣除暂行办法 / 第五条第一款（每个子女每月1000元） (2026-10-07)
[pass] tax.claim:support_elderly — 赡养老人（预扣+汇算）：独生子女定额 2000.00 元/月 × 12 个月 → 年额 24000.00 元 :: 个人所得税专项附加扣除暂行办法 / 第二十二条（一）（独生子女每月2000元） (2026-10-07)
[pass] tax.month:12 — 第 12 月：… 累计专项附加 36000.00 … = 累计应纳税所得额 144000.00；第 2 级 10.00%（速算 2520.00）→ 累计应预扣 11880.00；本期应预扣 1200.00 …
[pass] tax.result — 计算完成（2022 纳税年度）：逐月 12 期，已预扣 11880.00；汇算应纳税额 11880.00（应退/应补 0.00）；申报 2 项（月合计 3000.00 / 年合计 36000.00）
[pass] tax.settlement — 年度汇算：减除费用 60000.00，应纳税所得额 144000.00 → 第 2 级 10.00%（速算 2520.00）→ 年应纳税额 11880.00；已预扣 11880.00 → 应退税额 0.00
合计 16 条，阻断 0 条（pass=16 fail=0 na=0）
```

### 4.2 2023（对照坐标）关键行

```text
[pass] tax.claim:child_education — 子女教育（预扣+汇算）：2000.00 元/孩/月 × 1 孩 × 分摊 100% → 年额 24000.00 元 :: 国发〔2023〕13号 / 第二条（1000→2000，自2023-01-01实施） (2026-10-07)
[pass] tax.claim:support_elderly — 赡养老人（预扣+汇算）：独生子女定额 3000.00 元/月 × 12 个月 → 年额 36000.00 元 :: 国发〔2023〕13号 / 第三条（2000→3000，独生子女定额） (2026-10-07)
[pass] tax.month:12 — 第 12 月：… 累计专项附加 60000.00 … = 累计应纳税所得额 120000.00；第 2 级 10.00%（速算 2520.00）→ 累计应预扣 9480.00；本期应预扣 1000.00 …
[pass] tax.result — 计算完成（2023 纳税年度）：逐月 12 期，已预扣 9480.00；汇算应纳税额 9480.00（应退/应补 0.00）；申报 2 项（月合计 5000.00 / 年合计 60000.00）
[pass] tax.settlement — 年度汇算：减除费用 60000.00，应纳税所得额 120000.00 → 第 2 级 10.00%（速算 2520.00）→ 年应纳税额 9480.00；已预扣 9480.00 → 应退税额 0.00
合计 16 条，阻断 0 条（pass=16 fail=0 na=0）
```

## 5. 规则条目差异（两册均 `已核对`）

| 项目 | 2022 册条目 | 2022 值 / 状态 | 2023 册条目 | 2023 值 / 状态 |
|---|---|---|---|---|
| 子女教育 | `special_deductions.child_education.monthly_per_child`；ref `S41 第五条第一款（每个子女每月1000元）` | `1000` / `已核对` | 同路径；ref `S2023 第二条（1000→2000，自2023-01-01实施）` | `2000` / `已核对` |
| 赡养老人（独生） | `special_deductions.support_elderly.only_child_monthly`；ref `S41 第二十二条（一）（独生子女每月2000元）` | `2000` / `已核对` | 同路径；ref `S2023 第三条（2000→3000，独生子女定额）` | `3000` / `已核对` |

来源文号与 URL：

- `S41`：国发〔2018〕41号《个人所得税专项附加扣除暂行办法》，
  `https://www.gov.cn/zhengce/zhengceku/2018-12/22/content_5351181.htm`；
- `S2023`：国发〔2023〕13号《国务院关于提高个人所得税有关专项附加扣除标准的通知》，
  `https://www.gov.cn/zhengce/zhengceku/202308/content_6901207.htm`。

条文库 `clauses.json` 中对应条目：

| `clause_id` | `path` | `version` | 适用册（`packs`） |
|---|---|---|---|
| `S41:第五条第一款（每个子女每月1000元）` | 个人所得税专项附加扣除暂行办法 / 第五条第一款 | `2026-10-07` | 2019–2022 |
| `S41:第二十二条（一）（独生子女每月2000元）` | 个人所得税专项附加扣除暂行办法 / 第二十二条（一） | `2026-10-07` | 2019–2022 |
| `S2023:第二条（1000→2000，自2023-01-01实施）` | 国发〔2023〕13号 / 第二条 | `2026-10-07` | 2023–2026 |
| `S2023:第三条（2000→3000，独生子女定额）` | 国发〔2023〕13号 / 第三条 | `2026-10-07` | 2023–2026 |

两册 `review`：均为 `reviewed_at=2026-10-07`、`next_review=2027-01-31`；
2022 册 `basis_year=2022`，2023 册 `basis_year=2023`、`carry_forward_years=[2024,2025,2026]`。
相关 `sources` 的 `status` 全部为 `已核对`。

## 6. 差异算术

### 6.1 年度汇算

2022（主坐标）：

```text
月专项附加扣除 = 子女教育 1000.00 + 赡养老人 2000.00 = 3000.00
年专项附加扣除 = 3000.00 × 12 = 36000.00
应纳税所得额 = 240000.00 − 60000.00 − 0.00 − 36000.00 − 0.00 = 144000.00
年应纳税额 = 144000.00 × 10% − 2520.00 = 11880.00
已预扣合计 = 11880.00；应退/应补 = 11880.00 − 11880.00 = 0.00
```

2023（对照坐标）：

```text
月专项附加扣除 = 子女教育 2000.00 + 赡养老人 3000.00 = 5000.00
年专项附加扣除 = 5000.00 × 12 = 60000.00
应纳税所得额 = 240000.00 − 60000.00 − 0.00 − 60000.00 − 0.00 = 120000.00
年应纳税额 = 120000.00 × 10% − 2520.00 = 9480.00
已预扣合计 = 9480.00；应退/应补 = 9480.00 − 9480.00 = 0.00
```

差值（对照 − 主）：

```text
年应纳税额差 = 9480.00 − 11880.00 = −2400.00
年专项附加扣除差 = 60000.00 − 36000.00 = +24000.00
直接检验：+24000.00 × 10% = 2400.00（两坐标均停留在 10% 级距，故为线性）
```

### 6.2 逐月预扣

| 月份 | 2022 本期预扣 | 2023 本期预扣 | 差（2023 − 2022） |
|---:|---:|---:|---:|
| 1–3 | 360.00 / 月 | 300.00 / 月 | −60.00 / 月 |
| 4 | 1200.00 | 580.00 | −620.00 |
| 5–12 | 1200.00 / 月 | 1000.00 / 月 | −200.00 / 月 |
| **合计** | **11880.00** | **9480.00** | **−2400.00** |

逐月差异是专项附加扣除提标的下游结果，不是第三处独立规则变化；
`decision.differences` 将两条扣除标准标为 `rule_parameter_changed`，
月/汇算/汇总记录标为 `downstream_amount_changed`。

## 7. 契约验证

### 7.1 schema 与正例

```text
SCHEMA_CHECK 3/3 OK
POSITIVE matter VALID
POSITIVE decision VALID
POSITIVE verify VALID
POSITIVE SEMANTIC 3/3 OK
```

- 三份 schema 均通过 `Draft7Validator.check_schema`（draft-07 元校验）；
- 正例 `matter` = 仓内 `samples/r2-contract/matter.example.json`；
  `decision` / `verify` 正例在 `%TEMP%` 生成（不随仓提交，避免被误读为已发布判定书）；
- 正例语义校验覆盖：内容哈希、matter/decision 哈希链、facts_sha256 一致、
  ruleset 对齐、summary 计数、record 对齐、delta 算术、verify 独立重跑数值与计数。

正例身份：

| 对象 | `content_sha256` |
|---|---|
| matter | `89ad702fe297aa05e3230ca596e7ab8dfd752788ebf4918ed43696f0fd22aa76` |
| decision | `c0a74bd0226c2f6d0eb58eeac0b4140f620e110af2bd9638b669b0a565d38fda` |
| verify | `c29d8d4321309174902b1ed9c79dda545809631bbaa97eaabd48476d05331a96` |

decision 含 2 个坐标结果、每个 16 条记录（共 32 条）、16 条差异（2 条直接规则改变 +
14 条下游金额改变）；verify 的 32/32 条记录来自**run2 独立重跑**，不读 decision 数值。

### 7.2 12 个负例（恰好 12 个）

每个负例均在正例副本上做单点变异并重新封哈希（避免哈希噪声掩盖目标缺陷）；
“拒绝层”= schema 或语义契约检查；“聚合码”= 该缺陷在 R2 聚合口径下应映射的退出码。

| # | 负例 | 变异 | 拒绝层 | 聚合码 | 实际错误（摘要） |
|---:|---|---|---|---:|---|
| 1 | 缺事项日期 | `matter.event` 删除 `event_date` | schema `required` | 2 | `'event_date' is a required property` |
| 2 | 缺主坐标 | `coordinates` 只保留对照 1 项 | schema `minItems` | 2 | `[...] is too short` |
| 3 | 主对照坐标相同 | `coordinates=[2022, 2022 副本]` | schema `uniqueItems` | 2 | `[...] has non-unique elements` |
| 4 | 未知坐标 | 对照 `year=2027` / `ruleset-2027.json` | 语义（注册表） | 2 | `semantic: unknown coordinate year 2027` |
| 5 | 主对照事实不一致 | `results[1].facts_sha256=0*64` | 语义（事实哈希对齐） | 1 | `semantic: primary/contrast facts hash inconsistent` |
| 6 | unverified 却出确定结论 | 记录 `basis_ref.status=pending` 但 `verdict=pass` | schema `if/then` | 3 | `'pass' is not one of ['blocked','not_applicable']` |
| 7 | 缺未采用理由 | 删除 `applicability.contrast.not_adopted_reason` | schema `required` | 3 | `'not_adopted_reason' is a required property` |
| 8 | decision 状态 accepted/final | `decision.status=accepted`（另测 `final`） | schema `enum` | 3 | `'accepted' is not one of ['draft','staged','blocked','incomplete','rejected']`；`final` 同 |
| 9 | integrity.scope 冒充 correctness | `decision.integrity.scope=correctness` | schema `const` | 3 | `'artifact_bytes_only' was expected` |
| 10 | verify 信任 decision 数值 | `verify.trusted_decision_numbers=true` | schema `const` | 3 | `False was expected` |
| 11 | verify.exit_code=5 | `verify.exit_code=5` | schema `enum` + `oneOf` | 3 | `is not valid under any of the given schemas` |
| 12 | 保留名 matter_id=CON | `matter_id=CON`、`storage.file_name=CON.matter.json` | schema `safeId.not` | 3 | `'CON' should not be valid under {'pattern': ...}` |

实测汇总：**NEGATIVE RESULT 12/12 REJECTED**。其中负例 6 的实测必须为
`NEGATIVE unverified-definite-conclusion REJECTED rc=3`：合法存在但尚未闭合的
open blocking pending 属于交付不通过（1）；一旦产物把 `basis_ref.status=pending`
与确定 `verdict=pass/fail` 写在一起，它已经是违约产物（3，schema `if/then` 拒绝）。
另单独验证 `decision.status=final` 同样被 enum 拒绝（不另计为第 13 个负例）。

### 7.3 文件名与路径断言（3/3）

```text
FILENAME 3/3 OK :: M-2022-IT-001.matter.json, M-2022-IT-001.decision.json, M-2022-IT-001.verify.json
```

| # | 断言 | 结果 |
|---:|---|---|
| 1 | 三个文件名均无冒号；均属于 `.matter.json`/`.decision.json`/`.verify.json` 白名单；裸 `.json` 不被接受 | 通过 |
| 2 | 三个文件同基名 `M-2022-IT-001` | 通过 |
| 3 | `.staging/` 镜像同名文件，且三个暂存名互不相同 | 通过 |

保留名交叉验证（与 `safeId` 同一 schema 定义）：

```text
SAFEID ACCEPT 3/3 :: CONTRACT-001, COM10, NULL_POINT
SAFEID REFUSE 2/2 :: CON.txt, LPT9.x
SAFEID EXTRA RESERVED 6/6 :: CON, com1, LPT9, AUX.json, NUL, PRN
```

`CONTRACT-001` / `COM10` / `NULL_POINT` 不被误伤；`CON.txt` / `LPT9.x` 被拒绝。
另加测 6 个保留名形态（`CON`/`com1`/`LPT9`/`AUX.json`/`NUL`/`PRN`）也全部被拒绝，
但**不计入题面要求的 3 接受 + 2 拒绝**这一组。

补充穷举（不计入上述 3+2）：22 个保留名基名（CON/PRN/AUX/NUL + COM1-9 + LPT1-9）
× 全部大小写变体 × 5 种扩展形态（空、`.txt`、`.x`、`.json`、`.matter.json`）
= **880/880 REJECTED**：

```text
SAFEID EXHAUSTIVE 880/880 REJECTED
```

## 8. 复现命令

```bash
cd <clauseproof 产品仓根目录>

# 事实卡与两次双坐标 check（rc 均 0；输出逐字节一致）
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=src .venv/Scripts/python.exe -m clauseproof.cli \
  check income-tax --input "$TEMP/clauseproof-r20/facts/matter-2022.json" \
  --basis src/clauseproof/packs/income-tax/data/clauses.json
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=src .venv/Scripts/python.exe -m clauseproof.cli \
  check income-tax --input "$TEMP/clauseproof-r20/facts/matter-2023.json" \
  --basis src/clauseproof/packs/income-tax/data/clauses.json

# schema 元校验 + 三正例 + 12 负例 + 文件名断言（R2.0 临时校验脚本；不进产品仓）
PYTHONPATH="$TEMP/clauseproof-r20/tools" .venv/Scripts/python.exe \
  "$TEMP/clauseproof-r20/tools/build_positive.py" \
  "<clauseproof 产品仓根目录>" "$TEMP/clauseproof-r20"
```

> 临时校验脚本只用于 R2.0 证据生成，不是产品代码、不是产品测试；产品仓新增测试为 0。
> 负例的精确变异见 §7.2；审计可按该表在正例副本上复现。

## 9. 边界与未解问题

- 本阶段只证明**一个域、一组对照**成立；不证明核心 7 全部可用。
- `income-tax` 是年度坐标，不涉及地区差异；地区维度的真实对照留给
  `labor-entitlement` 或后续核心域。
- 对照坐标 2023 是“误用另一版”的反事实运行，不表示 2022 事项可选择 2023 册申报；
  `decision.applicability.contrast.not_adopted_reason` 必须写明这一点。
- 规则包 `2026-10-07` 是当前随包核对版本；后续法规变化须重新核对，旧结论可能 stale。
- 未实现任何 matter/decision 运行命令；R2.1 的亮点时刻（两版判定书解释金额差、
  缺日期/地区拒绝默认最新版、重跑一致）尚未演示。