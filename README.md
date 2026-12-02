# clauseproof — 条文判定引擎

[![CI](https://github.com/yuluo554/clauseproof/actions/workflows/ci.yml/badge.svg)](https://github.com/yuluo554/clauseproof/actions/workflows/ci.yml)

把中文法规 / 国标条文与事实卡变成可复算判定 + 条款锚点；纯本地、零网络、零 LLM。

## 1. 30 秒上手（安装 / 快速开始）

```bash
pip install -e ".[dev]"
clauseproof list
clauseproof check income-tax --input samples/income-tax/readme-example.json --basis src/clauseproof/packs/income-tax/data/clauses.json
clauseproof check labor-entitlement --input samples/labor-entitlement/case-readme.json --basis src/clauseproof/packs/labor-entitlement/data/clauses.json
```

运行全量测试：`python -m pytest tests -q`。安装只需 Python ≥3.10 与标准库；`dev` extra 仅测试期使用。

## 2. 能力表（16 器官）

| 器官 | 用途 | 依据口径 |
|---|---|---|
| bid-conformity · lease-terms | 招投标符合性 / 租赁合同条款 | 法规条号 + 自设条款锚点 |
| ebike-limits · food-label | 电动自行车限值 / 预包装食品标签 | 国标双版本 + 状态门控 |
| extreme-terms · labeling-claims | 极限用语 / AI 生成内容标识 | 词表 + 法条锚点 |
| ghg-ledger · safety-fee | 温室气体核算 / 安全生产费用 | 规则包 × 年度 × 行业 |
| income-tax · labor-entitlement | 个税联动 / 劳动用工权益 | 年度规则包、地区参数包 |
| patent-annuity · occupational-surveillance | 专利年费 / 职业健康监护 | 费减政策、GBZ 双版本矩阵 |
| petfood-label · pipl-audit | 宠物食品标签 / 个人信息保护审计 | 公告条款 + 检查单四态 |
| policy-review · two-tickets | 隐私政策风险 / 电力两票 | 法条映射 + 依据闸 |

R2 事项链：`matter init` → `matter decide` → `decision assemble` → `decision verify`（前三者只写 `.staging/`，verify 全 matched 才原子发布三件套）。

## 3. 命令参考（旧 → 新）

| 旧命令 / 入口 | 新命令 / 去向 | 说明 |
|---|---|---|
| `clauseproof list` | `clauseproof list [--json]` | 不变，16 个固定注册器官 |
| `clauseproof check <slug>` | 不变，参数 `--input/--basis/--json` | 判定与退出码 0/1/2/3 不变 |
| `clauseproof matter init\|decide` | 不变 | 事项事实卡 / 双坐标判定 |
| `clauseproof decision assemble\|verify` | 不变 | 组装 / 独立重跑发布 |
| `medreview`（console script） | 已退役；仅有 `clauseproof` 入口 | 证据见 `docs/migration.md` |
| `python -m medreview.cli check` | 保留原入口（未退场） | 医疗文案单条审查，产物/退出码不变 |
| `python -m medreview.cli scan` | 保留原入口 | 目录批量审查 |
| `python -m medreview.cli rules` | 保留原入口 | 规则清单 |
| `python -m medreview.cli bench` | 保留原入口 | 冻结真值基准 |
| `python -m medreview.cli selftest` | 保留原入口 | 自检门 |

完整映射、结构差异与证据：`docs/migration.md`。架构 / 契约 / 边界见 `docs/architecture.md`、`docs/contracts.md`、`docs/boundaries.md`。

## 4. 产物示例

```json
{
  "product": "clauseproof",
  "organ": "labor-entitlement",
  "organ_version": "2026-10-13",
  "subject": "case-readme.json",
  "summary": {"blocking": 0, "total": 4, "verdicts": {"pass": 4, "fail": 0, "not_applicable": 0}},
  "records": [{"rule_id": "labor.severance", "verdict": "pass", "message": "口径 N，6.5 年，79029.17 元"}]
}
```

## 5. 边界与不宣称（免责 / 隐私）

- 不替代专家论证或法律意见，不提供药品推荐；结论为发布前辅助自查。
- 不宣称规范原文已核对：锚点来自随包条文库，现行有效性由使用者自行确认。
- 不宣称通过安全审计（Mimosa 扫描仍为 `scanner_enobufs`）。
- 隐私：文案只在本地处理，不上传；`pipl-audit` 仅做规则判定，不宣称合规结论。
- 147 个规则 / 参数 JSON 逐文件 sha256 冻结；改数据不属本产品范围。

## 6. 许可

MIT — 见 [LICENSE](LICENSE)。
