"""R2 领域适配器：按 ``matter.coordinates[].ruleset.pack_id`` 分派领域。

R2.2a 口径（``docs/r2-clauseproof-contract.md`` §12、``docs/r2-labor-slice.md``）：

* 两域（``income-tax`` / ``labor-entitlement``）共享 matter / decision / verify
  对象、哈希链、staging 与发布门、聚合退出码；
* **不共享专业规则**：本层只调用注册器官的 ``evaluate(subject, basis)`` 与
  :class:`clauseproof.core.basis.Basis`；领域适配器只做映射——事实卡 → subject、
  坐标门、规则包身份、记录金额/算式/差异/适用性措辞；
* 识别领域只看 ``ruleset.pack_id``：两个坐标必须给出**相同且已注册**的
  ``pack_id``，混用 → 3（不“取第一个坐标的领域”，不跨域混算）；
* 坐标提供地区/年度：``income-tax`` 只提供年度（region 固定 ``CN``），
  ``labor-entitlement`` 提供 ``region_code`` + ``year``；事实卡里不放地区/年度，
  保证 ``facts_sha256`` 跨坐标一致。

新增领域只需继承 :class:`DomainAdapter` 并在 :func:`builtin_adapters` 登记。
"""

from typing import Any, Dict, List, Mapping, Optional, Tuple

from clauseproof.r2.canon import is_safe_id
from clauseproof.r2.errors import R2ContractError, R2InputError

#: 已注册的领域（pack_id = 器官 slug）；顺序固定，便于报错可读。
DOMAIN_IDS = ("income-tax", "labor-entitlement")


def safe_record_key(rule_id: str, separator: str = "-") -> str:
    """器官 ``rule_id`` → 判定书 ``record_key``（safeId）。

    ``separator`` 由领域适配器决定（``income-tax`` 沿用 ``-``，避免既有判定书
    记录身份变化；``labor-entitlement`` 用 ``_``）。
    """
    characters = []
    for character in str(rule_id):
        if character.isascii() and character.isalnum():
            characters.append(character.lower())
        else:
            characters.append(separator)
    key = "".join(characters).strip("-_.")
    for marker in ("--", "__", "-_", "_-"):
        while marker in key:
            key = key.replace(marker, separator)
    if len(key) > 64:
        key = key[:64].rstrip("-_.")
    if not key or not is_safe_id(key):
        key = "record"
    return key


class DomainAdapter:
    """一个领域在 R2 事项层的全部映射；只做映射，不实现专业规则。"""

    #: 领域标识 = 器官 slug（写在 ``ruleset.pack_id``）
    pack_id = ""
    #: 注册表里承载判定内核的器官 slug（``pack.evaluate`` 的唯一入口）
    organ = ""
    #: 该领域器官 ``rule_id`` 的前缀（跨域记录检查用）
    rule_prefix = ""
    #: 具名事实（``(fact_id, kind, unit)``；顺序固定，便于报错可读）
    required_facts: Tuple[Tuple[str, str, Optional[str]], ...] = ()

    # ---------------------------------------------------------------- 输入门
    def check_event(self, event: Mapping) -> None:
        """事项时点/地区的领域门；不合法 → 2。"""
        raise NotImplementedError

    def check_coordinate(self, index: int, coordinate: Mapping,
                         event: Mapping) -> None:
        """单个坐标的领域门（年度/地区取值的合法性）；不合法 → 2。"""
        raise NotImplementedError

    def check_primary(self, event: Mapping, primary: Mapping) -> None:
        """主坐标必须与事项时点/地区一致；不一致 → 2。"""
        raise NotImplementedError

    def require_fact_values(self, facts: List[dict]) -> None:
        """事实完整性门：缺具名事实或 kind/unit 不符 → 2（不得默认值）。"""
        raise NotImplementedError

    def check_basis(self, basis) -> None:
        """条文库必须覆盖本领域要引用的条款；缺条款由 ``Basis`` 抛 2。"""
        return None

    # -------------------------------------------------------------- 规则包身份
    def verify_identities(self, coordinates: List[dict]) -> None:
        """逐坐标核对规则包身份（pack_file / pack_version / pack_sha256）→ 3。"""
        raise NotImplementedError

    def basis_version(self) -> str:
        """条文库版本必须与规则包快照一致（``--basis`` 门）；不符 → 3。"""
        raise NotImplementedError

    # ------------------------------------------------- 事实卡 → 器官 subject
    def subject_payload(self, facts: List[dict]) -> dict:
        """事实卡 → subject 的**纯事实部分**（不含地区/年度）。"""
        raise NotImplementedError

    def apply_coordinate(self, subject: dict, coordinate: Mapping) -> dict:
        """把坐标提供的地区/年度写进 subject（唯一随坐标变化的部分）。"""
        raise NotImplementedError

    def strip_coordinate(self, subject: dict) -> dict:
        """去掉坐标提供字段，用于跨坐标自证。"""
        raise NotImplementedError

    def build_subject(self, facts: List[dict], coordinate: Mapping) -> dict:
        subject = self.subject_payload(facts)
        return self.apply_coordinate(subject, coordinate)

    def assert_same_facts(self, facts: List[dict],
                          coordinates: List[dict]) -> None:
        """自证：主/对照 subject 除坐标字段外逐字段相同，否则 3。"""
        shapes = []
        for coordinate in coordinates:
            shapes.append(self.strip_coordinate(
                self.build_subject(facts, coordinate)))
        for other in shapes[1:]:
            if other != shapes[0]:
                raise R2ContractError(
                    "主/对照 subject 除坐标字段外不一致：事实值被改动")

    # --------------------------------------------------------- 记录 / 差异映射
    def record_key(self, rule_id: str) -> str:
        return safe_record_key(rule_id, separator="-")

    def owns_record(self, organ_record_id: Any) -> bool:
        """该记录是否属于本领域（跨域混入 → 是契约违约）。"""
        return (isinstance(organ_record_id, str)
                and organ_record_id.startswith(self.rule_prefix))

    def record_amount(self, rule_id: str, evidence: Any) -> Optional[str]:
        raise NotImplementedError

    def calculation(self, finding, amount: Optional[str]) -> dict:
        raise NotImplementedError

    def classify(self, primary: dict, contrast: dict,
                 masked: bool) -> Tuple[str, str, str]:
        raise NotImplementedError

    def difference_basis(self, record: dict, coordinate: Mapping,
                         basis) -> dict:
        """差异 ``cause`` 的一侧依据；缺省复用记录自身的条款锚点。"""
        return _copy_basis(record.get("basis_ref"))

    def result_amount(self, report) -> str:
        """坐标级金额（verify 的 ``recomputed_result_amount``）。"""
        raise NotImplementedError

    def applicability(self, matter: dict) -> dict:
        raise NotImplementedError


def _copy_basis(basis_ref: Any) -> dict:
    if not isinstance(basis_ref, dict):
        raise R2ContractError("差异依据缺失：记录没有 basis_ref")
    return {key: value for key, value in basis_ref.items()}


# ---------------------------------------------------------------------------
# 注册表
# ---------------------------------------------------------------------------
_SEALED: Dict[str, DomainAdapter] = {}


def _seal_builtin() -> Dict[str, DomainAdapter]:
    """惰性装配内置适配器（避免与 ``r2.matter`` 的循环导入）。"""
    global _SEALED
    if not _SEALED:
        from clauseproof.r2.adapters import income_tax, labor_entitlement

        adapters = (income_tax.ADAPTER, labor_entitlement.ADAPTER)
        _SEALED = {adapter.pack_id: adapter for adapter in adapters}
        for adapter in adapters:
            if adapter.pack_id not in DOMAIN_IDS:  # pragma: no cover - 编程错误
                raise R2ContractError("领域适配器未在 DOMAIN_IDS 登记：%s"
                                      % adapter.pack_id)
    return _SEALED


def builtin_adapters() -> Dict[str, DomainAdapter]:
    return dict(_seal_builtin())


def get_domain(pack_id: Any) -> DomainAdapter:
    """pack_id → 适配器；未注册 → 3。"""
    adapters = _seal_builtin()
    try:
        return adapters[pack_id]
    except (KeyError, TypeError):
        raise R2ContractError(
            "ruleset.pack_id=%r 不是已注册的领域适配器（允许：%s）"
            % (pack_id, " / ".join(DOMAIN_IDS)))


def shared_pack_id(coordinates: Any) -> str:
    """两个坐标的 ``pack_id`` 必须相同且已注册；否则 3。"""
    if not isinstance(coordinates, list) or len(coordinates) != 2:
        raise R2InputError("coordinates 必须恰好 2 项（[0]=主坐标，[1]=对照坐标）")
    pack_ids = []
    for index, coordinate in enumerate(coordinates):
        if not isinstance(coordinate, dict):
            raise R2InputError("coordinates[%d] 必须是对象" % index)
        ruleset = coordinate.get("ruleset")
        if not isinstance(ruleset, dict):
            raise R2ContractError("coordinates[%d] 缺少 ruleset 身份" % index)
        pack_id = ruleset.get("pack_id")
        if not isinstance(pack_id, str) or not pack_id:
            raise R2ContractError(
                "coordinates[%d].ruleset.pack_id 缺失或不是字符串" % index)
        pack_ids.append(pack_id)
    if pack_ids[0] != pack_ids[1]:
        raise R2ContractError(
            "主/对照坐标 ruleset.pack_id 不一致（%s / %s）：不得跨域混算，"
            "也不得只取第一个坐标的领域" % (pack_ids[0], pack_ids[1]))
    get_domain(pack_ids[0])  # 未注册 → 3
    return pack_ids[0]


def resolve_adapter(obj: Any) -> DomainAdapter:
    """从 matter / 草稿的两坐标 ``pack_id`` 选出唯一领域适配器。"""
    if not isinstance(obj, dict):
        raise R2InputError("matter 必须是 JSON 对象")
    return get_domain(shared_pack_id(obj.get("coordinates")))


__all__ = [
    "DOMAIN_IDS",
    "DomainAdapter",
    "safe_record_key",
    "builtin_adapters",
    "get_domain",
    "shared_pack_id",
    "resolve_adapter",
]