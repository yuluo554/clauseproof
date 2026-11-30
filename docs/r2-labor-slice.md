# R2.2a · 第二核心域 `labor-entitlement` 经济补偿切片

> **状态：已实现（R2.2a）。** 本切片只把 `labor-entitlement` 的 **经济补偿/赔偿金
> （severance）** 接进 R2 事项链路；加班费、未休年休假、二倍工资不在本批。
> 本文记录切片边界、期望数值与实测证据；契约字段仍以
> [`docs/r2-clauseproof-contract.md`](r2-clauseproof-contract.md) 为准（未改）。

## 1. 为什么是这个切片

R2.1 只证明了 `income-tax`（年度册）一条链路；R2.2a 要证明同一套 matter/decision/verify
能承载**第二种坐标维度**。`labor-entitlement` 有 8 份 `地区 × 年度` 参数包与
`status` 门控，上海（310000）/北京（110000）2026 两册均已核对，且社平工资不同 →
同一事实卡只换地区坐标就能复现金额差，正好检验「坐标不改事实、专业规则不共享」。

## 2. 领域适配器（本批新增）

```
src/clauseproof/r2/domains.py              # DomainAdapter 接口 + 注册表 + pack_id 分派
src/clauseproof/r2/adapters/income_tax.py  # R2.1 逻辑原样迁入（输出值不变）
src/clauseproof/r2/adapters/labor_entitlement.py  # 本切片
```

- **识别领域**：两坐标 `ruleset.pack_id` 必须相同且已注册；混用 → 3，不取第一个；
- **不共享专业规则**：适配器只做映射（事实卡 → subject、坐标门、规则包身份、
  记录金额/算式、差异分类与依据、适用性措辞），判定数值只来自
  `pack.evaluate(subject, basis)`；r2 层不 import 任何 `packs/**/engine/*` 或 `rules.py`；
- **坐标提供地区/年度**：事实卡不放地区/年度 → `facts_sha256` 跨坐标一致；
- **规则包身份**：labor 的 `data/manifest.json`（`version=2026-10-13`）逐坐标核对
  `pack_file = ruleset-<region>-<year>.json`、`pack_version`、`pack_sha256`
  （与随包文件字节一致）；
- **status 门控不另建**：pending 条目由器官自身门控拒绝（`ValueError` → 聚合 2），
  适配器不得放行、不得补默认值。

## 3. 事实卡（同一份，20 条具名事实）

| fact_id | kind | 值 | 说明 |
|---|---|---|---|
| `FACT-HIRE-DATE` | date | `2018-03-01` | 入职 |
| `FACT-TERMINATE-DATE` | date | `2026-06-30` | 解除 |
| `FACT-WAGE-01` … `FACT-WAGE-12` | amount/CNY | `40000.00` ×12 | 解除前 12 个月 |
| `FACT-WORK-SYSTEM` | text | `standard` | 标准工时 |
| `FACT-SERVICE-YEARS` | text | `8.5` | 累计工作年限（器官按日期复核） |
| `FACT-CONTRACT-SIGNED` | boolean | `true` | 已签书面合同 |
| `FACT-ANNUAL-LEAVE-TAKEN` | text | `0` | 本切片不计算年休假 |
| `FACT-TERMINATION-GROUND` | text | `employer_unilateral_no_fault` | 无过失性辞退（第 40 条） |
| `FACT-NOTIFIED-30D` | boolean | `false` | 未提前 30 日通知 → 代通知金 |

每条事实都带 `source.{source_type, ref_id, locator, retrieved_at}`；缺任一条 →
`matter decide` / `assemble` 聚合码 2，不产出 decision（不默认值、不跳过）。

## 4. 两个坐标与期望数值

| 坐标 | 地区 | 年度 | 规则包 | 社平工资/月 | 封顶基数（×3） | 金额 |
|---|---|---|---:|---:|---:|---:|
| 主 | 310000 上海 | 2026 | `ruleset-310000-2026.json`（sha `18cfb06d…8cf18`） | 12577.00 | 37731.00 | **360713.50** |
| 对照 | 110000 北京 | 2026 | `ruleset-110000-2026.json`（sha `2e2e8cc7…005f9`） | 12116.00 | 36348.00 | **348958.00** |

- 口径：`employer_unilateral_no_fault` + 未提前 30 日通知 → **N+1**；
- 工作年限：2018-03-01 → 2026-06-30 = 8 年 3 个月 29 天，余日 ≥15 天计半个月，
  满 6 个月不满 1 年按 1 年（不触发）→ **8.5 年**；
- 月均工资 40000.00 > 封顶基数 → 三倍封顶生效，年限未超 12 年上限；
- 金额：上海 `37731.00 × 8.5 + 40000.00 = 360713.50`；北京 `36348.00 × 8.5 + 40000.00 = 348958.00`；
- 差异：`delta = 348958.00 − 360713.50 = -11755.50`，来源是**社平工资/三倍封顶基数不同**
  （1383.00 × 8.5 = 11755.50），不是输入事实被改动。

## 5. 判定书映射（本切片）

| 判定书字段 | labor 映射 |
|---|---|
| `results[].records[].record_key` | `labor_severance`（safeId） |
| `organ_record_id` | `labor.severance@LCL-40`（N+1 口径锚点；`basis_ids` 含 `LCL-40`/`LCL-47`） |
| `amount` | `labor.severance.amount` |
| `calculation` | `经济补偿 = 封顶后基数 × 工作年限 + 代通知金`，代入 `37731.00 × 8.5 + 40000.00 = 360713.50` |
| `differences[].classification` | `downstream_amount_changed` |
| `differences[].cause.kind` | `rule_parameter_changed` |
| `differences[].cause.explanation` | 点名社平工资三倍封顶基数（37731.00 / 36348.00）、工作年限 8.5 年、delta |
| `differences[].cause.primary_basis/contrast_basis` | `LCL-47`（第 47 条三倍封顶）+ 各自规则包身份 |
| `applicability.primary.adopted` | `true`（事项 2026-06-30 / 310000 匹配主坐标） |
| `applicability.contrast.not_adopted_reason` | 「北京坐标仅作地区对照，不适用于上海事件……」 |
| `status` / `recompute.status` | `staged` / `not_run`（R2.0 契约） |

`basisRef` 的 schema 是 `additionalProperties=false`，因此规则包身份写在 `path` 的
溯源串里（`中华人民共和国劳动合同法 / 第四十七条；规则包 ruleset-310000-2026.json
（pack_version=…，pack_sha256=…）`），不新增字段。

## 6. 实测证据

命令（仓根，`samples/r2-labor/matter.labor.json`）：

```bash
clauseproof matter init     --request samples/r2-labor/matter.labor.json --out /tmp/lab
clauseproof matter decide   --matter /tmp/lab/.staging/M-2026-LAB-001.matter.json \
                            --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out /tmp/lab
clauseproof decision assemble --matter /tmp/lab/.staging/M-2026-LAB-001.matter.json \
                            --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out /tmp/lab
clauseproof decision verify --matter /tmp/lab/.staging/M-2026-LAB-001.matter.json \
                            --basis src/clauseproof/packs/labor-entitlement/data/clauses.json --out /tmp/lab
```

| 命令 | 实测 |
|---|---|
| `matter init` | rc 0；`content_sha256=8004fe62bbd0a116d262578b780ac0b57f3e436f13628762232ebeaa95aeb80c`；只写 staging |
| `matter decide` | rc 0；主/对照各 1 条，`pass=1`；不写文件 |
| `decision assemble` | rc 0；`records=1/1`、`differences=1`、`status=staged`；只写 staging |
| `decision verify` | rc 0；`outcome=matched`、`recompute=matched 2/2`、坐标金额 `360713.50 / 348958.00`；发布三件套，staging 三件保留 |

仓内发布三件套 `samples/r2-labor/M-2026-LAB-001.{matter,decision,verify}.json`
必须能被上述链路重跑到**逐字节一致**（`tests/test_r2_labor_slice.py::
test_checked_in_sample_artifacts_are_reproducible`）。

## 7. 边界与未解问题

- **只接 severance**：`overtime` / `annual_leave` / `double_wage` 需要各自的事实组与
  记录映射，留后续批次；本批 `modules=["severance"]` 由适配器固定。
- **pending 地区**：广东（440000）/江苏（320000）参数包仍是 `status=pending`，
  可以写进 matter 身份（`pack_sha256` 在 manifest 里登记），但所有计算命令被器官
  status 门控拦截（聚合 2），不出金额、不发布。
- **不做“最新年/默认地区”**：坐标年度/地区未登记 → 2/3；不存在自动补默认值的分支。
- **条文库门**：labor 决定必须显式给 `--basis`，且必须覆盖 `LCL-40`（N+1 口径）
  与 `LCL-47`（差异依据）；缺其一 → 2。条文库版本必须等于规则包快照 `2026-10-13`。
- **第二复核**：R2.2a 本身不宣称非作者复核；R2.2b 已交付人读复核手册
  [`docs/r2-clauseproof-review-manual.md`](r2-clauseproof-review-manual.md)
  与只读核对工具，实际复核由非作者审计执行并签署（作者不自签）。
- **非法律意见**：样例为合成契约示例，不构成法律意见，也不替代仲裁/裁判。