# 架构（R3.2 原地重写）

## 目录与依赖方向

```
src/clauseproof/
  __init__.py     版本号与包导出
  cli.py          argparse + 调度（≤400 行，无业务计算/格式解析）
  core/           账本模型、条文库、退出码、注册表机制（不 import 器官）
  io/             JSON 读入、stdin、输出呈现（唯一打印/序列化边界）
  packs/          16 个器官子包 + registry.py（唯一显式声明）+ service.py（check 调度）
  r2/             matter/decision/verify 工作流（能力保留，接口未变）
data/             顶层知识数据（字节冻结）
```

依赖单向：`cli → packs/service · r2 → core · io`；`core` 不 import 任何器官；器官之间互不 import；器官不做 IO/打印/环境变量/时钟读取。

## 唯一注册表

`packs/registry.py` 用**固定 16 项 slug 元组**集中声明器官；没有 pkgutil 扫描、没有 entry-points 发现、没有器官导入时自注册。目录名带连字符（数据路径冻结，不可改名），因此只能用 `importlib.import_module` 按字符串导入，但"导入哪些"由该文件唯一决定。新增/退役器官只改这一处；`clauseproof list` 与测试共同锁定数量为 16。`core/registry.py` 只提供 `Pack` 类型与注册表读写机制。

## 保留面与理由

* `src/medreview/`：不是历史空壳，仍是 5 个活命令（`check/scan/rules/bench/selftest`），CI 与约 600 条测试直接覆盖，能力未退场。去向登记见 `docs/migration.md`。
* `docs/SKILL.md`：机器可解析契约块被 6+ 条测试双向校验，从根目录移入 `docs/` 消除根目录过程文件；内容未改。
* `docs/r2-*.md`、`docs/schemas/*.json`、`docs/r2-clauseproof-expected-values.json`：R2 契约 / schema / 期望值，被运行时 schema 加载与测试直接读取，保留。
* `docs/<器官>.md`：16 个器官的用户使用文档，能力说明的对外面，保留。
* `plan/` 及 `HANDOFF-* / RELEASE-* / DIST-sha256-* / R2-*-审计*`：开发过程留档，已复制到 ops `_workspace/r3-archive/clauseproof/`，产品仓不再保留。

## 数据边界

`data/*.json` 与 `src/clauseproof/packs/*/data/*.json` 共 147 个文件逐字节冻结；重写只改代码组织，不移动、不改写、不重新生成。逐文件 sha256 对撞见 G7 回执。
