# clauseproof R2.3a · 可选 9 器官评估表

> **状态：R2.3a（2026-11-30）评估记录。只评估，不改器官、不删器官、不宣布已验证。**
> 归档 6 已在同批退场（退场清单、逐项理由与执行记录见
> [`docs/r2-organ-boundaries.md`](r2-organ-boundaries.md) §4/§8），不在本表。
> 现行活跃面 = 核心 7 + 可选 9 = **16** 个器官。

## 1. 判据

R2 的产品亮点是「**同一份事实，按事项发生时点与地区选对规则，并说明误用另一版会差在哪**」。
因此「进主体」的必要条件只有一条：

> 能给出至少一组**同一事实卡、两个均已核对（`status=verified`）的坐标、可解释的结论或金额差**。

补充纪律：

- 「有规则条目」不等于「有对照场景」；条目多但无第二坐标的器官，记为**不进主体**；
- 一张事实卡只换坐标、不换事实；差异必须能定位到「哪条规则/哪个参数变了」；
- 本表的实测只证明**差异存在**，不等于差异已做成正式样本门（无 expected 台账、无第二复核人）。

## 2. 结论一览

| slug | 可用坐标维度 | 真实对照场景 | 是否进主体 | 缺什么 |
|---|---|---|---|---|
| `ebike-limits` | 版本（GB 17761-2018 / GB 17761-2024，按车型设计日期锚定） | **有**（§3.1 实测：60 kg 铅酸车 2018 判 `fail` / 2024 判 `pass`） | **候选进主体**（本批不接入） | 产品层无该域适配器；2018 册条目无条款号（`clause=null`）→ 对照时一侧锚点弱；需造正式样本门 + expected 台账 |
| `lease-terms` | 地区（全国 / 北京 / 上海） | **有**（§3.2 实测：同一卡改 `city`，北京 14 条 1 `fail` / 上海 11 条 0 `fail`） | **候选进主体**（本批不接入） | 现样例本身带北京文本；上海专属规则在该卡上全 `not_applicable`（卡非保障性租赁住房）→ 需另造能同时触发两城专属上限的中立事实卡 |
| `labeling-claims` | 无（GB 45438-2025 单版本 + 标识办法为互补文本） | 无 | **不进主体** | 缺 2025-09-01 之前的对照版本规则包（现有 25 + 9 条全为单版） |
| `petfood-label` | 无（GB/T 31216/31217-2014 + 公告 20 号附录 3 单版本） | 无 | **不进主体** | 缺同类标准的修订版/替代版已核对条目，无法构「同事实换版本」 |
| `extreme-terms` | 无（133 条词表非官方整理快照） | 无 | **不进主体** | 词表无版本坐标、非可核对规则资产；换快照不构成规则坐标 |
| `bid-conformity` | 无（21 条 CHK-* 依据具体招标条款，逐项目不同） | 无 | **不进主体** | 依据随项目走，没有跨项目可复用的第二坐标 |
| `pipl-audit` | 无（`ruleset-pipl-audit-2025` 单册 + 合成示例包） | 无 | **不进主体** | 示例包标 `synthetic`，不是真实第二坐标；缺年度/地区版本册 |
| `two-tickets` | 无（7 票种 × 7 类 `check_type`，规则包 content/form/time 为并集） | 无 | **不进主体** | 30/39 条目待核对已降级「待人工确认」；无时点/地区坐标 |
| `policy-review` | 无（十类模式 + 165 条法条锚点，纯文本审查） | 无 | **不进主体** | 判定面是文本特征，不随事项时点/地区换规则 |

## 3. 两个「有真实对照场景」的实测记录

### 3.1 `ebike-limits`：版本坐标（设计日期锚定）

规则包自带版本锚定窗口（`ebike:param:version-anchors`）：
`>= 2025-09-01 → GB 17761-2024`；`< 2025-09-01 → GB 17761-2018`。两册条目均为 `status=verified`
（2018 册标准状态 `abolished`，2024 册 `current`）。

- 事实卡：`samples/ebike-limits/profile-readme.json`，仅补 `params.vehicle_mass = 60 kg`
  （电池类型 `lead_acid`），其余字段不动；
- 只改 `model_design_date`：

| 坐标 | 生效规则册 | 记录数 | 结论 | 聚合码 |
|---|---|---:|---|---:|
| `2024-06-01` | GB 17761-2018（`vehicle_mass <= 55 kg`） | 8 | 2 `pass` / **1 `fail`**（`ebike.finding:GB17761-2018-vehicle_mass`）/ 5 `not_applicable` | **1** |
| `2025-10-01` | GB 17761-2024（`vehicle_mass <= 63 kg` 铅酸 / `<= 55 kg` 其他） | 16 | 7 `pass` / 0 `fail` / 9 `not_applicable` | **0** |

同一份事实、只换一个坐标，结论从「不符合（阻断）」翻成「符合」——这正是 R2 要交付的
「误用另一版会差在哪」。**未做成门**：无 expected 值台账、无第二复核人、产品层未接入该域。

复跑：

```bash
# 事实卡：把 samples/ebike-limits/profile-readme.json 复制到 %TEMP%，
# 加 "vehicle_mass": {"value": "60", "unit": "kg"}，分别写 model_design_date
clauseproof check ebike-limits --input <p-2018.json> \
  --basis src/clauseproof/packs/ebike-limits/data/clauses.json
clauseproof check ebike-limits --input <p-2024.json> \
  --basis src/clauseproof/packs/ebike-limits/data/clauses.json
```

### 3.2 `lease-terms`：地区坐标（北京 / 上海）

- 事实卡：`samples/lease-terms/card-demo-bj.json`，**只改 `city` 字段**，`fields` 与条款文本不动：

| 坐标 | 生效规则集 | 记录数 | 结论 | 聚合码 |
|---|---|---:|---|---:|
| `北京` | `bj-rental` + `bj-escrow` + 全国（民法典） | 14 | 10 `pass` / **1 `fail`**（`BJ-LODGING-REG-3WD@bj-rental:第十五条#2`：约定 5.00 工作日 > 规则上限 3 工作日）/ 3 `not_applicable` | **1** |
| `上海` | `sh-rental` + 全国（民法典） | 11 | 6 `pass` / 0 `fail` / 5 `not_applicable` | **0** |

差异可定位到规则 id：北京侧的「出租登记 3 工作日」义务在上海侧不存在；上海侧
`SH-AFFORDABLE-*`（保障性租赁住房专属）在本卡上 `not_applicable`。

**缺口（据实登记）**：这是「该城市有无此义务」的差异，还不是「同一义务、两城两套阈值」的差异；
要作为合格样本门，需再造一张能同时触发京沪专属上限（押金月数 / 租金预收月数）的中立事实卡。

## 4. 本批没有做什么

- ❌ 没有把这 9 个器官改注册、改分类或移出活跃面（9 个全部保留、器官/数据/测试不动）；
- ❌ 没有给任何器官加 R2 域适配器、没有把候选写进 `matter`/`decision` 主链路；
- ❌ 没有新增 expected 值台账，也没有把 §3 的实测写成「已验证」或「已复核」；
- ❌ 没有改 Stage 2 台账、历史审计、已裁决行或 waiver；
- ❌ 没有把两个「候选」当作已交付——它们仍是候选，需另派批做样本门与产品层接入。
