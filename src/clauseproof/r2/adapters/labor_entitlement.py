"""``labor-entitlement`` 领域适配器：R2.2a 第二核心域（经济补偿切片）。

切片边界（``docs/r2-labor-slice.md``）：

* 本切片只接 ``modules=["severance"]``（经济补偿/赔偿金）；``overtime`` /
  ``annual_leave`` / ``double_wage`` 不在本批；
* 坐标提供 **地区 × 年度**（``region_code`` + ``year``）；事实卡里不放地区/年度，
  保证 ``facts_sha256`` 跨坐标一致；
* 规则包身份走 labor 的 ``data/manifest.json``：``pack_version`` 必须等于
  manifest 版本（``2026-10-13``），``pack_file`` 必须是
  ``ruleset-<region>-<year>.json`` 且登记在 manifest，``pack_sha256`` 必须与
  随包文件逐字节一致；
* 未核对（``status=pending``）地区/年度不另建门：由器官自身的 status 门控拒绝
  （``ValueError`` → 聚合退出码 2），本层不得自行放行或补默认值；
* 条文库必须覆盖 ``LCL-40``（N+1 口径）与 ``LCL-47``（差异依据）；缺条款 → 2。
"""

import json
import os
from decimal import Decimal
from typing import Any, Dict, List, Optional, Tuple

from clauseproof.r2.canon import money, money_delta, sha256_file
from clauseproof.r2.domains import DomainAdapter
from clauseproof.r2.errors import R2ContractError, R2InputError

PACK_ID = "labor-entitlement"
ORGAN = "labor-entitlement"
RULE_PREFIX = "labor."

#: 本切片只接经济补偿/赔偿金。
SLICE_MODULES = ("severance",)

#: 经济补偿 N+1 口径的条款锚点（记录级）。
RECORD_CLAUSE = "LCL-40"
#: 差异依据条款（社平工资三倍封顶，第 47 条）。
DIFFERENCE_CLAUSE = "LCL-47"
#: 本切片必须能锚定的条款。
REQUIRED_CLAUSES = (RECORD_CLAUSE, DIFFERENCE_CLAUSE)

_WAGE_IDS = tuple("FACT-WAGE-%02d" % number for number in range(1, 13))

#: 具名事实（顺序固定，便于报错可读）。
REQUIRED_FACTS = (
    (("FACT-HIRE-DATE", "date", None),)
    + (("FACT-TERMINATE-DATE", "date", None),)
    + tuple((fact_id, "amount", "CNY") for fact_id in _WAGE_IDS)
    + (
        ("FACT-WORK-SYSTEM", "text", None),
        ("FACT-SERVICE-YEARS", "text", None),
        ("FACT-CONTRACT-SIGNED", "boolean", None),
        ("FACT-ANNUAL-LEAVE-TAKEN", "text", None),
        ("FACT-TERMINATION-GROUND", "text", None),
        ("FACT-NOTIFIED-30D", "boolean", None),
    )
)

_REGION_CACHE: Optional[Dict[str, dict]] = None


def _pack_registry():
    from importlib import import_module

    return import_module("clauseproof.packs.labor-entitlement.registry")


def _data_dir() -> str:
    return _pack_registry().DATA_DIR


def _manifest() -> dict:
    path = os.path.join(_data_dir(), "manifest.json")
    try:
        with open(path, "r", encoding="utf-8") as handle:
            data = json.load(handle)
    except (OSError, ValueError) as exc:
        raise R2ContractError("labor-entitlement manifest 不可读：%s" % exc)
    if not isinstance(data, dict):
        raise R2ContractError("labor-entitlement manifest 不是 JSON 对象")
    return data


def _regions() -> Dict[str, dict]:
    global _REGION_CACHE
    if _REGION_CACHE is None:
        path = os.path.join(_data_dir(), "regions.json")
        try:
            with open(path, "r", encoding="utf-8") as handle:
                data = json.load(handle)
        except (OSError, ValueError) as exc:
            raise R2ContractError("labor-entitlement regions.json 不可读：%s" % exc)
        _REGION_CACHE = {
            entry["code"]: entry for entry in data.get("regions", ())
            if isinstance(entry, dict) and entry.get("code")
        }
    return _REGION_CACHE


def short_region_name(code: str) -> str:
    """行政区划码 → 简称（``310000`` → 上海）；未登记时退回代码。"""
    entry = _regions().get(code)
    name = (entry or {}).get("name") or code
    for suffix in ("特别行政区", "自治区", "市", "省"):
        if name.endswith(suffix) and len(name) > len(suffix):
            return name[: -len(suffix)]
    return name


def _is_region_code(value: Any) -> bool:
    return (isinstance(value, str) and len(value) == 6
            and value.isdigit())


class LaborEntitlementAdapter(DomainAdapter):
    pack_id = PACK_ID
    organ = ORGAN
    rule_prefix = RULE_PREFIX
    required_facts = REQUIRED_FACTS

    # ---------------------------------------------------------------- 输入门
    def check_event(self, event) -> None:
        region = event.get("region")
        if not region:
            raise R2InputError("缺少事项地区 event.region")
        if not _is_region_code(region):
            raise R2InputError(
                "labor-entitlement 的 event.region 必须是六位行政区划代码，实为 %r"
                % (region,))
        if region not in _regions():
            raise R2InputError(
                "event.region=%r 未在 labor-entitlement 地区主数据登记" % (region,))

    def check_coordinate(self, index, coordinate, event) -> None:
        year = coordinate.get("year")
        if not isinstance(year, int) or isinstance(year, bool):
            raise R2InputError("coordinates[%d].year 必须是整数" % index)
        region = coordinate.get("region")
        if not _is_region_code(region):
            raise R2InputError(
                "coordinates[%d].region=%r 必须是六位行政区划代码" % (index, region))
        if region not in _regions():
            raise R2InputError(
                "coordinates[%d].region=%r 未在 labor-entitlement 地区主数据登记"
                % (index, region))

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
            raise R2InputError(
                "事实卡缺少 labor-entitlement 必需事实：%s（缺证不得默认值）"
                % ", ".join(missing))
        for name, kind, unit in REQUIRED_FACTS:
            fact = index[name]
            if fact.get("kind") != kind:
                raise R2InputError("事实 %s 的 kind 应为 %s，实为 %r"
                                   % (name, kind, fact.get("kind")))
            if unit is not None and fact.get("unit") != unit:
                raise R2InputError("事实 %s 的 unit 应为 %s，实为 %r"
                                   % (name, unit, fact.get("unit")))

    def check_basis(self, basis) -> None:
        for clause_id in REQUIRED_CLAUSES:
            basis.anchor(clause_id)  # 缺条款 → BasisMissing（聚合退出码 2）

    # -------------------------------------------------------------- 规则包身份
    def basis_version(self) -> str:
        return _pack_registry().VERSION

    def verify_identities(self, coordinates: List[dict]) -> None:
        manifest = _manifest()
        version = manifest.get("version")
        files = manifest.get("files") or {}
        data_dir = _data_dir()
        for index, coordinate in enumerate(coordinates):
            ruleset = coordinate.get("ruleset")
            if not isinstance(ruleset, dict):
                raise R2ContractError("coordinates[%d] 缺少 ruleset 身份" % index)
            if ruleset.get("pack_id") != PACK_ID:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_id=%r 不是 %s"
                    % (index, ruleset.get("pack_id"), PACK_ID))
            expected = "ruleset-%s-%d.json" % (
                coordinate.get("region"), int(coordinate["year"]))
            if expected not in files:
                raise R2InputError(
                    "coordinates[%d] region/year 无已注册规则包（%s）"
                    % (index, expected))
            if ruleset.get("pack_file") != expected:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_file=%r 与地区×年度规则包 %r 不符"
                    % (index, ruleset.get("pack_file"), expected))
            if ruleset.get("pack_version") != version:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_version=%r 与规则包快照 %r 不符"
                    % (index, ruleset.get("pack_version"), version))
            pack_path = _safe_data_path(data_dir, expected)
            actual = sha256_file(pack_path)
            if actual != files[expected].get("sha256"):
                raise R2ContractError(
                    "随包规则包 %s 字节与 manifest 登记不符" % expected)
            if ruleset.get("pack_sha256") != actual:
                raise R2ContractError(
                    "coordinates[%d].ruleset.pack_sha256 与真实文件不符" % index)

    # ------------------------------------------------- 事实卡 → 器官 subject
    def subject_payload(self, facts: List[dict]) -> dict:
        index = {fact["fact_id"]: fact for fact in facts}
        return {
            "employment": {
                "hire_date": index["FACT-HIRE-DATE"]["value"],
                "terminate_date": index["FACT-TERMINATE-DATE"]["value"],
                "monthly_wages": [index[fact_id]["value"] for fact_id in _WAGE_IDS],
                "work_system": index["FACT-WORK-SYSTEM"]["value"],
                "cumulative_service_years": index["FACT-SERVICE-YEARS"]["value"],
                "contract_signed": index["FACT-CONTRACT-SIGNED"]["value"],
                "annual_leave_taken_days": index["FACT-ANNUAL-LEAVE-TAKEN"]["value"],
            },
            "termination": {
                "ground": index["FACT-TERMINATION-GROUND"]["value"],
                "notified_30d_in_advance": index["FACT-NOTIFIED-30D"]["value"],
            },
            "modules": list(SLICE_MODULES),
        }

    def apply_coordinate(self, subject: dict, coordinate) -> dict:
        built = {
            "employment": dict(subject["employment"]),
            "termination": dict(subject["termination"]),
            "modules": list(subject["modules"]),
        }
        built["employment"]["region_code"] = coordinate["region"]
        built["employment"]["year"] = int(coordinate["year"])
        return built

    def strip_coordinate(self, subject: dict) -> dict:
        employment = dict(subject.get("employment") or {})
        employment.pop("region_code", None)
        employment.pop("year", None)
        body = dict(subject)
        body["employment"] = employment
        return body

    # --------------------------------------------------------- 记录 / 差异映射
    def record_key(self, rule_id: str) -> str:
        from clauseproof.r2.domains import safe_record_key

        return safe_record_key(rule_id, separator="_")

    def record_amount(self, rule_id: str, evidence: Any) -> Optional[str]:
        if not isinstance(evidence, dict):
            return None
        if rule_id.startswith(RULE_PREFIX):
            return money(evidence.get("amount"))
        return None

    def calculation(self, finding, amount: Optional[str]) -> dict:
        evidence = finding.evidence if isinstance(finding.evidence, dict) else {}
        if amount is None:
            return {
                "formula": "器官记录（本项无金额）",
                "substitution": finding.message or "见器官记录",
                "result": "不适用",
                "rounding": "none",
            }
        formula = str(evidence.get("formula") or "-")
        base = money(evidence.get("basis_wage")) or "-"
        years = str(evidence.get("years_used", "-"))
        intermediate = [
            "formula=%s" % formula,
            "monthly_wage_avg=%s" % (money(evidence.get("monthly_wage_avg")) or "-"),
            "basis_wage=%s" % base,
            "years_used=%s" % years,
            "cap_applied=%s" % evidence.get("cap_applied", "-"),
        ]
        extra = _residual(amount, base, years)
        if formula == "N+1":
            return {
                "formula": "经济补偿 = 封顶后基数 × 工作年限 + 代通知金（上一个月工资）",
                "substitution": "%s × %s + %s = %s" % (base, years, extra, amount),
                "intermediate": intermediate + ["notice_pay=%s" % extra],
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        if formula == "N":
            return {
                "formula": "经济补偿 = 封顶后基数 × 工作年限",
                "substitution": "%s × %s = %s" % (base, years, amount),
                "intermediate": intermediate,
                "result": amount,
                "rounding": "ROUND_HALF_UP",
            }
        if formula == "2N":
            return {
                "formula": "赔偿金 = 封顶后基数 × 工作年限 × 赔偿金倍数",
                "substitution": "%s × %s × 2 = %s" % (base, years, amount),
                "intermediate": intermediate,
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
            primary_evidence = primary.get("evidence") or {}
            contrast_evidence = contrast.get("evidence") or {}
            base_left = money(primary_evidence.get("basis_wage")) or left
            base_right = money(contrast_evidence.get("basis_wage")) or right
            years = str(primary_evidence.get("years_used")
                        or contrast_evidence.get("years_used") or "-")
            base_delta = money_delta(base_left, base_right) or "-"
            return (
                "downstream_amount_changed",
                "rule_parameter_changed",
                "社平工资三倍封顶基数不同：主坐标封顶基数 %s 元、对照坐标封顶基数 "
                "%s 元（两地社平工资 × 3 倍封顶，非输入事实被改动）；同一事实卡下"
                "工作年限 %s 年不变，经济补偿由 %s 元变为 %s 元"
                "（delta = contrast − primary = %s 元；封顶基数差 %s × %s 年）。"
                % (base_left, base_right, years, left, right, delta,
                   base_delta, years),
            )
        return ("unchanged", "none", "至少一侧无金额，不比较金额差。")

    def difference_basis(self, record: dict, coordinate, basis) -> dict:
        """差异依据：第 47 条（社平工资三倍封顶）+ 该坐标的规则包身份。

        ``basisRef`` 不允许多余字段（schema ``additionalProperties=false``），
        因此规则包身份写进 ``path``（溯源串），不伪造字段。
        """
        anchor = basis.anchor(DIFFERENCE_CLAUSE)
        ruleset = coordinate.get("ruleset") or {}
        ref = {
            "clause_id": anchor.clause_id,
            "path": "%s；规则包 %s（pack_version=%s，pack_sha256=%s）" % (
                anchor.path,
                ruleset.get("pack_file"),
                ruleset.get("pack_version"),
                ruleset.get("pack_sha256"),
            ),
            "version": anchor.version,
            "status": "verified",
        }
        if anchor.quote:
            ref["quote"] = anchor.quote
        return ref

    def result_amount(self, report) -> str:
        for finding in report.findings:
            if finding.rule_id == RULE_PREFIX + "severance":
                evidence = (finding.evidence
                            if isinstance(finding.evidence, dict) else {})
                amount = money(evidence.get("amount"))
                if amount is None:
                    raise R2ContractError("labor.severance 缺少可解析的 amount")
                return amount
        raise R2ContractError(
            "labor-entitlement 未产出 labor.severance，无法复算经济补偿")

    def applicability(self, matter: dict) -> dict:
        event = matter["event"]
        primary, contrast = matter["coordinates"]
        event_region = short_region_name(event["region"])
        contrast_region = short_region_name(contrast["region"])
        return {
            "primary": {
                "adopted": True,
                "selection_reason": (
                    "事项日期 %s 落在 %d 年度；事项地区 %s 与主坐标 region 一致；"
                    "规则包 %s（%s）为该地区×年度的随包参数包快照，逐条结论以"
                    "器官 status 门控为准。"
                    % (event["event_date"], primary["year"], event_region,
                       primary["ruleset"]["pack_file"],
                       primary["ruleset"]["pack_version"])
                ),
            },
            "contrast": {
                "adopted": False,
                "selection_reason": (
                    "对照坐标 %d/%s 用于展示同一事实卡在另一地区参数包下的金额差。"
                    % (contrast["year"], contrast_region)
                ),
                "not_adopted_reason": (
                    "%s坐标仅作地区对照，不适用于%s事件（事项日期 %s，事件地区 %s）；"
                    "规则包 %s 对本案不适用，该坐标不得用于本案结论。"
                    % (contrast_region, event_region, event["event_date"],
                       event["region"], contrast["ruleset"]["pack_file"])
                ),
            },
        }


def _residual(amount: str, base: str, years: str) -> str:
    """``amount − base × years``（展示代通知金余项；不可解析时退回 ``-``）。"""
    try:
        return money(Decimal(amount) - Decimal(base) * Decimal(years)) or "-"
    except (ArithmeticError, ValueError):
        return "-"


def _safe_data_path(data_dir: str, file_name: str) -> str:
    target = os.path.abspath(os.path.join(data_dir, file_name))
    root = os.path.abspath(data_dir)
    if os.path.dirname(target) != root:
        raise R2ContractError("规则包文件名越出数据目录：%r" % (file_name,))
    return target


ADAPTER = LaborEntitlementAdapter()

__all__ = [
    "PACK_ID",
    "ORGAN",
    "SLICE_MODULES",
    "RECORD_CLAUSE",
    "DIFFERENCE_CLAUSE",
    "REQUIRED_CLAUSES",
    "REQUIRED_FACTS",
    "ADAPTER",
    "LaborEntitlementAdapter",
    "short_region_name",
]