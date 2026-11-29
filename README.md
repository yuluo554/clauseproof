# clauseproof — 医疗广告合规预审体检

[![CI](https://github.com/yuluo554/10-16-2-medical-ad-review-skill/actions/workflows/ci.yml/badge.svg)](https://github.com/yuluo554/10-16-2-medical-ad-review-skill/actions/workflows/ci.yml)

**状态**：✅ **v0.1.2 已发布**（[Release](https://github.com/yuluo554/10-16-2-medical-ad-review-skill/releases/tag/v0.1.2) · **修**脱敏审计「仓库主人名被误判成姊妹目录名」的误报（工作区里放着 profile 仓时本机必红、CI 与中立解压树不红）· 脱敏审计 + 干净环境验证 + CI 三矩阵全绿后发布）

> **R2 产品层（2026-11-29 · R2.1b）**
> - 产品方向：**同一份事实，按事项发生时点与地区选对规则，并说明“误用另一版会差在哪”**。
> - **当前已实现记录级 `clauseproof list` / `clauseproof check`，以及 R2.1 的四命令 `matter init` / `matter decide` / `decision assemble` / `decision verify`**。前三命令只写 `.staging/`；`decision verify` 从事实卡独立重跑，核对记录、对照差与适用性，全部 `matched` 才原子发布最终三件套，失败不发布、不覆盖旧最终文件。
> - 运行时边界：只支持 `income-tax`、`region=CN`、年度 2019–2026 与六条具名事实；不改既有 `list`/`check` 语义。
> - 产品层入口：[`docs/clauseproof.md`](docs/clauseproof.md)；契约：[`docs/r2-clauseproof-contract.md`](docs/r2-clauseproof-contract.md)；样本门：[`docs/r2-case-gate.md`](docs/r2-case-gate.md)；器官边界：[`docs/r2-organ-boundaries.md`](docs/r2-organ-boundaries.md)。
> - 实测：`income-tax` 同一事实在 2022/2023 两个已核对坐标上年税额分别为 11880.00 / 9480.00，差 **2400.00** 元；`decision verify` 独立重跑 32/32 records 一致；详见样本门。
> - 不发布 `accepted` / `final` 判定书（发布后 `status` 仍为 `staged`）；仓内样例为合成契约示例，不是法律意见、不是真实案件。

> **身份（2026-11-25 起，轨AD D）**
> - 仓库名 / 产品名 / 主 CLI：**`clauseproof`**
> - **发行包名：`clauseproof`**（原 `medreview`；PyPI 旧名实测 404、未发布，改名无迁移包袱；GitHub Release 是 v0.1.2 源码 zip）
> - **旧 CLI `medreview` 已于 2026-11-25 退役**（`[project.scripts]` 只剩 `clauseproof`）；旧包 `src/medreview` 仍可用模块方式 `python -m medreview.cli …` 运行
> - `[project] version = "0.0.0"` 是**打包元数据占位**：运行时版本由 `references/manifest.json` 派生（K8 口径），本仓未发 PyPI
> - 本 README 下文的 `medreview …` 示例是**旧包历史示例**，已改为 `python -m medreview.cli …` 模块方式；新入口 `clauseproof` 提供 `list` / `check` 与 R2.1 的 `matter init` / `matter decide` / `decision assemble` / `decision verify`，不迁旧子命令

---

## 这是什么

医疗、医美、药品、医疗器械、保健食品属法定"发布前须经审查"的广告品类。违规发布的代价是罚款、停业整顿乃至吊销执照——对医疗机构、医美机构、代运营公司与 MCN 法务而言，**发布前自查是刚需**。

`medreview` 是一个**发布前辅助自查工具**（不是法律意见）：判断一段推广内容是否构成医疗/药品/器械/保健食品广告，对照禁止性规定逐条做**确定性清单核验**，输出 `BLOCK / WARN / OK` 分级报告，每条结论附条款号锚点与法条原文引用。

**所有判定规则来自冻结的一手法条文本**（禁止情形清单、可发布内容白名单、须审查品类判定）；引擎零 LLM 调用、零第三方依赖、零网络访问。

## 核心特性

| 特性 | 说明 |
|---|---|
| 确定性规则引擎 | 分级结论 100% 由规则产出，可复现、可离线跑 |
| 条款级溯源 | 每条命中含条款号锚点 + 法条原文逐字引用 + 文案命中片段 |
| 四态结论 | `BLOCK` / `WARN` / `OK` / **`NOT_ASSESSED`**（"没检查过"≠"合规"） |
| 待补材料清单 | 判定需外部材料时显式列出缺什么，**绝不静默判合规** |
| 锚点硬门 | 引文核不到原文的规则**拒绝加载**，进"未启用清单"显式报出 |
| **导出前溯源断言** | 每条命中四要素（条款锚点／法条原文／文案证据／规则 id）**导出前常驻校验**：引文必须逐字在快照、证据必须逐字在文案，不满足即**拒绝出件**（不留"半溯源"报告） |
| 分级报告双轨 | 人读 Markdown（单件/批量）与机读 JSON **共用同一渲染源**——"两格式一致"是**结构性质**；报告**必备 8 章节**缺一即断言失败 |
| 报告层零判定 | 报告层不 import 引擎模块、不做算术、不内联政策数值——三条 **AST 静态门禁**可核验（含阳性/阴性对照） |
| 批量审查 | `scan` 逐件出全报告、逐件失败隔离（一个坏件不拖垮整批）；空目录不产出"跑过了"的空报告 |
| 纯本地 | 引擎源码零网络导入（AST 静态门禁可核验），文案不外发 |

## 下载即用（不装环境，先看发布物）

[Releases 页](https://github.com/yuluo554/10-16-2-medical-ad-review-skill/releases/tag/v0.1.2) 提供**确定性源码 zip**（`ZIP_STORED` + 条目排序 + 固定时间戳，同 tag 两次重建逐字节一致；sha256 台账见 [`plan/DIST-sha256-v0.1.2.txt`](plan/DIST-sha256-v0.1.2.txt)，复算命令在台账头部）。

```bash
# 下载附件后校验（可选，发布链路已做过"真下载 → sha256 对账 → 中立目录自检"）
python tools/make_release.py --verify <下载的.zip> --rev v0.1.2
```

## 安装

```bash
python -m venv .venv
# Windows: .venv\Scripts\activate    POSIX: source .venv/bin/activate
python -m pip install -U pip
python -m pip install -e ".[dev]"
```

> 注意：Windows 上请用 `python -m pip`（`py -m pip` 会绕过 venv 装进系统 Python）。

## 快速开始

```bash
# 审查单条文案（人读 Markdown 报告）
python -m medreview.cli check --text "XX医疗美容门诊部（虚构）双眼皮手术，保证治愈，无效退款。"

# 机读 JSON 报告（含规则来源 URL，供核证）
python -m medreview.cli check --format json --text "本品保健食品可有效降血糖、降血压。"

# 补材料后重跑（报告"待补材料清单"节索要的材料，用它回传；只记摘要不落路径）
python -m medreview.cli check --text "XX医疗美容门诊部（虚构）双眼皮手术。" --proof yes --proof-file ./审查证明.pdf

# 批量审查一个目录下的全部 .txt 文案（逐件出全 8 章节；失败件单列，不中断整批）
python -m medreview.cli scan --dir ./samples --format markdown --out report.md   # 人读
python -m medreview.cli scan --dir ./samples --format json     --out report.json # 机读

# 列出规则包全部条目与锚点（含未启用清单）
python -m medreview.cli rules

# 跑内置基准套件（四套件；退出码 0 达标 / 1 未达标 / 2 用法错误 / 3 真值库不可用）
python -m medreview.cli bench

# 内建自检（门禁阳性对照 + 装配完整性）
python -m medreview.cli selftest
```

**退出码语义**（已锁进测试，是契约不是巧合）：

| 码 | 含义 |
|---|---|
| `0` | 完成且未命中（`OK` / `NOT_ASSESSED`） |
| `1` | **检出命中**（`BLOCK` / `WARN`）——"查出了问题"的既定语义，**不是故障** |
| `2` | 输入/用法错误 |
| `3` | 规则包或**基准真值库**不可用（数据不可用——不是"跑了没过"，后者是 `1`） |

## 条文判定器官（`clauseproof` 入口）

同仓并存的第二个入口 `clauseproof` 是**条文判定引擎**：条文库（按版本登记）+ 器官（规则包）
+ 判定账本。器官只声明「输入字段 → 条件/阈值 → 条款锚点 → 判定」，**不带**自己的 CLI、
配置框架与输出排版。

| slug | 来源 | 状态 |
|---|---|---|
| `labeling-claims` | target-map ① 行 | ✅ 已迁入（27 条生效 / 7 条待核对；判据 1/3 见器官文档 §6.1） |
| `checkup-ranges` | target-map ① 行 | ✅ 已迁入（19 条区间条目全部待核对 → 无自印区间即拒判；退出码语义差见器官文档 §3.3/§5） |
| `petfood-label` | target-map ① 行 | ✅ 已迁入（43 条生效 / 2 条待核对；干物质基准换算 + 适用域画像） |
| `cost-card` | target-map ① 行 | ✅ 已迁入（10 条净料率 + 目标毛利率 + 波动阈值，全部 verified；依据 = **参数包条目**，不冒充法规文号；判据见器官文档 §5/§6） |
| `lease-terms` | target-map ① 行 | ✅ 已迁入（京/沪 + 民法典 21 条规则；五态判定 + 法条原文锚点 + 义务分栏；见器官文档 §5/§6） |
| `policy-intake` | target-map ① 行 | ✅ 已迁入（数据契约 8 条：schema / 日期真实性 / 文号三态 / 部门最长优先 / 双键去重；见器官文档 §5/§6） |
| `extreme-terms` | target-map ① 行 | ✅ 已迁入（133 条词表 + 前缀树扫描 + 广告法/医疗广告办法原文锚点；词表为非官方整理快照，见器官文档 §5） |
| `bid-conformity` | target-map ① 行 | ✅ 已迁入（21 条 CHK-*：资格/星号/算术/保证金/时间/否决/低价；依据=已核对法规条文块或招标条款；退出码语义差见器官文档 §5） |
| `expense-ledger` | target-map ① 行 | ✅ 已迁入（多平台账单真实支出对账：行三态 + 商户归一化 + 跨平台去重 + 语义识别 + 订阅识别；依据=规则包参数条目，经验默认非官方；见器官文档 §5/§6） |
| `ebike-limits` | target-map ① 行 | ✅ 已迁入（电动自行车三维限值判定：整车/电池/充电器 × GB 17761-2024 等三册；四态判定 + status 门控 + 条款锚点；规则包逐字节随包；见器官文档 §5/§6） |
| `food-label` | target-map ① 行 | ✅ 已迁入（预包装**人**食品标签双标尺：GB 7718-2011 现行 / 2025 过渡期 47 条规则 + 数值复算；与 `petfood-label` 零共享规则；退出码语义差见器官文档 §5） |
| `ghg-ledger` | target-map ① 行 | ✅ 已迁入（组织温室气体排放核算：GB/T 32150 双标尺 × 年度 × 行业三维门控 + 逐源核算 + 质量校核 + 配额试算；规则包 40 册逐字节随包；见器官文档 §5/§6） |
| `income-tax` | target-map ① 行 | ✅ 已迁入（个人所得税联动判定：八个年度规则包 + status 门控 + 累计预扣 + 年度汇算 + 社保联动 + 七项扣除 + 年终奖择优；规则包逐字节随包；见器官文档 §5/§6） |
| `invoice-ledger` | target-map ① 行 | ✅ 已迁入（电子发票台账判定：精确/联合键/模糊重复 + 连号拆分 + 票面算术 + 大写金额 + 时间逻辑；三级语义 + 法规条款锚点；与 `expense-ledger` 零复用；退出码语义差见器官文档 §5） |
| `labor-entitlement` | target-map ① 行 | ✅ 已迁入（劳动用工权益：经济补偿/赔偿金 + 加班费 + 未休年休假 + 二倍工资；地区×年度参数包 + status 门控 + 法条锚点；与 `income-tax` 零复用；见器官文档 §5/§6） |
| `occupational-surveillance` | target-map ① 行 | ✅ 已迁入（职业健康监护：GBZ 188—2025/2014 双版本 × 82/97 因素矩阵 + 覆盖度四态 + 周期判定 + 版本对照；第 8–9 章 15 因素明细 pending 如实登记；见器官文档 §5/§6） |
| `patent-annuity` | target-map ① 行 | ✅ 已迁入（专利年费：4 类型双闭阶梯 + 滞纳金自然月/上限 + 费减资格与多政策择一 + 组合排期；规则包逐字节随包；见器官文档 §5/§6） |
| `picrecall` | target-map ① 行 | ✅ 已迁入（截图相似分组：pHash 汉明距离单链聚类 + 分辨率/大小/mtime 保留建议 + 只读纪律（AST 守门）；数据契约锚点；见器官文档 §5/§6） |
| `pipl-audit` | target-map ① 行 | ✅ 已迁入（个人信息保护合规审计：4 门槛义务分栏 + 26 检查项四态 + 汇总语义（未评估不冒充合规）+ status 门控 + 规则包坐标；示例包标注合成；见器官文档 §5/§6） |
| `two-tickets` | target-map ① 行 | ✅ 已迁入（电力两票核查：7 票种 × 7 类 check_type + 三级结论 + 依据闸（30/39 待核对降级待人工确认，如实登记）+ 复核锚；票面解析留输入层；见器官文档 §5/§6） |
| `policy-review` | target-map ① 行 | ✅ 已迁入（隐私政策文本审查：条款切分 + 十类模式 + 否定/中和抑制 + 165 条法条锚点 + 三级分级（缺硬锚点不得高）；纯本地零网络；见器官文档 §5/§6） |
| `safety-fee` | target-map ① 行 | ✅ 已迁入（安全生产费用：双版本年度锚定 + 四类计提机制（超额累退逐段量化）+ 依据选择 + 支出四态 + 使用进度 + 双版本对照；2012 进度门槛 pending 如实拦截；见器官文档 §5/§6） |

**R2.1 主链路（4 命令；verify 匹配才发布最终三件套）**

```bash
# 1) 草稿 → staging matter
clauseproof matter init \
  --request samples/r2-contract/matter.example.json --out .r2-out

# 2) 主/对照坐标各跑一次 income-tax；只输出摘要，不写文件
clauseproof matter decide \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json --out .r2-out

# 3) 组装 contract decision → staging
clauseproof decision assemble \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json --out .r2-out

# 4) 从事实卡独立重跑；matched 才发布最终三件套
clauseproof decision verify \
  --matter .r2-out/.staging/M-2022-IT-001.matter.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json --out .r2-out
```

R2.1 边界：只支持 `income-tax` / `region=CN` / 2019–2026 / 六条具名事实；
前三命令只写 `.staging/`；`decision verify` 先写 staging verify，独立重跑
核对记录、对照差（`differences`）与适用性（`applicability`）全部 matched
才原子发布 `<matter_id>.matter.json` / `.decision.json` / `.verify.json`（与 staging
逐字节一致）；任何实质差异（mismatched）/ blocked / contract_violation
不发布、不覆盖旧最终文件。
发布后 `decision.status` 仍为 `staged`，不出现 `accepted`/`final`。
详见 [`docs/clauseproof.md`](docs/clauseproof.md)。

```bash
# 列出已注册的器官（slug / 版本 / 摘要）
clauseproof list

# AI 生成合成内容标识判定（GB 45438-2025 + 《标识办法》）
clauseproof check labeling-claims \
  --input samples/labeling-claims/card-text-basic.json \
  --basis src/clauseproof/packs/labeling-claims/data/clauses.json
clauseproof check labeling-claims \
  --input samples/labeling-claims/card-image-metadata-stripped.json \
  --basis src/clauseproof/packs/labeling-claims/data/clauses.json --json

# 体检指标区间判定（报告自印区间优先；内置区间须已核对）
clauseproof check checkup-ranges \
  --input samples/checkup-ranges/measurement-high-alt.json \
  --basis src/clauseproof/packs/checkup-ranges/data/clauses.json
clauseproof check checkup-ranges \
  --input samples/checkup-ranges/measurement-normal-tc.json \
  --basis src/clauseproof/packs/checkup-ranges/data/clauses.json --json

# 宠物食品标签合规判定（GB/T 31216/31217 + 公告20号标签规定）
clauseproof check petfood-label \
  --input samples/petfood-label/card-ok.json \
  --basis src/clauseproof/packs/petfood-label/data/clauses.json
clauseproof check petfood-label \
  --input samples/petfood-label/card-missing.json \
  --basis src/clauseproof/packs/petfood-label/data/clauses.json --json

# 菜品成本卡判定（进货行三态 + 净料换算 + 毛利率定价 + 波动预警；依据 = 参数包条目）
clauseproof check cost-card \
  --input samples/cost-card/ledger-demo.json \
  --basis src/clauseproof/packs/cost-card/data/clauses.json
clauseproof check cost-card \
  --input samples/cost-card/ledger-clean.json \
  --basis src/clauseproof/packs/cost-card/data/clauses.json --json
clauseproof check cost-card \
  --input samples/cost-card/ledger-demo-alert.json \
  --basis src/clauseproof/packs/cost-card/data/clauses.json

# 多平台账单真实支出对账（行三态 + 归一化 + 跨平台去重 + 语义 + 订阅；依据 = 规则包参数条目）
clauseproof check expense-ledger \
  --input samples/expense-ledger/ledger-readme.json \
  --basis src/clauseproof/packs/expense-ledger/data/clauses.json
clauseproof check expense-ledger \
  --input samples/expense-ledger/ledger-clean.json \
  --basis src/clauseproof/packs/expense-ledger/data/clauses.json --json

# 电动自行车三维限值判定（整车/电池/充电器 × GB 强制标准；未提供不判符合）
clauseproof check ebike-limits \
  --input samples/ebike-limits/profile-readme.json \
  --basis src/clauseproof/packs/ebike-limits/data/clauses.json
clauseproof check ebike-limits \
  --input samples/ebike-limits/profile-violation.json \
  --basis src/clauseproof/packs/ebike-limits/data/clauses.json --json

# 预包装人食品标签双标尺判定（GB 7718-2011 现行 / 2025 过渡期）
clauseproof check food-label \
  --input samples/food-label/label-sample.json \
  --basis src/clauseproof/packs/food-label/data/clauses.json
clauseproof check food-label \
  --input samples/food-label/label-clean.json \
  --basis src/clauseproof/packs/food-label/data/clauses.json --json

# 组织温室气体排放核算（GB/T 32150 双标尺 × 年度 × 行业；门控拦截 / 混算拦截）
clauseproof check ghg-ledger \
  --input samples/ghg-ledger/profile-power-2024.json \
  --basis src/clauseproof/packs/ghg-ledger/data/clauses.json
clauseproof check ghg-ledger \
  --input samples/ghg-ledger/profile-power-2026.json \
  --basis src/clauseproof/packs/ghg-ledger/data/clauses.json

# 个人所得税联动判定（年度规则包 + 累计预扣 + 汇算 + 年终奖择优；年度在 subject.year）
clauseproof check income-tax \
  --input samples/income-tax/readme-example.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json
clauseproof check income-tax \
  --input samples/income-tax/claims-reject.json \
  --basis src/clauseproof/packs/income-tax/data/clauses.json --json

# 电子发票台账判定（八规则 + 三级语义；时间基准显式输入，器官不读时钟）
clauseproof check invoice-ledger \
  --input samples/invoice-ledger/ledger-readme.json \
  --basis src/clauseproof/packs/invoice-ledger/data/clauses.json
clauseproof check invoice-ledger \
  --input samples/invoice-ledger/ledger-clean.json \
  --basis src/clauseproof/packs/invoice-ledger/data/clauses.json --json

# 劳动用工权益判定（经济补偿/赔偿金 + 加班费 + 年休假 + 二倍工资；地区×年度门控）
clauseproof check labor-entitlement \
  --input samples/labor-entitlement/case-readme.json \
  --basis src/clauseproof/packs/labor-entitlement/data/clauses.json
clauseproof check labor-entitlement \
  --input samples/labor-entitlement/case-pending.json \
  --basis src/clauseproof/packs/labor-entitlement/data/clauses.json

# 职业健康监护（GBZ 188—2025/2014 双版本；岗位应检 / 档案覆盖度 / 版本对照）
clauseproof check occupational-surveillance \
  --input samples/occupational-surveillance/position-benzene.json \
  --basis src/clauseproof/packs/occupational-surveillance/data/clauses.json
clauseproof check occupational-surveillance \
  --input samples/occupational-surveillance/record-partial.json \
  --basis src/clauseproof/packs/occupational-surveillance/data/clauses.json

# 专利年费与费减（4 类型双闭阶梯 + 滞纳金 + 费减择一 + 组合排期）
clauseproof check patent-annuity \
  --input samples/patent-annuity/annuity.json \
  --basis src/clauseproof/packs/patent-annuity/data/clauses.json
clauseproof check patent-annuity \
  --input samples/patent-annuity/reduction.json \
  --basis src/clauseproof/packs/patent-annuity/data/clauses.json

# 截图相似分组与保留建议（只读；pHash 指纹入参）
clauseproof check picrecall \
  --input samples/picrecall/dedupe-dupes.json \
  --basis src/clauseproof/packs/picrecall/data/clauses.json
clauseproof check picrecall \
  --input samples/picrecall/dedupe-clean.json \
  --basis src/clauseproof/packs/picrecall/data/clauses.json

# 个人信息保护合规审计（审计义务门槛 + 27 项审查要点四态 + 汇总）
clauseproof check pipl-audit \
  --input samples/pipl-audit/card-allpass.json \
  --basis src/clauseproof/packs/pipl-audit/data/clauses.json
clauseproof check pipl-audit \
  --input samples/pipl-audit/card-demo.json \
  --basis src/clauseproof/packs/pipl-audit/data/clauses.json

# 电力两票（工作票/操作票）核查（已解析票面参数卡入参）
clauseproof check two-tickets \
  --input samples/two-tickets/ticket-operating-readme.json \
  --basis src/clauseproof/packs/two-tickets/data/clauses.json
clauseproof check two-tickets \
  --input samples/two-tickets/ticket-signature-gap.json \
  --basis src/clauseproof/packs/two-tickets/data/clauses.json

# 隐私政策文本审查（用户侧：条款 → 十类模式 → 法条锚点 → 三级分级）
clauseproof check policy-review \
  --input samples/policy-review/policy-case-03.json \
  --basis src/clauseproof/packs/policy-review/data/clauses.json
clauseproof check policy-review \
  --input samples/policy-review/policy-clean.json \
  --basis src/clauseproof/packs/policy-review/data/clauses.json

# 安全生产费用提取与使用（计提 + 支出四态 + 使用进度 + 双版本对照）
clauseproof check safety-fee \
  --input samples/safety-fee/profile-coal.json \
  --basis src/clauseproof/packs/safety-fee/data/clauses.json
clauseproof check safety-fee \
  --input samples/safety-fee/profile-coal-ledger.json \
  --basis src/clauseproof/packs/safety-fee/data/clauses.json
```

器官的输入字段、规则映射、输出示例与判据留档见 [`docs/labeling-claims.md`](docs/labeling-claims.md)
（另二十一个器官见 [`docs/checkup-ranges.md`](docs/checkup-ranges.md)、
[`docs/petfood-label.md`](docs/petfood-label.md)、[`docs/cost-card.md`](docs/cost-card.md)、
[`docs/lease-terms.md`](docs/lease-terms.md)、[`docs/policy-intake.md`](docs/policy-intake.md)、
[`docs/extreme-terms.md`](docs/extreme-terms.md)、
[`docs/bid-conformity.md`](docs/bid-conformity.md)、
[`docs/expense-ledger.md`](docs/expense-ledger.md)、
[`docs/ebike-limits.md`](docs/ebike-limits.md)、
[`docs/food-label.md`](docs/food-label.md)、
[`docs/ghg-ledger.md`](docs/ghg-ledger.md) 与
[`docs/income-tax.md`](docs/income-tax.md) 与
[`docs/invoice-ledger.md`](docs/invoice-ledger.md) 与
[`docs/labor-entitlement.md`](docs/labor-entitlement.md) 与
[`docs/occupational-surveillance.md`](docs/occupational-surveillance.md) 与
[`docs/patent-annuity.md`](docs/patent-annuity.md) 与
[`docs/picrecall.md`](docs/picrecall.md) 与
[`docs/pipl-audit.md`](docs/pipl-audit.md) 与
[`docs/two-tickets.md`](docs/two-tickets.md) 与
[`docs/policy-review.md`](docs/policy-review.md) 与
[`docs/safety-fee.md`](docs/safety-fee.md)）。
判定账本口径（`pass` / `fail` / `not_applicable` + 条款锚点 `clause_id`+`path`+`version`）与
单器官退出码 0/1/2/3 见各器官文档；R2 产品层口径与聚合退出码见
[`docs/clauseproof.md`](docs/clauseproof.md)。

## 分级口径

| 结论 | 含义 |
|---|---|
| `BLOCK` | 命中确定性禁止情形（《医疗广告管理办法》§7 任一项、《广告法》§16/§18 任一款、《互联网广告管理办法》§8 变相发布等） |
| `WARN` | 命中白名单外但非明确禁止的表述、语境存疑待人工复核项、**或存在待补材料项** |
| `OK` | 有适用规则且全部通过 |
| `NOT_ASSESSED` | **未评估**：一条适用规则都没有（非涉医内容）。**绝不与 `OK` 合并** |

## 隐私与红线

- **纯本地**：引擎源码零网络导入（静态门禁可核验），不上传用户文案到任何外部服务；
- **不做法律意见**：输出仅为辅助自查参考，不替代广告审查机关的官方审查；
- **不做药品推荐**：不评价任何具体药品/器械/疗法的有效性，不生成推广内容；
- **合成数据**：基准样例一律使用虚构机构名（白名单见 `data/README.md`），不引用真实机构违规案例。

> **免责声明**：本工具输出为发布前辅助自查参考，**不构成法律意见，不替代官方审查**。判定依赖内置冻结规则包（基准日 2026-10-15），法规更新后须重新核对。发布前请以官方审查结论为准。

## 数据来源

首期规则来自以下一手官方全文（基准日 2026-10-15，实测可直连可解析）：

| 法规 | 涉及条款 |
|---|---|
| 《中华人民共和国广告法》 | §16、§18、§46 |
| 《互联网广告管理办法》 | §7、§8 |
| 《医疗广告管理办法》 | §6（白名单 **8 项**，实测勘误见下）、§7 |

> **实测勘误**：《医疗广告管理办法》§6 白名单官方原文为 **8 项**（题面写 7 项，含（八）联系电话）。
> 规则包按实测 8 项建，并作为可校验资产登记（`ruleset.json` 的 `whitelist_items` + 门禁断言"8 项且逐字在原文中"）。

来源 URL、抓取记录与 sha256 台账见 [`data/README.md`](data/README.md) 与 [`data/ledger.csv`](data/ledger.csv)。

合成样例一律使用虚构机构名，白名单见 [`data/fake_org_whitelist.txt`](data/fake_org_whitelist.txt)（基准断言校验样例机构名必须在名单内）。

## 项目结构

```
src/medreview/        引擎（规则加载/判定/分级/报告）
src/medreview/bench/  内置基准套件
src/medreview/references/  冻结规则包（生成物，禁手改）
tools/                生成器与开发期工具（不随包发给用户）
tests/                回归 + 门禁 + 变异验证
plan/                 计划文档与里程碑交接
data/knowledge/raw/   官方全文快照（-text 字节冻结）
```

## 开发

```bash
python -m pytest tests -q              # 全量测试
python tools/gen_ruleset.py --check    # 冻结规则包位级一致守门
python tools/gen_cases.py --check      # 冻结真值库位级一致守门
python tests/check_workflows.py        # CI workflow 结构守门
python tools/audit_repo.py             # 脱敏审计（五步扫描 + 提交元数据；DESENSITIZE_AUDIT_OK）
python tools/make_release.py --rev v0.1.0 --out dist.zip   # 确定性发布打包（ZIP_BUILD_OK）
```

## 发布链路（M6 留档摘要）

发布按 `plan/06-交付对标.md` §六 R1–R10 执行，全程留档见 [`plan/RELEASE-M6.md`](plan/RELEASE-M6.md)：
脱敏五步审计（命令+结论）、提交元数据邮箱检查、干净环境验证（新目录 clone + 全新 venv 按 README 逐条跑通）、
建仓首推 CI 三矩阵、确定性源码 zip（sha256 台账）、真下载复算与中立目录自检、发布后匿名复核。
仓库先 private 跑绿 CI，再切 public（发布顺序纪律）。

## 已知环境问题

- **底线 Python 3.10**：`requires-python >= 3.10`（dev extra 的 `pytest>=9.0.3` 要求 3.10+，见 PYSEC-2026-1845）；
  源码仍保持 3.8 语法面（`typing.List` 而非 `list[str]`），需要回落时只需改元数据；
- **Windows 用 `python -m pip`**：`py` 启动器会绕过 venv 装进系统 Python；
- **规则包是生成物**：请勿手改 `src/medreview/references/*.json`，改需求走 `tools/gen_ruleset.py` 整目录重生成；
- **规则包与基准真值库均随包**：`[tool.setuptools.package-data]` 同时携带冻结规则包
  （`references/*.json`）与基准真值库（`fixtures/*.json`）；wheel 安装态下 `rules` / `check` / `bench`
  三条通路均在**全新 venv** 实测可用。发布物本身仍是源码 zip（打包面 = git 跟踪面，见 [`plan/RELEASE-M6.md`](plan/RELEASE-M6.md)）。

## 许可

软件部分 MIT（见 [`LICENSE`](LICENSE)）。`data/knowledge/raw/` 下为法律法规官方公布文本，
仅作规则溯源与逐字核验之用（说明见 LICENSE 的 Data Notice 节）。

## 计划与里程碑

见 [`plan/00-README总览.md`](plan/00-README总览.md)（文档索引、决策记录、承诺-证据台账、里程碑状态）。
