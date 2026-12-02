# 产物契约

## 退出码（不变）

| 码 | 含义 |
|---|---|
| 0 | 完成（无阻断） |
| 1 | 阻断 / 交付不通过 |
| 2 | 输入不合法（文件缺失、JSON 解析失败、必填字段缺） |
| 3 | 契约违约（无锚点下判定、条文库自相矛盾、器官不存在） |

## `check` 账本（字段与顺序不变）

`Report.as_dict()` → `product, organ, organ_version, subject, summary, records`；
每条 `records[]` → `id, rule_id, verdict, message, basis_ref, evidence`。
`verdict ∈ {pass, fail, not_applicable}`；`pass/fail` 必须有 `basis_ref`，`not_applicable` 允许为空。
文本行格式：`[verdict] rule_id — message :: path (version)`，末行 `合计 N 条，阻断 M 条（pass=a fail=b na=c）`。

## `list`

文本为 `%-28s %-10s %s`（slug / version / summary），`--json` 输出 `[{slug,version,summary,input_fields}, ...]`，按 slug 字典序，16 项。

## R2 三件套

`matter init` 写 `.staging/<matter_id>.matter.json`；`decision assemble` 写 `.staging/<matter_id>.decision.json`；`decision verify` 独立重跑后写 `.staging/<matter_id>.verify.json`，全部 `matched` 才原子发布最终三件套。CLI 摘要字段见 `io/render.py`，与旧版逐字一致。

黄金对撞（数值 / 判定 / 条数 / 退出码不变，结构未改，故无需结构迁移）：

* `check income-tax`：3390.10 / 32610.90，11370.10 / 11580.10 / −210.00，`tax.bonus.trap=not_applicable`，rc 0。
* `check labor-entitlement`：4 pass，severance 79029.17 / 6.5 年，overtime 2096.26，rc 0。
* income-tax 主链：`outcome=matched / records=32/32 / 11880.00 / 9480.00`，rc 0。
* labor 主链：`2/2 / 360713.50 / 348958.00 / −11755.50`，`matter.content_sha256=8004fe62…`，rc 0。

## 旧 `medreview` 产物

`check / scan / rules / bench / selftest` 的 JSON/Markdown 字段、章节顺序、退出码完全保留；契约块在 `docs/SKILL.md`，由 `tests/test_skill_contract.py` 双向校验。
