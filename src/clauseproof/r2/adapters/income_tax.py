"""``income-tax`` 领域适配器：R2.1 单域逻辑原样迁入（输出值不变）。

迁入的映射（R2.1a/R2.1b 行为逐字保留）：

* 输入门：``event.region`` 只能是 ``CN``；坐标年度 2019–2026；主坐标 year/region
  必须与事项时点/地区一致；
* 事实完整性：六条具名事实（工资/月数/专项附加扣除/子女数/子女分摊/独生子女）；
* 规则包身份：随包 ``registry.manifest()`` 登记的年度册（file / version / sha256）；
* 记录金额：``tax.claim:*`` / ``tax.month:*`` / ``tax.result`` / ``tax.settlement``；
* 差异映射：专项附加扣除参数差 → ``rule_parameter_changed``，其余金额差 →
  ``downstream_amount_changed``；坐标级金额取 ``tax.result.annual_tax``。
"""

from decimal import Decimal
from typing import Any, List, Optional, Tuple

from clauseproof.r2.canon import money, money_delta, sha256_file
from clauseproof.r2.domains import DomainAdapter
from clauseproof.r2.errors import R2ContractError, R2InputError

PACK_ID = "income-tax"
ORGAN = "income-tax"
RULE_PREFIX = "tax."

ALLOWED_YEARS = (2019, 2020, 2021, 2022, 2023, 2024, 2025, 2026)

#: income-tax 的具名事实（顺序固定，便于报错可读）。
REQUIRED_FACTS = (
    ("FACT-MONTHLY-GROSS", "amount", "CNY"),
    ("FACT-MONTH-COUNT", "count", "months"),
    ("FACT-SPECIAL-DEDUCTION", "amount", "CNY"),
    ("FACT-CHILD-COUNT", "count", "persons"),
    ("FACT-CHILD-SHARE", "ratio", "ratio"),
    ("FACT-ELDERLY-ONLY-CHILD", "boolean", None),
)


def _registry():
    from importlib import import_module

    return import_module("clauseproof.packs.income-tax.registry")


class IncomeTaxAdapter(DomainAdapter):
    pack_id = PACK_ID
    organ = ORGAN
    rule_prefix = RULE_PREFIX
    required_facts = REQUIRED_FACTS

    # ---------------------------------------------------------------- 输入门
    def check_event(self, event) -> None:
        if not event.get("region"):
            raise R2InputError("缺少事项地区 event.region")
        if event.get("region") != "CN":
            raise R2InputError("R2.1a 仅支持 event.region=CN（不做第二地区）")

    def check_coordinate(self, index, coordinate, event) -> None:
        year = coordinate.get("year")
        if not isinstance(year, int) or isinstance(year, bool):
            raise R2InputError("coordinates[%d].year 必须是整数" % index)
        if year not in ALLOWED_YEARS:
            raise R2InputError("coordinates[%d].year=%d 未注册（允许 2019–2026）"
                               % (index, year))
        if coordinate.get("region") != "CN":
            raise R2InputError("coordinates[%d].region=%r 未注册（R2.1a 仅 CN）"
                               % (index, coordinate.get("region")))

    def check_primary(self, event, primary) -> None:
        event_year = int(str(event["event_date"])[:4])
        if primary["year"] != event_year:
            raise R2InputError("主坐标 year=%d 与事项日期 %s 不一致"
                               % (primary["year"], event["event_date"]))
        if primary.get("region") != event.get("region"):
            raise R2InputError("主坐标 region=%r 与事项地区 %r 不一致"
                               % (primary.get("region"), event.get("region")))

    def require_fact_values(self, facts: List[dict]) -> None:
        index = {fact.get("fact_id"): fact for fact in facts
                 if isinstance(fact, dict)}
        missing = [name for name, _kind, _unit in REQUIRED_FACTS
                   if name not in index]
        if missing:
            raise R2InputError("事实卡缺少 income-tax 必需事实：%s"
                               % ", ".join(missing))
        for name, kind, unit in REQUIRED_FACTS:
            fact = index[name]
            if fact.get("kind") != kind:
                raise R2InputError("事实 %s 的 kind 应为 %s，实为 %r"
                                   % (name, kind, fact.get("kind")))
            if unit is not None and fact.get("unit") != unit:
                raise R2InputError("事实 %s 的 unit 应为 %s，实为 %r"
                                   % (name, unit, fact.get("unit")))

    # -------------------------------------------------------------- 规则包身份
    def basis_version(self) -> str:
        return _registry().PARAMS_VERSION

    def verify_identities(self, coordinates: List[dict]) -> None:
        registry = _registry()
        try:
            manifest = registry.manifest()
        except (OSError, ValueError) as exc:
            raise R2ContractError("income-tax manifest 不可读：%s" % exc)
        entries = {int(entry["year"]): entry for entry in manifest.get("packs", ())}
        version = manifest.get("version")
        data_dir = registry.DATA_DIR
        for index, coordinate in enumerate(coordinates):
            ruleset = coordinate.get("ruleset")
            if not isinstance(ruleset, dict):
                raise R2ContractError("coordinates[%d] 缺少 ruleset 身份" % index)
            if ruleset.get("pack_id") != PACK_ID:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_id=%r 不是 R2.1a 支持的 %s"
                    % (index, ruleset.get("pack_id"), PACK_ID))
            entry = entries.get(int(coordinate["year"]))
            if entry is None:
                raise R2InputError("coordinates[%d].year 无已注册规则包" % index)
            if ruleset.get("pack_file") != entry.get("file"):
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_file=%r 与注册表 %r 不符"
                    % (index, ruleset.get("pack_file"), entry.get("file")))
            if ruleset.get("pack_version") != version:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_version=%r 与规则包快照 %r 不符"
                    % (index, ruleset.get("pack_version"), version))
            pack_path = _safe_data_path(data_dir, entry["file"])
            actual = sha256_file(str(pack_path))
            if actual != entry.get("sha256"):
                raise R2ContractError(
                    "随包规则包 %s 字节与 manifest 登记不符" % entry["file"])
            if ruleset.get("pack_sha256") != actual:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_sha256 与真实文件不符" % index)

    # ------------------------------------------------- 事实卡 → 器官 subject
    def subject_payload(self, facts: List[dict]) -> dict:
        """同一事实卡 → 器官 subject（唯一随坐标变化的是 ``year``）。"""
        index = {fact["fact_id"]: fact for fact in facts}
        return {
            "uniform_month": {
                "gross": index["FACT-MONTHLY-GROSS"]["value"],
                "special_deduction": index["FACT-SPECIAL-DEDUCTION"]["value"],
            },
            "month_count": index["FACT-MONTH-COUNT"]["value"],
            "special_additional_claims": [
                {
                    "item": "child_education",
                    "children": index["FACT-CHILD-COUNT"]["value"],
                    "share_ratio": index["FACT-CHILD-SHARE"]["value"],
                },
                {
                    "item": "support_elderly",
                    "only_child": index["FACT-ELDERLY-ONLY-CHILD"]["value"],
                },
            ],
        }

    def apply_coordinate(self, subject: dict, coordinate) -> dict:
        built = {"year": int(coordinate["year"])}
        built.update(subject)
        return built

    def strip_coordinate(self, subject: dict) -> dict:
        body = dict(subject)
        body.pop("year", None)
        return body

    # --------------------------------------------------------- 记录 / 差异映射
    def record_amount(self, rule_id: str, evidence: Any) -> Optional[str]:
        if not isinstance(evidence, dict):
            return None
        if rule_id.startswith("tax.claim:"):
            return money(evidence.get("annual_amount"))
        if rule_id.startswith("tax.month:"):
            return money(evidence.get("withholding"))
        if rule_id in ("tax.result", "tax.settlement"):
            return money(evidence.get("annual_tax"))
        return None

    def calculation(self, finding, amount: Optional[str]) -> dict:
        evidence = finding.evidence if isinstance(finding.evidence, dict) else {}
        rule_id = finding.rule_id
        if amount is None:
            return {
                "formula": "器官记录（本项无金额）",
                "substitution": finding.message or "见器官记录",
                "result": "不适用",
                "rounding": "none",
            }
        if rule_id.startswith("tax.claim:"):
            monthly = money(evidence.get("monthly_amount")) or "-"
            months = evidence.get("months_claimed", "-")
            return {
                "formula": "年额 = 月额 × 月数",
                "substitution": "%s × %s = %s" % (monthly, months, amount),
                "intermediate": [
                    "monthly_amount=%s" % monthly,
                    "months_claimed=%s" % months,
                    "annual_amount=%s" % amount,
                ],
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        if rule_id.startswith("tax.month:"):
            cumulative = money(evidence.get("cumulative_tax")) or "-"
            before = money(evidence.get("withheld_before")) or "-"
            return {
                "formula": "本期应预扣 = 累计应预扣 − 累计已预扣",
                "substitution": "%s − %s = %s" % (cumulative, before, amount),
                "intermediate": [
                    "cumulative_taxable=%s"
                    % (money(evidence.get("cumulative_taxable")) or "-"),
                    "rate=%s" % evidence.get("rate", "-"),
                    "quick_deduction=%s" % evidence.get("quick_deduction", "-"),
                    "cumulative_tax=%s" % cumulative,
                    "withheld_before=%s" % before,
                    "withholding=%s" % amount,
                ],
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        if rule_id == "tax.settlement":
            taxable = money(evidence.get("cumulative_taxable_income")) or "-"
            rate = evidence.get("rate", "-")
            quick = evidence.get("quick_deduction", "-")
            return {
                "formula": "年应纳税额 = 应纳税所得额 × 税率 − 速算扣除数",
                "substitution": "%s × %s − %s = %s" % (taxable, rate, quick, amount),
                "intermediate": [
                    "cumulative_taxable_income=%s" % taxable,
                    "rate=%s" % rate,
                    "quick_deduction=%s" % quick,
                    "annual_tax=%s" % amount,
                ],
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        if rule_id == "tax.result":
            withheld = money(evidence.get("withheld_total")) or "-"
            refund = money(evidence.get("refund_or_owe")) or "-"
            return {
                "formula": "应纳税额 = 已预扣合计 + 应退/应补",
                "substitution": "%s + %s = %s" % (withheld, refund, amount),
                "intermediate": [
                    "withheld_total=%s" % withheld,
                    "annual_tax=%s" % amount,
                    "refund_or_owe=%s" % refund,
                ],
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        return {
            "formula": "器官记录",
            "substitution": finding.message or "见器官记录与条款锚点",
            "result": amount,
            "rounding": "ROUND_HALF_UP",
        }

    def classify(self, primary: dict, contrast: dict,
                 masked: bool) -> Tuple[str, str, str]:
        if masked:
            return ("unchanged", "none",
                    "两侧均因 open blocking pending 未出确定结论；不比较金额差。")
        left = primary.get("amount")
        right = contrast.get("amount")
        if left is not None and right is not None:
            if Decimal(left) == Decimal(right):
                if primary["verdict"] == contrast["verdict"]:
                    return ("unchanged", "none", "两侧金额与结论一致，无差异。")
                return ("conclusion_changed", "none",
                        "两侧金额相同但结论不同：%s → %s。"
                        % (primary["verdict"], contrast["verdict"]))
            delta = money_delta(left, right) or "-"
            if str(primary.get("organ_record_id", "")).startswith("tax.claim:"):
                primary_evidence = primary.get("evidence") or {}
                contrast_evidence = contrast.get("evidence") or {}
                monthly_left = money(primary_evidence.get("monthly_amount")) or left
                monthly_right = money(contrast_evidence.get("monthly_amount")) or right
                return (
                    "rule_parameter_changed",
                    "rule_parameter_changed",
                    "专项附加扣除参数在对照坐标发生变化（%s → %s）；"
                    "同一事实卡下年额由 %s 变为 %s，差 %s。"
                    % (monthly_left, monthly_right, left, right, delta),
                )
            return (
                "downstream_amount_changed",
                "downstream",
                "该记录是上游扣除参数变化的下游金额结果：同一事实卡在对照坐标下"
                "由器官重算，%s → %s，差 %s。" % (left, right, delta),
            )
        return ("unchanged", "none", "至少一侧无金额，不比较金额差。")

    def result_amount(self, report) -> str:
        for finding in report.findings:
            if finding.rule_id == "tax.result":
                evidence = (finding.evidence
                            if isinstance(finding.evidence, dict) else {})
                amount = money(evidence.get("annual_tax"))
                if amount is None:
                    raise R2ContractError("tax.result 缺少可解析的 annual_tax")
                return amount
        raise R2ContractError("income-tax 未产出 tax.result，无法复算年税额")

    def applicability(self, matter: dict) -> dict:
        event = matter["event"]
        primary, contrast = matter["coordinates"]
        return {
            "primary": {
                "adopted": True,
                "selection_reason": (
                    "事项日期 %s 落在 %d 纳税年度；事项地区 %s 与主坐标 region 一致；"
                    "规则包 %s（%s）为事项时点适用的规则包快照，逐条结论以器官"
                    "status 门控为准。"
                    % (event["event_date"], primary["year"], event["region"],
                       primary["ruleset"]["pack_file"],
                       primary["ruleset"]["pack_version"])
                ),
            },
            "contrast": {
                "adopted": False,
                "selection_reason": (
                    "对照坐标 %d/%s 用于展示同一事实卡在另一册规则下的金额与结论差。"
                    % (contrast["year"], contrast["region"])
                ),
                "not_adopted_reason": (
                    "事项日期 %s 不属于 %d 纳税年度（或地区不一致），规则包 %s 对本案"
                    "不适用；该坐标仅作对照，不得用于申报。"
                    % (event["event_date"], contrast["year"],
                       contrast["ruleset"]["pack_file"])
                ),
            },
        }


def _safe_data_path(data_dir: str, file_name: str):
    import os

    target = os.path.abspath(os.path.join(data_dir, file_name))
    root = os.path.abspath(data_dir)
    if os.path.dirname(target) != root:
        raise R2ContractError("规则包文件名越出数据目录：%r" % (file_name,))
    return target


ADAPTER = IncomeTaxAdapter()

__all__ = ["PACK_ID", "ORGAN", "ALLOWED_YEARS", "REQUIRED_FACTS", "ADAPTER",
           "IncomeTaxAdapter"]