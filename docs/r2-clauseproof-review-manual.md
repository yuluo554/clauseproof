# R2.2b · clauseproof 人读复核手册（第二复核人）

> **状态**：R2.2b 交付物。本文是**给没有参与 R2.1 / R2.2a / R2.2b 实现的第二复核人**
> 的执行手册；配套只读核对工具 [`tools/review_decision.py`](../tools/review_decision.py)
> 与独立期望表 [`docs/r2-clauseproof-expected-values.json`](r2-clauseproof-expected-values.json)。
>
> **手册完成 ≠ 复核通过。** 本手册只规定“怎么查、查到什么算 PASS/FAIL”；
> 真正的复核必须由**非作者**逐项实际执行并签署。作者不得自签“复核完成/通过”，
> 也不得把本文的存在当作结论。
>
> 复核对象是 R2 链路：`matter init → matter decide → decision assemble → decision verify`
> 的 labor-entitlement（上海 310000 / 北京 110000，2026）与 income-tax（2022/2023）
> 两个切片。样例是**合成契约示例**（`provenance.synthetic=true`），
> 不是真实案件，不构成法律或税务意见，不替代官方审查/申报。

---

## 0. 角色、前置与纪律

### 0.1 谁可以复核

复核人必须**没有参与**本产品 R2.1、R2.2a、R2.2b 的实现（包括代码、测试、样例、
文档、期望表的编写）。同一人不得既当作者又当第二复核人。

复核开始时在签字记录里写明：

| 字段 | 复核人填写 |
|---|---|
| 姓名/工号（或审计会话 ID） | |
| 复核日期 | |
| 产品仓 | 本文档所在仓（clone 路径由复核人填写；上游 `github.com/yuluo554/clauseproof`） |
| 分支 | `main` |
| 被复核 HEAD（完整 40 位 sha） | |
| 被复核 CI run id / URL | |
| 本地解释器 / 依赖安装方式 | |
| 是否为本产品任一 R2 批次作者（必须为“否”） | |

### 0.2 复核期间不得做的事

1. **不得改代码/样例/schema/CI**：`src/**`、`samples/**`、`docs/schemas/**`、
   `.github/**` 一律只读。复核只允许在**仓外临时目录**写中间产物。
2. **负控只在仓外临时目录做**（例如 `mktemp -d` 或 `%TEMP%` 下的目录）；
   所有变异 draft/decision/basis 都写在那里，**不得写回产品仓**。
3. **失败样本不得写回产品仓**：任何 rc≠0 的产物只留在临时目录，复核结束可整体删除。
4. 复核人**不得**用 `git add` / `git commit` / `git push` 修改产品仓；
   复核结论只写进审计记录/签字表，不写进仓内文件。
5. 本手册的命令会调用 `clauseproof` 写 `.staging/`；**只允许写到 `--out` 指定的
   仓外临时目录**。工具 `tools/review_decision.py` 是纯只读，不写任何文件。

### 0.3 判定口径

- 每条检查只有 **PASS / FAIL** 两态；任一 FAIL 即整项 FAIL，必须记录证据。
- 不以“看起来对”代替实测：所有哈希、金额、rc、`first_divergence` 必须来自本次运行。
- 工具只做对账，**不判断规则/数值正确性**；数值正确性由 `decision verify`
  的独立重跑负责，规则正确性由人工复核负责（见 §8 的 `not_checks`）。
- 复核边界见 §9.3：只覆盖 labor `severance` 切片；pending 地区不出金额；
  合成样例不是法律意见。

---

## 1. 环境与基线

### 1.1 仓库与工作树

```bash
git clone https://github.com/yuluo554/clauseproof.git
cd clauseproof
git checkout main
git rev-parse --abbrev-ref HEAD          # 期望：main
git rev-parse HEAD                       # 期望：被复核 HEAD（R2.2b 提交）
git rev-parse origin/main                # 期望：与 HEAD 相同
git status --porcelain                   # 期望：空输出（dirty=0）
```

`list=22`（器官清单仍是 22 个，本批未增删）：

```bash
python -c 'from clauseproof.cli import main; raise SystemExit(main(["list"]))' | wc -l
# 期望：22
```

### 1.2 测试基线

```bash
python -m venv .venv
# Windows: .venv\Scripts\activate    POSIX: source .venv/bin/activate
python -m pip install -e ".[dev]"
python -m pytest -q -m "not packaging"
```

| 时点 | 期望 |
|---|---|
| R2.2b **前**基线 `744e6e9` | **4892 passed**（本手册编写前实测；仅作历史基线） |
| R2.2b 被复核 HEAD | **4919 passed** = 既有 4892 + 本批新增 27；既有断言未删未弱化 |

复核时以被复核 HEAD 的实测数为准：必须**全绿**，且新增只允许来自
`tests/test_r2_review_manual.py`（27 项）。若总数不是 4919，或是既有测试变红，
立即 FAIL 并停止，不要“适配”数字。

### 1.3 CI（3 job）

```bash
gh run list --limit 5 --json databaseId,headSha,conclusion,url
gh run view <run-id> --json jobs
```

被复核 sha 的 run 必须 **3/3 success**：

| job | 期望 |
|---|---|
| `test (windows-latest, 3.12)` | success（4919 passed） |
| `test (ubuntu-latest, 3.12)` | success（4919 passed） |
| `workflow-lint` | success |

UI 路径：Actions → `CI` → 选被复核 sha 的 run → 三个 job 全绿。
任一 job 红/取消/卡住 → FAIL；不得用“旧 sha 的绿”代替。

### 1.4 行尾口径

`.gitattributes` 为 `text=auto eol=lf`。干净 checkout 落盘 LF；Windows 工作树
可能出现 CRLF。本手册对 `samples/r2-contract/matter.example.json` 同时给出
**CRLF/LF 两个原始哈希**；其余三件套是 `matter init` 生成的 LF 文件，只有一个口径。

---

## 2. 复现 labor 链路（上海/北京 2026）

### 2.1 命令

在仓根执行（使用仓外临时输出目录）：

```bash
export REPO="$(pwd)"
# Windows Git Bash：MSYS 的 /tmp 与原生 Python 看到的路径可能不同，用 cygpath -m 归一；
# Linux/macOS 上 cygpath 不存在，直接使用 mktemp 输出。
mktemp_dir() {
  local dir; dir="$(mktemp -d)"
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$dir"; else printf '%s' "$dir"; fi
}
export OUT="$(mktemp_dir)"
export LAB_BASIS="$REPO/src/clauseproof/packs/labor-entitlement/data/clauses.json"

clauseproof matter init --request samples/r2-labor/matter.labor.json --out "$OUT" --json
cd "$OUT"
clauseproof matter decide --matter .staging/M-2026-LAB-001.matter.json --basis "$LAB_BASIS" --out "$OUT" --json
clauseproof decision assemble --matter .staging/M-2026-LAB-001.matter.json --basis "$LAB_BASIS" --out "$OUT" --json
clauseproof decision verify --matter .staging/M-2026-LAB-001.matter.json --basis "$LAB_BASIS" --out "$OUT" --json
cd "$REPO"
```

若 `clauseproof` 不在 PATH：`python -m clauseproof.cli` 不可用，请先激活 venv
（`[project.scripts]` 提供 `clauseproof`），或使用 `.venv/Scripts/clauseproof.exe`
（Windows）/ `.venv/bin/clauseproof`（POSIX）。

### 2.2 逐命令期望（rc 与关键输出）

| 命令 | rc | 期望输出（关键字段） |
|---|---:|---|
| `matter init` | 0 | `matter_id=M-2026-LAB-001`、`status=draft`、`content_sha256=8004fe62bbd0a116d262578b780ac0b57f3e436f13628762232ebeaa95aeb80c`、`published=false`；只写 `.staging/M-2026-LAB-001.matter.json` |
| `matter decide` | 0 | 主/对照各 `record_count=1`、`pass_count=1`、`verdict=pass`；不写文件 |
| `decision assemble` | 0 | `status=staged`、`record_counts=[1,1]`、`differences=1`、`published=false`；只写 staging decision |
| `decision verify` | 0 | `outcome=matched`、`recompute_status=matched`、`records_compared=records_matched=2`、`coordinate_amounts=["360713.50","348958.00"]`、`integrity_decision_sha256_matched=true`、`stale=false`、`published=true` |

### 2.3 四文件原始字节 sha256（硬门）

```bash
sha256sum "$REPO/samples/r2-labor/matter.labor.json" \
          "$REPO/samples/r2-labor/M-2026-LAB-001.matter.json" \
          "$REPO/samples/r2-labor/M-2026-LAB-001.decision.json" \
          "$REPO/samples/r2-labor/M-2026-LAB-001.verify.json"
```

| 文件 | 期望 sha256 |
|---|---|
| `matter.labor.json`（draft） | `ff13a835e579932b25d528e714cab111bcb4fd4354a55d79d059569f13bc9e25` |
| `M-2026-LAB-001.matter.json` | `42b88e386dd0cdfcc8ce0745436972f186e8ee4b620c94ba643581d5f9282c2f` |
| `M-2026-LAB-001.decision.json` | `89f5a3d526f16ffa1fedc8fe921fbb9db84f973e2779f94be86f9a1b97495557` |
| `M-2026-LAB-001.verify.json` | `d60d5981517c263d45d9d02b88f14fb8c1a1482befb627e15a1047dae42a2399` |

本次重跑的三件套必须与仓内三件套**逐字节相同**：

```bash
cmp "$OUT/M-2026-LAB-001.matter.json"   "$REPO/samples/r2-labor/M-2026-LAB-001.matter.json"
cmp "$OUT/M-2026-LAB-001.decision.json" "$REPO/samples/r2-labor/M-2026-LAB-001.decision.json"
cmp "$OUT/M-2026-LAB-001.verify.json"   "$REPO/samples/r2-labor/M-2026-LAB-001.verify.json"
# 三条均 rc=0、无输出
```

### 2.4 内容哈希与发布状态

| 对象 | `content_sha256` | 其他 |
|---|---|---|
| matter | `8004fe62bbd0a116d262578b780ac0b57f3e436f13628762232ebeaa95aeb80c` | `facts_sha256=d5e74f0df7b24edd723996e0bb71f205a68eb893b744bdbc34d2a2abfd3ec344` |
| decision | `4eb399219f7508604c59fac5f859701a88cce50fedd9c33facb1b95d1b0a5d66` | `integrity.artifact_sha256=6f52d835c046332e018cf335fd306a17df7931011c62af3a88eaad186eb3232a`；`facts_sha256=d5e74f0df7b24edd723996e0bb71f205a68eb893b744bdbc34d2a2abfd3ec344` |
| verify | `f2bf128979fcd4a72cfcb1bac03d9f63f45cc23eb3ab360fa332dff461f63220` | — |

期望状态：

- `decision.status = staged`；`decision.recompute.status = not_run`；
- **不存在** `accepted` / `final`；
- 发布三件套 `M-2026-LAB-001.matter.json` / `.decision.json` / `.verify.json`
  在 `$OUT` 下；同时 `.staging/` 三件仍在；
- 主坐标金额 **360713.50**、对照 **348958.00**、`delta=-11755.50`；
- verify `matched`、recompute **2/2**。

确认没有禁用状态：

```bash
grep -R '"accepted"\|"final"' "$OUT"/*.json && echo "FAIL：出现 accepted/final" || echo "PASS：无 accepted/final"
ls -1 "$OUT"/*.json "$OUT"/.staging/*.json
```

---

## 3. 复现 income-tax 回归（2022/2023）

### 3.1 命令

```bash
export TAX_OUT="$(mktemp_dir)"
export TAX_BASIS="$REPO/src/clauseproof/packs/income-tax/data/clauses.json"

clauseproof matter init --request samples/r2-contract/matter.example.json --out "$TAX_OUT" --json
cd "$TAX_OUT"
clauseproof matter decide --matter .staging/M-2022-IT-001.matter.json --basis "$TAX_BASIS" --out "$TAX_OUT" --json
clauseproof decision assemble --matter .staging/M-2022-IT-001.matter.json --basis "$TAX_BASIS" --out "$TAX_OUT" --json
clauseproof decision verify --matter .staging/M-2022-IT-001.matter.json --basis "$TAX_BASIS" --out "$TAX_OUT" --json
cd "$REPO"
```

### 3.2 期望（R2.1 基线，未因 R2.2a/b 改变）

| 项 | 期望 |
|---|---|
| `matter init` | rc0；matter content `89ad702fe297aa05e3230ca596e7ab8dfd752788ebf4918ed43696f0fd22aa76` |
| `matter decide` | rc0；主 2022 **16 条 pass**、对照 2023 **16 条 pass** |
| `decision assemble` | rc0；`status=staged`；2×16 records；**16 条差异**（2 条 `rule_parameter_changed` + 14 条 `downstream_amount_changed`）；应纳税额 **11880.00 / 9480.00**，`delta=-2400.00` |
| `decision verify` | rc0；`outcome=matched`；**32/32**；坐标金额 `11880.00` / `9480.00`；发布三件套 |
| `facts_sha256` | `bdb05c27c29096769ef183d3c191dd9425f3796ce46a0470b15bd2d61e8a24ba` |
| decision content / artifact | `20ab8320c8d3486bd5d649c1d6966b383a7da78f83bfca041958d75aa5eec3a6` / `7b6c1c53d26b3cd906dd01f908d057563339c69dee865607913d3e77c9e07729` |
| verify content | `cf3568fedb6bf1ef6a91291dd779d5f90af0068dea7f362f849fadb827b5667f` |

### 3.3 三件套原始字节 sha256（LF 口径）

```bash
sha256sum "$TAX_OUT/M-2022-IT-001.matter.json" \
          "$TAX_OUT/M-2022-IT-001.decision.json" \
          "$TAX_OUT/M-2022-IT-001.verify.json"
```

| 文件 | 期望 sha256（LF） |
|---|---|
| `M-2022-IT-001.matter.json` | `d19aeaab1a7c6d625d979ab595b6ce955a15f65ab126ce40c6d0d82eab180964` |
| `M-2022-IT-001.decision.json` | `4726723a1551aaeebba00359224d944d31da8e9a8c6ad7f0e9ddc51ac59fb018` |
| `M-2022-IT-001.verify.json` | `47e5a1366e2d13b1bca75aafa9635778d02cfe8dd47c2436e9d581b20f1c54d0` |

### 3.4 样例的行尾双口径

`samples/r2-contract/matter.example.json` 是仓内样例（不是生成物）：

| 口径 | 字节数 | sha256 |
|---|---:|---|
| CRLF（Windows 工作树 `git ls-files --eol` 显示 `w/crlf`） | 3292 | `0bb579a591b23a7423a81b9f45c229d5e8863caaf5240686f67eb756ee8b9d42` |
| LF（干净 checkout / `matter init` 产物） | 3167 | `d19aeaab1a7c6d625d979ab595b6ce955a15f65ab126ce40c6d0d82eab180964` |

复核时用：

```bash
git ls-files --eol samples/r2-contract/matter.example.json   # 期望 i/lf w/… attr/text=auto eol=lf
sha256sum samples/r2-contract/matter.example.json            # 必须是上表两种之一
python -c "import hashlib,pathlib; p=pathlib.Path('samples/r2-contract/matter.example.json'); print(hashlib.sha256(p.read_bytes().replace(b'\r\n',b'\n')).hexdigest())"
# 期望：d19aeaab1a7c6d625d979ab595b6ce955a15f65ab126ce40c6d0d82eab180964
```

---

## 4. 定位全部差异（labor 判定书）

### 4.1 先看差异条数

```bash
python - "$OUT/M-2026-LAB-001.decision.json" <<'PY'
import json, sys
decision = json.load(open(sys.argv[1], encoding="utf-8"))
print("differences:", len(decision["differences"]))
for item in decision["differences"]:
    print(item["difference_id"], item["record_key"], item["classification"],
          item["primary"]["amount"], item["contrast"]["amount"], item["delta"])
PY
```

**必须恰好 1 条**（`DIFF-001`）。出现第二条、或条数为 0，一律 FAIL。

### 4.2 逐字段期望

| 字段 | 期望 |
|---|---|
| `record_key` | `labor_severance` |
| `classification` | `downstream_amount_changed` |
| `primary.verdict` / `primary.amount` | `pass` / `360713.50` |
| `contrast.verdict` / `contrast.amount` | `pass` / `348958.00` |
| `delta` | `-11755.50`（= 348958.00 − 360713.50） |
| `cause.kind` | `rule_parameter_changed` |

`cause.explanation` 必须同时点名：

- **社平工资**与**三倍封顶**（不是输入事实被改动）；
- 主/对照封顶基数 **37731.00** / **36348.00**；
- 工作年限 **8.5** 年不变；
- 差额 **11755.50**（`-1383.00 × 8.5`）。

`cause.primary_basis` / `cause.contrast_basis` 必须：

- `clause_id=LCL-47`、`version=2026-10-13`、`status=verified`；
- `path` 里分别带**各自**的规则包身份：
  - 主：`ruleset-310000-2026.json`、`pack_version=2026-10-13`、
    `pack_sha256=18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18`；
  - 对照：`ruleset-110000-2026.json`、`pack_version=2026-10-13`、
    `pack_sha256=2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9`。

复核命令（只读打印，不复制判定书数值当“正确性”）：

```bash
python - "$OUT/M-2026-LAB-001.decision.json" <<'PY'
import json, sys
decision = json.load(open(sys.argv[1], encoding="utf-8"))
diff = decision["differences"][0]
print("classification:", diff["classification"])
print("delta:", diff["delta"], "arithmetic:", diff["contrast"]["amount"], "-", diff["primary"]["amount"])
print("cause.kind:", diff["cause"]["kind"])
print("explanation:", diff["cause"]["explanation"])
for side in ("primary_basis", "contrast_basis"):
    ref = diff["cause"][side]
    print(side, "|", ref["clause_id"], "|", ref["version"], "|", ref["status"], "|", ref["path"])
PY
```

### 4.3 适用性与记录对齐

```bash
python - "$OUT/M-2026-LAB-001.decision.json" <<'PY'
import json, sys
decision = json.load(open(sys.argv[1], encoding="utf-8"))
print("primary.adopted:", decision["applicability"]["primary"]["adopted"])
print("contrast.adopted:", decision["applicability"]["contrast"]["adopted"])
print("contrast.not_adopted_reason:", decision["applicability"]["contrast"].get("not_adopted_reason"))
for index, result in enumerate(decision["results"]):
    print("result", index, result["coordinate_role"],
          [(r["record_key"], r["organ_record_id"], r["amount"]) for r in result["records"]])
PY
```

期望：

- 主 `adopted=true`；对照 `adopted=false` 且 `not_adopted_reason` 明确写
  “北京坐标仅作地区对照，不适用于上海事件……”；
- 两个 `results` 各 1 条记录，`record_key` 都是 `labor_severance`，
  `organ_record_id=labor.severance@LCL-40`；
- 主金额 `360713.50`、对照 `348958.00`；
- `differences[0].record_key` 与两侧记录 `record_key` 一一对应。

### 4.4 FAIL 判据

以下任一即 FAIL，记录证据并停止：

1. 差异不是恰好 1 条；
2. 存在第二条无法用 LCL-47/社平工资/三倍封顶解释的差异；
3. `cause.kind` 不是 `rule_parameter_changed`，或解释没点名社平工资/三倍封顶；
4. 两侧 basis 不是 LCL-47，或规则包身份（文件/版本/sha256）与各自坐标不符；
5. 对照 `adopted=true`，或 `adopted=false` 却没有 `not_adopted_reason`；
6. 记录与差异的 `record_key` 对不上；
7. `delta` 不等于 `contrast − primary`。

---

## 5. 独立数值工作表（复核人自己算，不得抄 decision）

### 5.1 读取源头参数

```bash
python - <<'PY'
import json
for region in ("310000", "110000"):
    path = f"src/clauseproof/packs/labor-entitlement/data/ruleset-{region}-2026.json"
    ruleset = json.load(open(path, encoding="utf-8"))
    print(region, ruleset["params"]["social_avg_wage_monthly"]["value"])
constants = json.load(open(
    "src/clauseproof/packs/labor-entitlement/data/constants.json", encoding="utf-8"))
print("cap_multiple =", constants["constants"]["severance"]["cap_multiple_of_social_avg"]["value"])
PY
```

期望：`310000 12577.00`、`110000 12116.00`、`cap_multiple = 3`。
参数包身份：上海 `ruleset-310000-2026.json`
（`pack_sha256=18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18`）、
北京 `ruleset-110000-2026.json`
（`pack_sha256=2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9`）、
`pack_version=2026-10-13`。

### 5.2 口径与公式

- 解除情形：`FACT-TERMINATION-GROUND=employer_unilateral_no_fault`，
  `FACT-NOTIFIED-30D=false` → **N+1**（LCL-40）；
- 工作年限：`FACT-HIRE-DATE=2018-03-01` → `FACT-TERMINATE-DATE=2026-06-30`
  = 8 年 3 个月 29 天；满 6 个月不满 1 年按 1 年（不触发），余日 ≥15 天计半个月
  → **8.5 年**（LCL-47）；
- 月工资：12 个月均为 `40000.00`，月均 `40000.00`，高于封顶基数 → 封顶生效；
- `cap = 社平工资 × cap_multiple = 社平 × 3`（LCL-47）；
- `N+1 金额 = cap × 8.5 + 上月工资 40000.00`（LCL-40 代通知金）。

### 5.3 复核人自己填写的表（不得从 decision 抄）

| 坐标 | 社平工资/月 | 封顶基数 = 社平×3 | 年限 | 代通知金 | 金额 = 基数×年限+代通知金 |
|---|---:|---:|---:|---:|---:|
| 上海 310000 / 2026 | 12577.00 | 37731.00 | 8.5 | 40000.00 | **360713.50** |
| 北京 110000 / 2026 | 12116.00 | 36348.00 | 8.5 | 40000.00 | **348958.00** |

算术复核：

- 上海：`37731.00 × 8.5 = 320713.50`；`+ 40000.00 = 360713.50`；
- 北京：`36348.00 × 8.5 = 308958.00`；`+ 40000.00 = 348958.00`；
- 基数差：`36348.00 − 37731.00 = -1383.00`；
- `delta = -1383.00 × 8.5 = -11755.50`（对照 − 主）。

复核人必须在签字表 §9 里记录**自己算出的**四个数（两金额 + 基数差 + delta），
并与 §4 的 decision 字段逐项对照；不得把 decision 的 `amount` 当作计算依据。

---

## 6. 哈希链与发布门

### 6.1 规范化与哈希定义（契约 §1.3）

规范化字节（UTF-8、键排序、紧凑分隔符、`ensure_ascii=false`、无尾随换行）：

```python
json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
```

| 字段 | 覆盖范围 |
|---|---|
| `content_sha256` | 对象去掉自身 `content_sha256` 后的规范化 JSON |
| `integrity.artifact_sha256` | 再去掉 `integrity.artifact_sha256` 后的规范化 JSON |
| `facts_sha256` | `facts` 数组（不含 year/region/ruleset） |
| `matter_sha256`（decision/verify） | 来源 `matter.content_sha256` |
| `decision_sha256`（verify） | 被核 `decision.content_sha256` |

`integrity.scope` 只能是 `artifact_bytes_only`、`asserts_correctness=false`；
`recompute.scope=independent_rerun`；verify `numbers_source=recomputed_from_matter_facts`、
`trusted_decision_numbers=false`。字节哈希只证明“没被改”，不证明“结论对”。

### 6.2 本次被复核对象的哈希清单

labor：

| 项 | 值 |
|---|---|
| matter content | `8004fe62bbd0a116d262578b780ac0b57f3e436f13628762232ebeaa95aeb80c` |
| matter facts | `d5e74f0df7b24edd723996e0bb71f205a68eb893b744bdbc34d2a2abfd3ec344` |
| decision content | `4eb399219f7508604c59fac5f859701a88cce50fedd9c33facb1b95d1b0a5d66` |
| decision artifact | `6f52d835c046332e018cf335fd306a17df7931011c62af3a88eaad186eb3232a` |
| verify content | `f2bf128979fcd4a72cfcb1bac03d9f63f45cc23eb3ab360fa332dff461f63220` |

income-tax：

| 项 | 值 |
|---|---|
| matter content | `89ad702fe297aa05e3230ca596e7ab8dfd752788ebf4918ed43696f0fd22aa76` |
| matter facts | `bdb05c27c29096769ef183d3c191dd9425f3796ce46a0470b15bd2d61e8a24ba` |
| decision content | `20ab8320c8d3486bd5d649c1d6966b383a7da78f83bfca041958d75aa5eec3a6` |
| decision artifact | `7b6c1c53d26b3cd906dd01f908d057563339c69dee865607913d3e77c9e07729` |
| verify content | `cf3568fedb6bf1ef6a91291dd779d5f90af0068dea7f362f849fadb827b5667f` |

规则包：

| 包 | sha256 |
|---|---|
| `ruleset-310000-2026.json` | `18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18` |
| `ruleset-110000-2026.json` | `2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9` |
| income-tax `ruleset-2022.json` | `26840cab2aa720d7133604bb6a2dfcd97de8b416cd8d4fc9c6958c144837bd01` |
| income-tax `ruleset-2023.json` | `03c0d7fedaf44af1514fe5c3b66355d6c7ab2dcce609533a5952edd95d804861` |

### 6.3 复核动作

**① 用只读工具独立重实现并核对（§8）**

```bash
python "$REPO/tools/review_decision.py" \
  --matter "$OUT/M-2026-LAB-001.matter.json" \
  --decision "$OUT/M-2026-LAB-001.decision.json" \
  --verify "$OUT/M-2026-LAB-001.verify.json" --json
# rc 必须为 0；status=pass；全部 checks=PASS
```

**② 自己抽一个对象重算一次 `content_sha256`（证明懂口径，不是只信工具）**

```bash
python - "$OUT/M-2026-LAB-001.decision.json" <<'PY'
import copy, hashlib, json, sys
obj = json.load(open(sys.argv[1], encoding="utf-8"))
body = copy.deepcopy(obj); body.pop("content_sha256", None)
blob = json.dumps(body, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
print("computed:", hashlib.sha256(blob).hexdigest())
print("declared:", obj["content_sha256"])
PY
```

两个值必须相同。

**③ 交叉对齐**：`decision.matter_sha256` = `verify.matter_sha256` =
   `matter.content_sha256`；`verify.decision_sha256` = `decision.content_sha256`；
   `verify.integrity.decision_sha256_matched=true`。

**④ 发布门**：

- 只有 `outcome=matched` 才发布最终三件套；`mismatched`/`blocked`/
  `contract_violation` 只写 `.staging/<matter_id>.verify.json`；
- staging 三件与最终三件**同名**（`<matter_id>.matter.json` /
  `.decision.json` / `.verify.json`），matched 时逐字节一致；
- 失败不覆盖旧最终件、不删除旧最终件；
- 发布后 `decision.status` 仍为 `staged`，不会出现 `accepted`/`final`。

**⑤ stale 规则（必须实测一次）**：

- matter 改动后，旧 decision 的 `stale.based_on_matter_sha256` 不再等于
  当前 `matter.content_sha256` → 旧 decision/verify 必须 **stale/mismatch**，
  不得当作当前结论。

实测（仓外临时目录，§7 N10 给出完整命令）：改一条事实并重封 matter，
用旧 decision 跑 `decision verify` → rc **1**、`outcome=mismatched`、
`stale.is_stale=true`、不发布。

---

## 7. 负控清单（仓外临时目录；rc 与“不出金额/不发布”）

### 7.1 准备

```bash
export NEG="$(mktemp_dir)"
export PYTHONPATH="$NEG${PYTHONPATH:+:$PYTHONPATH}"   # 让下面的 python 片段能 import lib
cat > "$NEG/lib.py" <<'PY'
import copy, hashlib, json, pathlib

def canon(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True,
                      separators=(",", ":")).encode("utf-8")

def content_sha256(obj):
    body = copy.deepcopy(obj); body.pop("content_sha256", None)
    return hashlib.sha256(canon(body)).hexdigest()

def artifact_sha256(obj):
    body = copy.deepcopy(obj); body.pop("content_sha256", None)
    integ = body.get("integrity")
    if isinstance(integ, dict): integ.pop("artifact_sha256", None)
    return hashlib.sha256(canon(body)).hexdigest()

def seal(obj):
    if isinstance(obj.get("integrity"), dict) and "artifact_sha256" in obj["integrity"]:
        obj["integrity"]["artifact_sha256"] = artifact_sha256(obj)
    obj["content_sha256"] = content_sha256(obj)
    return obj

def load(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))

def draft(path):
    obj = load(path); obj.pop("content_sha256", None); obj.pop("storage", None)
    return obj

def write(path, obj):
    pathlib.Path(path).write_text(json.dumps(obj, ensure_ascii=False) + "\n",
                                  encoding="utf-8")
    return pathlib.Path(path)
PY
```

通用链函数（只写 `$NEG`）：

```bash
new_labor_chain() {  # $1 = 输出目录
  mkdir -p "$1"
  clauseproof matter init --request samples/r2-labor/matter.labor.json --out "$1" >/dev/null
  clauseproof matter decide --matter "$1/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$1" >/dev/null
  clauseproof decision assemble --matter "$1/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$1" >/dev/null
}
```

> 所有负控只断言 rc 与“是否存在金额/最终件”；**rc=2/3 时不得到金额、不得发布**。

### 7.2 负控表

| # | 场景 | 命令/构造 | 期望 rc | 必须断言 |
|---|---|---|---:|---|
| N1 | pending 地区作**主**坐标（440000/2026） | 见 7.3 N1 | init 0；decide/assemble **2** | 无 staging/final decision；无金额 |
| N2 | pending 地区作**对照**坐标（310000/440000） | 见 7.3 N1（参数互换） | init 0；decide/assemble **2** | 同上 |
| N3 | 条文库删 `LCL-47` | 见 7.3 N3 | decide/assemble **2** | 无 decision；报“无此条款：LCL-47” |
| N4 | 两坐标 `pack_id` 混用（labor / income-tax） | 见 7.3 N4 | init **3** | 不写 `.staging/`；报“不得跨域混算” |
| N5 | `pack_sha256` 置零 / `pack_file` 改 2025 / `pack_version` 改日期 | 见 7.3 N5 | init **3** | 不写 `.staging/`；报身份不符 |
| N6 | 缺 `FACT-TERMINATE-DATE` 或全部 `FACT-WAGE-*` | 见 7.3 N6 | init 0；decide/assemble **2** | 无 decision；报缺证 |
| N7 | labor decision 塞 `tax.*` 记录（及反向） | 见 7.3 N7 | verify **3** | `contract_violation`；不发布最终件 |
| N8 | 篡改 amount / delta / classification / applicability 并重封 | 见 7.3 N8 | verify **1** | `outcome=mismatched`；写 `first_divergence`；不覆盖旧最终件 |
| N9 | `basis_ref.status=pending` 且 `verdict=pass` | 见 7.3 N9 | verify **3** | `contract_violation`（schema 拒绝）；不发布 |
| N10 | matter 改动后旧 decision | 见 7.3 N10 | verify **1** | `outcome=mismatched`、`stale.is_stale=true`；不发布 |

### 7.3 命令与断言

#### N1/N2 pending 地区

```bash
python - "$NEG" 440000 310000 <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
primary, contrast = sys.argv[2], sys.argv[3]
files = {
 "310000": ("ruleset-310000-2026.json", "18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18"),
 "110000": ("ruleset-110000-2026.json", "2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9"),
 "440000": ("ruleset-440000-2026.json", "88810fc97f19023af9a65428848215864589f2ac6317b3c5c77365b8c9316ef7"),
}
draft = lib.draft("samples/r2-labor/matter.labor.json")
draft["event"]["region"] = primary
for index, region in enumerate((primary, contrast)):
    pack_file, sha = files[region]
    draft["coordinates"][index] = {"year": 2026, "region": region,
        "ruleset": {"pack_id": "labor-entitlement", "pack_version": "2026-10-13",
                    "pack_file": pack_file, "pack_sha256": sha}}
lib.write(pathlib.Path(sys.argv[1]) / ("pending-%s.json" % primary), draft)
PY
python - "$NEG" 310000 440000 <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
primary, contrast = sys.argv[2], sys.argv[3]
files = {
 "310000": ("ruleset-310000-2026.json", "18cfb06d1471e3495118415c17a09b109daa64b0aba4c377e447296d7bb8cf18"),
 "110000": ("ruleset-110000-2026.json", "2e2e8cc75e4bf3c69b9cebe3ed09e86f33ffdf4fedfdbd1a42207a99a3a005f9"),
 "440000": ("ruleset-440000-2026.json", "88810fc97f19023af9a65428848215864589f2ac6317b3c5c77365b8c9316ef7"),
}
draft = lib.draft("samples/r2-labor/matter.labor.json")
draft["event"]["region"] = primary
for index, region in enumerate((primary, contrast)):
    pack_file, sha = files[region]
    draft["coordinates"][index] = {"year": 2026, "region": region,
        "ruleset": {"pack_id": "labor-entitlement", "pack_version": "2026-10-13",
                    "pack_file": pack_file, "pack_sha256": sha}}
lib.write(pathlib.Path(sys.argv[1]) / ("pending-%s.json" % primary), draft)
PY
for draft in "$NEG"/pending-*.json; do
  out="$NEG/n12-$(basename "$draft" .json)"
  clauseproof matter init --request "$draft" --out "$out" --json; echo "init rc=$?"
  clauseproof matter decide --matter "$out/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$out" --json; echo "decide rc=$?"
  clauseproof decision assemble --matter "$out/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$out" --json; echo "assemble rc=$?"
  test ! -e "$out/.staging/M-2026-LAB-001.decision.json" && echo "PASS 无 decision"
done
```

期望：每个 draft 的 init 0，decide/assemble **2**，输出含“参数条目尚未核对
（status=pending）…拒绝计算”，且无 decision、无金额。两个 draft 分别是
pending 作主坐标（`pending-440000.json`）与 pending 作对照坐标
（`pending-310000.json`）。

#### N3 条文库删 LCL-47

```bash
python - "$NEG" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
basis = lib.load("src/clauseproof/packs/labor-entitlement/data/clauses.json")
basis["clauses"] = [c for c in basis["clauses"] if c["clause_id"] != "LCL-47"]
lib.write(pathlib.Path(sys.argv[1]) / "basis-no-47.json", basis)
PY
mkdir -p "$NEG/n3"
clauseproof matter init --request samples/r2-labor/matter.labor.json --out "$NEG/n3" >/dev/null
clauseproof matter decide --matter "$NEG/n3/.staging/M-2026-LAB-001.matter.json" \
  --basis "$NEG/basis-no-47.json" --out "$NEG/n3" --json; echo "decide rc=$?"
clauseproof decision assemble --matter "$NEG/n3/.staging/M-2026-LAB-001.matter.json" \
  --basis "$NEG/basis-no-47.json" --out "$NEG/n3" --json; echo "assemble rc=$?"
```

期望：两条均 **2**，stderr 含“无此条款：LCL-47”，且 `$NEG/n3/.staging` 下无 decision。

#### N4 跨域混用

```bash
python - "$NEG" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
draft = lib.draft("samples/r2-labor/matter.labor.json")
draft["coordinates"][1]["ruleset"]["pack_id"] = "income-tax"
lib.write(pathlib.Path(sys.argv[1]) / "mixed-pack.json", draft)
PY
clauseproof matter init --request "$NEG/mixed-pack.json" --out "$NEG/n4" --json; echo "rc=$?"
test ! -d "$NEG/n4/.staging" && echo "PASS 未写 staging"
```

期望 rc **3**，stderr 含“主/对照坐标 ruleset.pack_id 不一致…不得跨域混算”。

#### N5 规则包身份篡改

```bash
for pair in "pack_sha256:0000000000000000000000000000000000000000000000000000000000000000" \
            "pack_file:ruleset-310000-2025.json" \
            "pack_version:2026-10-09"; do
  field="${pair%%:*}"; value="${pair#*:}"
  python - "$NEG" "$field" "$value" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
draft = lib.draft("samples/r2-labor/matter.labor.json")
draft["coordinates"][0]["ruleset"][sys.argv[2]] = sys.argv[3]
lib.write(pathlib.Path(sys.argv[1]) / ("pack-%s.json" % sys.argv[2]), draft)
PY
  clauseproof matter init --request "$NEG/pack-$field.json" --out "$NEG/n5-$field" --json
  echo "$field rc=$?"
done
```

期望三次均 **3**（`pack_sha256` 与真实文件不符 / `pack_file` 与地区×年度不符 /
`pack_version` 与快照不符），且不写 `.staging/`。

#### N6 缺事实

```bash
python - "$NEG" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
for tag, remove in (("terminate", {"FACT-TERMINATE-DATE"}),
                    ("wages", {"FACT-WAGE-%02d" % n for n in range(1, 13)})):
    draft = lib.draft("samples/r2-labor/matter.labor.json")
    draft["facts"] = [f for f in draft["facts"] if f["fact_id"] not in remove]
    lib.write(pathlib.Path(sys.argv[1]) / ("missing-%s.json" % tag), draft)
PY
for tag in terminate wages; do
  out="$NEG/n6-$tag"
  clauseproof matter init --request "$NEG/missing-$tag.json" --out "$out" --json; echo "init rc=$?"
  clauseproof matter decide --matter "$out/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$out" --json; echo "decide rc=$?"
  clauseproof decision assemble --matter "$out/.staging/M-2026-LAB-001.matter.json" \
    --basis "$LAB_BASIS" --out "$out" --json; echo "assemble rc=$?"
  test ! -e "$out/.staging/M-2026-LAB-001.decision.json" && echo "PASS 无 decision"
done
```

期望：init 0；decide/assemble **2**；报“事实卡缺少 labor-entitlement 必需事实：
FACT-TERMINATE-DATE / FACT-WAGE-…（缺证不得默认值）”。

#### N7 跨册记录

```bash
new_labor_chain "$NEG/n7"
python - "$NEG/n7" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
out = pathlib.Path(sys.argv[1])
decision = lib.load(out / ".staging/M-2026-LAB-001.decision.json")
for result in decision["results"]:
    result["records"][0]["organ_record_id"] = "tax.result@contract:ledger"
lib.seal(decision); lib.write(out / "forged.decision.json", decision)
PY
clauseproof decision verify --matter "$NEG/n7/.staging/M-2026-LAB-001.matter.json" \
  --basis "$LAB_BASIS" --out "$NEG/n7" --decision "$NEG/n7/forged.decision.json" --json
echo "rc=$?"
test ! -e "$NEG/n7/M-2026-LAB-001.verify.json" && echo "PASS 未发布"
```

期望 verify **3**、`outcome=contract_violation`、message 含“跨域记录…”；只写
staging verify，不发布最终件。反向（income-tax decision 塞
`labor.severance@LCL-40`）同样 rc **3**：把 `new_labor_chain` 换成 income-tax 的
init/decide/assemble，标记 `TAX_ID` 后重复。

#### N8 篡改并重封 → mismatched 1

先跑完整链（含 verify），保留旧最终件：

```bash
new_labor_chain "$NEG/n8"
clauseproof decision verify --matter "$NEG/n8/.staging/M-2026-LAB-001.matter.json" \
  --basis "$LAB_BASIS" --out "$NEG/n8" >/dev/null
( cd "$NEG/n8" && sha256sum M-2026-LAB-001.decision.json M-2026-LAB-001.verify.json > ../n8.finals )
```

四类变异各跑一次：

```bash
for label in amount delta classification applicability; do
python - "$NEG/n8" "$label" <<'PY'
import json, sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
out = pathlib.Path(sys.argv[1]); label = sys.argv[2]
decision = lib.load(out / ".staging/M-2026-LAB-001.decision.json")
if label == "amount":
    decision["results"][0]["records"][0]["amount"] = "360714.50"
elif label == "delta":
    decision["differences"][0]["delta"] = "-11755.00"
elif label == "classification":
    decision["differences"][0]["classification"] = "rule_parameter_changed"
elif label == "applicability":
    decision["applicability"]["contrast"]["not_adopted_reason"] = "北京坐标仅供参考。"
lib.seal(decision); lib.write(out / ("tampered-%s.decision.json" % label), decision)
PY
clauseproof decision verify --matter "$NEG/n8/.staging/M-2026-LAB-001.matter.json" \
  --basis "$LAB_BASIS" --out "$NEG/n8" \
  --decision "$NEG/n8/tampered-$label.decision.json" --json; echo "$label rc=$?"
done
( cd "$NEG/n8" && sha256sum -c ../n8.finals )
```

期望：rc **1**、`outcome=mismatched`、`recompute.first_divergence` 分别指向：

| 变异 | `first_divergence`（field / expected / actual） |
|---|---|
| amount | `amount` / `360713.50` / `360714.50`；`record_key=labor_severance` |
| delta | `differences[0].delta` / `-11755.50` / `-11755.00` |
| classification | `differences[0].classification` / `downstream_amount_changed` / `rule_parameter_changed` |
| applicability | `applicability.contrast.not_adopted_reason` / 原文 / `北京坐标仅供参考。` |

同时 `sha256sum -c` 必须全部 OK：旧最终件未被覆盖。

#### N9 pending 条款出确定结论

```bash
new_labor_chain "$NEG/n9"
python - "$NEG/n9" <<'PY'
import sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
out = pathlib.Path(sys.argv[1])
decision = lib.load(out / ".staging/M-2026-LAB-001.decision.json")
decision["results"][0]["records"][0]["basis_ref"]["status"] = "pending"  # verdict 仍 pass
lib.seal(decision); lib.write(out / "pending-basis.decision.json", decision)
PY
clauseproof decision verify --matter "$NEG/n9/.staging/M-2026-LAB-001.matter.json" \
  --basis "$LAB_BASIS" --out "$NEG/n9" --decision "$NEG/n9/pending-basis.decision.json" --json
echo "rc=$?"
```

期望 **3**、`outcome=contract_violation`、schema 拒绝
（`basis_ref.status=pending` 与 `verdict=pass` 不得共存），不发布。

#### N10 matter 改动 → stale/mismatch

```bash
new_labor_chain "$NEG/n10"
python - "$NEG/n10" <<'PY'
import sys, pathlib
sys.path.insert(0, sys.argv[1]); import lib
out = pathlib.Path(sys.argv[1])
matter = lib.load(out / ".staging/M-2026-LAB-001.matter.json")
for fact in matter["facts"]:
    if fact["fact_id"] == "FACT-WAGE-01":
        fact["value"] = "41000.00"
lib.seal(matter); lib.write(out / "changed.matter.json", matter)
PY
clauseproof decision verify --matter "$NEG/n10/changed.matter.json" \
  --basis "$LAB_BASIS" --out "$NEG/n10" \
  --decision "$NEG/n10/.staging/M-2026-LAB-001.decision.json" --json
echo "rc=$?"
```

期望 **1**、`outcome=mismatched`、`stale=true`（decision 基于旧 matter），不发布；
message 含“decision 已过期”。

---

## 8. 只读核对工具 `tools/review_decision.py`

### 8.1 用法与退出码

```bash
python tools/review_decision.py \
  --matter <matter.json> --decision <decision.json> --verify <verify.json> \
  [--expected docs/r2-clauseproof-expected-values.json] [--json]
```

| rc | 含义 |
|---:|---|
| 0 | 全部 checks PASS |
| 1 | 任一检查不通过（输出 `id + expected + actual`） |
| 2 | 输入不合法：文件缺失/不可读/非 JSON/schema 不合法/期望表缺领域或自相矛盾 |

`--json` 稳定字段：

```json
{
  "status": "pass | fail | invalid_input",
  "checks": [{"id": "...", "status": "PASS | FAIL",
              "expected": "...", "actual": "...", "note": "..."}],
  "read_only": true,
  "not_checks": ["..."]
}
```

### 8.2 检查面（34 项）

| 组 | check id | 内容 |
|---|---|---|
| schema | `schema.matter` / `schema.decision` / `schema.decision-verify` | 三份 schema 形状 |
| 哈希 | `hash.matter.content` / `.facts` / `.file`；`hash.decision.content` / `.artifact` / `.facts` / `.file`；`hash.verify.content` / `.file` | 独立重实现 content/artifact/facts 与原始字节 |
| 链 | `hash.chain.matter` / `hash.chain.decision` | matter→decision→verify 对齐 |
| 身份 | `doc.status` / `doc.identity` / `doc.storage` / `coords.identity` | staged/not_run、ID、同名 staging、坐标身份 |
| 结果 | `results.shape` / `results.records` / `results.alignment` / `results.amount` | 2 结果、记录数、锚点字段、两侧对齐、坐标金额 |
| 差异 | `differences.shape` / `.values` / `.cause` / `.basis` / `.locatable` / `.classification_counts` | 条数、金额/算术、原因 token、LCL-47+包身份、可定位、分类计数 |
| 适用性 | `applicability` | 主 adopted、对照 false + 排除理由 |
| verify | `verify.gates` / `verify.counts` / `verify.coordinates` | matched/0、2/2、无 first_divergence、坐标重跑金额 |
| 卫生 | `hygiene.no_absolute_paths` / `hygiene.no_timestamps` | 三件套无盘符路径/`file://`/`HH:MM:SS` |

工具**不**做（`not_checks` 如实输出）：

- 不重跑器官、不调 `matter decide` / `decision assemble` / `decision verify`；
- 不判断规则/数值正确性、事实真实性；
- 不校验条文原文与规则包字节；
- 不复用 `r2.canon` / `r2.decision` / `r2.verify`；哈希为本文件独立实现；
- 不改写/不重封任何输入。

**schema 与对账的先后**：工具先做 schema 形状校验，再逐项对账。若篡改本身让
三件套 schema 不合法（例如 `applicability.contrast.adopted=true` 却保留
`not_adopted_reason`、`basis_ref.status=pending` 与 `verdict=pass` 并存），
工具按“输入不合法”返回 **rc2** 并标 `schema.*` FAIL；这**不是**漏检。
要验证 **rc1** 的差异定位，篡改须保持 schema 合法（如改
`not_adopted_reason` 文本、改金额/差值/分类、或把 pending+pass 同时改成
pending+not_applicable）。产品 `decision verify` 对 schema 违约同样返回 3
（`contract_violation`），二者口径一致。

### 8.3 期望表

`docs/r2-clauseproof-expected-values.json` 只登记**两域已公开的基线**：

- labor：社平工资 12577.00 / 12116.00 × 3 → 37731.00 / 36348.00；8.5 年；
  代通知金 40000.00；金额 360713.50 / 348958.00；delta -11755.50；
  文件/content/artifact/pack 哈希；
- income-tax：16/16、11880.00 / 9480.00、-2400.00、32/32、R2.1 三件套哈希；
- 来源写在 `sources` 字段（参数包路径 + 公式；R2.1 基线文档）。
  **不得从待核对 decision 反抄**；工具会把期望表自身矛盾（如 delta ≠ 对照−主、
  金额 ≠ cap×年限+代通知金、分类计数之和 ≠ 差异数）判为 rc2。

---

## 9. 签字表与边界

### 9.1 逐项签字

复核人必须对每一行**实际执行**后填写；PASS/FAIL 只能来自本次运行证据。
“只读了手册”“只看了工具输出”都不能签字。

| # | 复核项 | 证据（命令/输出摘录） | PASS/FAIL | 复核人 | 日期 | HEAD | CI run |
|---|---|---|---|---|---|---|---|
| A | 环境与基线（HEAD/dirty/list=22/4919/CI 3 job） | | | | | | |
| B | labor 链路四文件哈希 + 金额 + verify 2/2 | | | | | | |
| C | income-tax 回归 16/16、11880/9480/-2400、32/32、三件套哈希 | | | | | | |
| D | labor 差异恰好 1 条 + cause/delta/applicability | | | | | | |
| E | 独立工作表（自算两金额/基数差/delta） | | | | | | |
| F | 哈希链 + 发布门 + stale | | | | | | |
| G | 负控 N1–N10 的 rc 与“不出金额/不发布” | | | | | | |
| H | 只读工具 rc0/rc1/rc2 与只读性 | | | | | | |
| I | 边界与 `not_checks` 如实（severance only/pending/非法律意见） | | | | | | |

### 9.2 结论口径

- **手册完成 ≠ 复核通过。** 只有非作者复核人完成 A–I 并签署，才可写“复核通过”；
  作者不得代签，也不得把本手册/工具的存在当作通过。
- 任一项 FAIL：记录 FAIL 项、命令、rc、期望/实际、HEAD、CI run，交审计处理；
  **不得**在复核仓里修代码、改样例、改期望表来“让它通过”。
- 复核通过也只说明：在本次 HEAD/CI 与本次负控范围内，交付物与期望表一致、
  链路可复现；不证明规则本身在法律上正确，也不证明事实真实。

### 9.3 边界（必须在结论里复述）

1. 本切片只接 `labor-entitlement` 的 **severance（经济补偿/赔偿金）**；
   `overtime` / `annual_leave` / `double_wage` 不在本批。
2. 广东 440000、江苏 320000 的 2025/2026 参数包仍为 `status=pending`：
   可写入 matter 身份，但计算一律被器官 status 门控拦截（rc2），**不出金额**；
   不存在“默认最新年/默认地区”。
3. 仓内样例是**合成契约示例**（`provenance.synthetic=true`），不是真实案件；
   不构成法律意见，不替代仲裁/裁判/官方申报。
4. 工具只做对账，不判断规则/数值正确性；`integrity` 只证明字节未改，
   `recompute` 只证明独立重跑一致，两者都不等于“结论正确”。