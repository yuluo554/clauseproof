//! Organ \`ghg-ledger\` — 1:1 port of legacy \`src/clauseproof/packs/ghg-ledger/\`
//! (registry + engine + rules + calc + quota + __init__).

use clauseproof_core::basis::{Basis, Clause};
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pydec::PyDec;
use clauseproof_core::pyutil::py_strip;
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const VERSION: &str = "2026-10-13";
const SLUG: &str = "ghg-ledger";
const C_THREE_AXIS: &str = "contract:three-axis";
const C_GATE: &str = "contract:status-gate";
const C_BOUNDARY: &str = "contract:boundary";
const C_FACTOR_PRIORITY: &str = "contract:factor-priority";
const C_QUALITY: &str = "contract:quality-checks";
const C_QUOTA: &str = "contract:quota-methods";

const RULE_GATE: &str = "ghg.gate";
const RULE_SOURCE: &str = "ghg.source";
const RULE_LINE: &str = "ghg.line";
const RULE_BOUNDARY_DIFF: &str = "ghg.boundary_diff";
const RULE_QUALITY: &str = "ghg.quality";
const RULE_QUALITY_SKIP: &str = "ghg.quality_skipped";
const RULE_QUOTA: &str = "ghg.quota";
const RULE_RESULT: &str = "ghg.result";

const ALL_SCOPES: [&str; 3] = ["calc", "check", "quota"];
const PER_SEPARATOR: &str = "_per_";
const UNIT_EMISSION: &str = "tCO2e";
const FACTOR_PLACES: usize = 6;
const OUTPUT_PLACES: usize = 3;
const QUOTA_PLACES: usize = 3;
const RATIO_PLACES: i32 = 2;
const PERCENT: i64 = 100;

// ------------------------------------------------------------------ helpers

fn gerr(msg: impl Into<String>) -> OrganError {
    OrganError::input("GhgError", msg)
}

fn empty_obj() -> &'static JsonValue {
    static E: OnceLock<JsonValue> = OnceLock::new();
    E.get_or_init(|| JsonValue::Object(vec![]))
}

fn or_empty(v: Option<&JsonValue>) -> &JsonValue {
    match v {
        Some(x) if x.truthy() => x,
        _ => empty_obj(),
    }
}

fn list_repr(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| py_repr_str(s)).collect();
    format!("[{}]", parts.join(", "))
}

fn repr_opt(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(x) => x.py_repr(),
    }
}

fn str_opt(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(x) => py_str(x),
    }
}

fn opt_str(v: Option<&JsonValue>) -> Option<String> {
    match v {
        None | Some(JsonValue::Null) => None,
        Some(x) => Some(py_str(x)),
    }
}

fn or_dash(v: Option<&JsonValue>) -> String {
    match v {
        Some(x) if x.truthy() => py_str(x),
        _ => "-".to_string(),
    }
}

fn plain_dec(d: &PyDec) -> String {
    let text = d.to_fixed();
    if text.contains('.') {
        let t = text.trim_end_matches('0').trim_end_matches('.');
        t.to_string()
    } else {
        text
    }
}

fn quantize(value: &PyDec, places: usize, half_up: bool) -> PyDec {
    value
        .quantize_exp(-(places as i32), half_up)
        .expect("quantize")
}

fn to_text(value: &PyDec, places: usize) -> String {
    let q = quantize(value, places, true);
    let text = q.to_fixed();
    let stripped = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    if stripped.is_empty() {
        "0".to_string()
    } else {
        stripped
    }
}

fn ratio_text(value: &PyDec) -> String {
    let percent = value.mul(&PyDec::from_i64(PERCENT));
    let q = percent
        .quantize_exp(-RATIO_PLACES, false)
        .expect("quantize");
    format!("{}%", plain_dec(&q))
}

fn as_dec(v: &JsonValue) -> Result<PyDec, OrganError> {
    match v {
        JsonValue::Null => Err(gerr(format!("不可计算的值类型：{}", v.type_name()))),
        JsonValue::Bool(_) => Err(gerr("bool 不是合法数值输入")),
        JsonValue::Int(i) => Ok(PyDec::from_i64(*i)),
        JsonValue::BigInt(s) => {
            PyDec::parse(s).ok_or_else(|| gerr(format!("无法解析为 Decimal：{}", s)))
        }
        JsonValue::Float(_) => Err(gerr(
            "禁止 float 进入计算路径；请用字符串或 Decimal 表达数值",
        )),
        JsonValue::Str(s) => PyDec::parse(py_strip(s))
            .ok_or_else(|| gerr(format!("无法解析为 Decimal：{}", py_repr_str(s)))),
        JsonValue::Array(_) | JsonValue::Object(_) => {
            Err(gerr(format!("不可计算的值类型：{}", v.type_name())))
        }
    }
}

fn as_dec_str(s: &str) -> Result<PyDec, OrganError> {
    PyDec::parse(py_strip(s)).ok_or_else(|| gerr(format!("无法解析为 Decimal：{}", py_repr_str(s))))
}

fn obj_has(v: &JsonValue, k: &str) -> bool {
    v.as_object()
        .is_some_and(|pairs| pairs.iter().any(|(key, _)| key == k))
}

// ------------------------------------------------------------------ coordinates

#[derive(Clone, Debug, PartialEq, Eq)]
struct Coord {
    standard: String,
    year: i64,
    industry: String,
}

impl Coord {
    fn key(&self) -> String {
        format!("{}/{}/{}", self.standard, self.year, self.industry)
    }
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("standard", JsonValue::str(self.standard.clone())),
            ("year", JsonValue::Int(self.year)),
            ("industry", JsonValue::str(self.industry.clone())),
        ])
    }
}

fn py_int_json(v: Option<&JsonValue>) -> Option<i64> {
    match v {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Bool(b)) => Some(if *b { 1 } else { 0 }),
        Some(JsonValue::Int(i)) => Some(*i),
        Some(JsonValue::BigInt(s)) => s.trim().parse::<i64>().ok(),
        Some(JsonValue::Float(f)) => {
            if f.is_finite() {
                Some(f.trunc() as i64)
            } else {
                None
            }
        }
        Some(JsonValue::Str(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn coord_from(
    standard: Option<&JsonValue>,
    year: Option<&JsonValue>,
    industry: Option<&JsonValue>,
) -> Result<Coord, OrganError> {
    let std_truthy = standard.is_some_and(|v| v.truthy());
    let ind_truthy = industry.is_some_and(|v| v.truthy());
    if !std_truthy || !ind_truthy {
        return Err(gerr(format!(
            "坐标字段不得为空：{}/{}/{}",
            repr_opt(standard),
            repr_opt(year),
            repr_opt(industry)
        )));
    }
    let Some(year_int) = py_int_json(year) else {
        return Err(gerr(format!("年度必须为整数：{}", repr_opt(year))));
    };
    Ok(Coord {
        standard: py_str(standard.unwrap()),
        year: year_int,
        industry: py_str(industry.unwrap()),
    })
}

fn looks_like_standard(text: &str) -> bool {
    if !text.contains('-') {
        return false;
    }
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    let is_lower =
        text.chars().any(|c| c.is_lowercase()) && !text.chars().any(|c| c.is_uppercase());
    has_digit && is_lower
}

// ------------------------------------------------------------------ data

struct GhgData {
    manifest: &'static JsonValue,
    packs: BTreeMap<String, JsonValue>,
    units: &'static JsonValue,
}

fn normalize_pack(v: &JsonValue) -> JsonValue {
    match v {
        JsonValue::Float(f) => JsonValue::Str(format!("{:?}", f)),
        JsonValue::Array(items) => JsonValue::Array(items.iter().map(normalize_pack).collect()),
        JsonValue::Object(pairs) => JsonValue::Object(
            pairs
                .iter()
                .map(|(k, x)| (k.clone(), normalize_pack(x)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn ghg_data() -> &'static GhgData {
    static D: OnceLock<GhgData> = OnceLock::new();
    D.get_or_init(|| {
        let manifest = data::json_static(SLUG, "manifest.json");
        let mut packs = BTreeMap::new();
        if let Some(items) = manifest.get("coordinates").and_then(|v| v.as_array()) {
            for item in items {
                let standard = py_str(item.get("standard").unwrap_or(&JsonValue::Null));
                let year = py_str(item.get("year").unwrap_or(&JsonValue::Null));
                let industry = py_str(item.get("industry").unwrap_or(&JsonValue::Null));
                let file = item.get("file").and_then(|v| v.as_str()).unwrap_or("");
                let key = format!("{}/{}/{}", standard, year, industry);
                let doc = normalize_pack(data::json_static(SLUG, file));
                packs.insert(key, doc);
            }
        }
        let units_src = data::json_static(SLUG, "units.json");
        let units_norm: &'static JsonValue = Box::leak(Box::new(normalize_pack(units_src)));
        GhgData {
            manifest,
            packs,
            units: units_norm,
        }
    })
}

// ------------------------------------------------------------------ rules index

const SCOPE_BLOCKS: [(&str, &[&str]); 3] = [
    ("calc", &["standard", "boundary", "engine", "factors"]),
    ("quota", &["quota"]),
    ("check", &["quality"]),
];

struct RulesIndex {
    data: &'static GhgData,
    by_key: BTreeMap<String, JsonValue>,
}

fn iter_entries<'a>(node: &'a JsonValue, path: &str, out: &mut Vec<(String, &'a JsonValue)>) {
    if let Some(pairs) = node.as_object() {
        if pairs.iter().any(|(k, _)| k == "status") {
            out.push((path.to_string(), node));
        }
        let mut keys: Vec<&String> = pairs.iter().map(|(k, _)| k).collect();
        keys.sort();
        for k in keys {
            let child = node.get(k).unwrap();
            if child.as_object().is_some() || child.as_array().is_some() {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{}.{}", path, k)
                };
                iter_entries(child, &p, out);
            }
        }
    } else if let Some(items) = node.as_array() {
        for (idx, child) in items.iter().enumerate() {
            if child.as_object().is_some() || child.as_array().is_some() {
                iter_entries(child, &format!("{}[{}]", path, idx), out);
            }
        }
    }
}

fn scoped_entries<'a>(pack: &'a JsonValue, scope: Option<&str>) -> Vec<(String, &'a JsonValue)> {
    let mut out = Vec::new();
    let Some(pairs) = pack.as_object() else {
        return out;
    };
    let top_keys: Option<&[&str]> = scope.map(|s| {
        SCOPE_BLOCKS
            .iter()
            .find(|(k, _)| *k == s)
            .map(|(_, v)| *v)
            .unwrap_or(&[])
    });
    let mut keys: Vec<&String> = pairs.iter().map(|(k, _)| k).collect();
    keys.sort();
    for key in keys {
        if let Some(tk) = top_keys {
            if !tk.contains(&key.as_str()) {
                continue;
            }
        }
        let child = pack.get(key).unwrap();
        if child.as_object().is_some() || child.as_array().is_some() {
            iter_entries(child, key, &mut out);
        }
    }
    out
}

fn entry_is_effective(node: &JsonValue) -> bool {
    let status = node.get("status").and_then(|v| v.as_str());
    if status == Some("input_required") {
        return true;
    }
    if status != Some("verified") {
        return false;
    }
    if node.get("value").is_some_and(|v| v.is_null()) {
        return false;
    }
    true
}

fn entry_label(path: &str, node: &JsonValue) -> String {
    if let Some(id) = node.get("id") {
        if id.truthy() {
            return py_str(id);
        }
    }
    if !path.is_empty() {
        return path.to_string();
    }
    "<anonymous>".to_string()
}

impl RulesIndex {
    fn new(data: &'static GhgData) -> RulesIndex {
        let mut by_key = BTreeMap::new();
        for key in data.packs.keys() {
            by_key.insert(key.clone(), JsonValue::Null);
        }
        RulesIndex { data, by_key }
    }

    fn has(&self, coord: &Coord) -> bool {
        self.by_key.contains_key(&coord.key())
    }

    fn require(&self, coord: Coord) -> Result<Coord, OrganError> {
        if !self.has(&coord) {
            return Err(gerr(format!(
                "坐标不存在于规则空间：{}（可用坐标见 manifest）",
                coord.key()
            )));
        }
        Ok(coord)
    }

    fn resolve(&self, standard: &str, year: i64, industry: &str) -> Result<Coord, OrganError> {
        self.require(Coord {
            standard: standard.to_string(),
            year,
            industry: industry.to_string(),
        })
    }

    fn standards(&self) -> Vec<String> {
        self.data
            .manifest
            .get("standards")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(py_str).collect())
            .unwrap_or_default()
    }

    fn pack(&self, coord: &Coord) -> Result<&'static JsonValue, OrganError> {
        let key = coord.key();
        if !self.has(coord) {
            return Err(gerr(format!(
                "坐标不存在于规则空间：{}（可用坐标见 manifest）",
                key
            )));
        }
        match self.data.packs.get(&key) {
            Some(p) => Ok(p),
            None => Err(gerr(format!("规则包文件缺失：{}", key))),
        }
    }

    fn effective_ruleset(
        &self,
        coord: &Coord,
        scope: &str,
    ) -> Result<&'static JsonValue, OrganError> {
        let key = coord.key();
        let pack = self.pack(coord)?;
        let schema = pack.get("schema").and_then(|v| v.as_str());
        if schema != Some("ghg-ruleset/v1") {
            return Err(gerr(format!(
                "规则包 {} schema 不受支持：{}",
                key,
                repr_opt(pack.get("schema"))
            )));
        }
        let declared = or_empty(pack.get("coordinate"));
        let declared_coord = coord_from(
            declared.get("standard"),
            declared.get("year"),
            declared.get("industry"),
        )?;
        if &declared_coord != coord {
            return Err(gerr(format!(
                "规则包 {} 内声明的坐标与索引不一致：{}",
                key,
                declared.py_repr()
            )));
        }
        let mut blocked: Vec<String> = Vec::new();
        for (path, node) in scoped_entries(pack, Some(scope)) {
            if !entry_is_effective(node) {
                blocked.push(entry_label(&path, node));
            }
        }
        if !blocked.is_empty() {
            blocked.sort();
            let sample = blocked
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            let more = if blocked.len() <= 5 {
                String::new()
            } else {
                format!("（等 {} 项）", blocked.len())
            };
            return Err(gerr(format!(
                "规则包 {} 存在未核对条目，已拒绝进入计算路径：{}{}",
                key, sample, more
            )));
        }
        Ok(pack)
    }

    fn gate_report(&self, coord: &Coord, scope: Option<&str>) -> Result<JsonValue, OrganError> {
        let pack = self.pack(coord)?;
        let mut pending: Vec<JsonValue> = Vec::new();
        for (path, node) in scoped_entries(pack, scope) {
            if !entry_is_effective(node) {
                pending.push(JsonValue::obj(vec![
                    ("entry", JsonValue::str(entry_label(&path, node))),
                    ("path", JsonValue::str(path.clone())),
                    (
                        "status",
                        node.get("status").cloned().unwrap_or(JsonValue::Null),
                    ),
                ]));
            }
        }
        let count = pending.len();
        Ok(JsonValue::obj(vec![
            ("coordinate", JsonValue::str(coord.key())),
            ("scope", JsonValue::str(scope.unwrap_or("all"))),
            ("effective", JsonValue::Bool(count == 0)),
            ("pending_count", JsonValue::Int(count as i64)),
            ("pending", JsonValue::Array(pending)),
        ]))
    }
}

fn detect_mixed_coordinates(payload: &JsonValue) -> Result<Vec<JsonValue>, OrganError> {
    fn visit(node: &JsonValue, found: &mut BTreeMap<String, JsonValue>) {
        match node {
            JsonValue::Object(pairs) => {
                if obj_has(node, "standard") && obj_has(node, "year") && obj_has(node, "industry") {
                    if let Ok(coord) =
                        coord_from(node.get("standard"), node.get("year"), node.get("industry"))
                    {
                        found.entry(coord.key()).or_insert_with(|| node.clone());
                    }
                }
                let mut keys: Vec<&String> = pairs.iter().map(|(k, _)| k).collect();
                keys.sort();
                for k in keys {
                    visit(node.get(k).unwrap(), found);
                }
            }
            JsonValue::Array(items) => {
                for item in items {
                    visit(item, found);
                }
            }
            JsonValue::Str(text) => {
                let parts: Vec<&str> = text.split('/').collect();
                if parts.len() == 3 && parts.iter().all(|p| !p.is_empty()) {
                    let s_val = JsonValue::str(parts[0].to_string());
                    let yr = py_int_json(Some(&JsonValue::str(parts[1].to_string())));
                    let y_json = match yr {
                        Some(y) => JsonValue::Int(y),
                        None => JsonValue::str(parts[1].to_string()),
                    };
                    let i_val = JsonValue::str(parts[2].to_string());
                    if let Ok(coord) = coord_from(Some(&s_val), Some(&y_json), Some(&i_val)) {
                        if !coord.standard.is_empty() && looks_like_standard(&coord.standard) {
                            found.entry(coord.key()).or_insert_with(|| node.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut found: BTreeMap<String, JsonValue> = BTreeMap::new();
    visit(payload, &mut found);
    if found.len() > 1 {
        let keys: Vec<String> = found.keys().cloned().collect();
        return Err(gerr(format!(
            "输入包含多个规则包坐标（跨坐标混算被拒）：{}",
            keys.join("、")
        )));
    }
    Ok(found.into_values().collect())
}

fn parse_coordinate(raw: &JsonValue, index: &RulesIndex) -> Result<Coord, OrganError> {
    let coord = if raw.as_object().is_some() {
        coord_from(raw.get("standard"), raw.get("year"), raw.get("industry"))?
    } else if let Some(text) = raw.as_str() {
        let parts: Vec<&str> = text.split('/').collect();
        if parts.len() != 3 {
            return Err(gerr(format!("坐标字符串应形如 a/b/c：{}", raw.py_repr())));
        }
        let s_val = JsonValue::str(parts[0].to_string());
        let y_int = py_int_json(Some(&JsonValue::str(parts[1].to_string())));
        let y_json = match y_int {
            Some(y) => JsonValue::Int(y),
            None => JsonValue::str(parts[1].to_string()),
        };
        let i_val = JsonValue::str(parts[2].to_string());
        coord_from(Some(&s_val), Some(&y_json), Some(&i_val))?
    } else {
        return Err(gerr(format!(
            "坐标必须是对象或 a/b/c 字符串：{}",
            raw.py_repr()
        )));
    };
    index.require(coord)
}

fn parse_payload_coordinate(payload: &JsonValue, index: &RulesIndex) -> Result<Coord, OrganError> {
    let coords = detect_mixed_coordinates(payload)?;
    if coords.is_empty() {
        return Err(gerr("输入未声明规则包坐标（需要 standard/year/industry）"));
    }
    parse_coordinate(&coords[0], index)
}

// ------------------------------------------------------------------ units

struct UnitTable {
    dims: JsonValue,
    dim_of: BTreeMap<String, String>,
    factor: BTreeMap<String, PyDec>,
}

impl UnitTable {
    fn new(raw: &JsonValue) -> Result<UnitTable, OrganError> {
        let mut dim_of: BTreeMap<String, String> = BTreeMap::new();
        let mut factor: BTreeMap<String, PyDec> = BTreeMap::new();
        let dims = raw.get("dimensions").cloned().unwrap_or(JsonValue::Null);
        if let Some(dim_pairs) = dims.as_object() {
            for (dimension, spec) in dim_pairs {
                let base = spec.get("base").and_then(|v| v.as_str()).unwrap_or("");
                if let Some(units) = spec.get("units").and_then(|v| v.as_object()) {
                    for (unit, fv) in units {
                        if dim_of.contains_key(unit) {
                            return Err(gerr(format!("单位在多个量纲中重复定义：{}", unit)));
                        }
                        let dec = as_dec(fv)?;
                        dim_of.insert(unit.clone(), dimension.clone());
                        factor.insert(unit.clone(), dec);
                    }
                }
                if factor.get(base) != Some(&PyDec::from_i64(1)) {
                    return Err(gerr(format!(
                        "量纲 {} 的基准单位 {} 换算因子必须为 1",
                        dimension, base
                    )));
                }
            }
        }
        Ok(UnitTable {
            dims,
            dim_of,
            factor,
        })
    }

    fn known(&self, unit: &str) -> bool {
        self.dim_of.contains_key(unit)
    }

    fn dimension_of(&self, unit: &str) -> Result<&str, OrganError> {
        self.dim_of
            .get(unit)
            .map(|s| s.as_str())
            .ok_or_else(|| gerr(format!("未知单位：{}", unit)))
    }

    fn scale(&self, unit: &str) -> Result<&PyDec, OrganError> {
        self.factor
            .get(unit)
            .ok_or_else(|| gerr(format!("未知单位：{}", unit)))
    }

    fn base_of(&self, unit: &str) -> Result<String, OrganError> {
        let dim = self.dimension_of(unit)?.to_string();
        let base = self
            .dims
            .get(&dim)
            .and_then(|spec| spec.get("base"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(base)
    }

    fn convert(&self, value: &PyDec, from_unit: &str, to_unit: &str) -> Result<PyDec, OrganError> {
        let dim_from = self.dimension_of(from_unit)?.to_string();
        let dim_to = self.dimension_of(to_unit)?.to_string();
        if dim_from != dim_to {
            return Err(gerr(format!(
                "量纲不一致，禁止换算：{}({}) → {}({})",
                from_unit, dim_from, to_unit, dim_to
            )));
        }
        let base_value = value.mul(self.scale(from_unit)?);
        Ok(base_value
            .div(self.scale(to_unit)?)
            .expect("nonzero unit factor"))
    }
}

fn is_dimensionless(unit: Option<&str>) -> bool {
    matches!(unit, None | Some("") | Some("1"))
}

fn split_compound_unit(unit: Option<&str>) -> (Option<&str>, Option<&str>) {
    match unit {
        None => (None, None),
        Some(u) if !u.is_empty() && u.contains(PER_SEPARATOR) => {
            let (a, b) = u.split_once(PER_SEPARATOR).unwrap();
            (
                if a.is_empty() { None } else { Some(a) },
                if b.is_empty() { None } else { Some(b) },
            )
        }
        Some(u) => (if u.is_empty() { None } else { Some(u) }, None),
    }
}

struct UnitChain<'a> {
    units: &'a UnitTable,
    steps: Vec<JsonValue>,
}

impl<'a> UnitChain<'a> {
    fn new(units: &'a UnitTable) -> UnitChain<'a> {
        UnitChain {
            units,
            steps: Vec::new(),
        }
    }

    fn activity_to_base(
        &mut self,
        value: &PyDec,
        unit: Option<String>,
    ) -> Result<(PyDec, Option<String>), OrganError> {
        let value = value.clone();
        if is_dimensionless(unit.as_deref()) {
            return Ok((value, unit));
        }
        let unit_s = unit.clone().unwrap();
        let _dim = self.units.dimension_of(&unit_s)?.to_string();
        let base = self.units.base_of(&unit_s)?;
        if unit_s == base {
            return Ok((value, Some(base)));
        }
        let converted = self.units.convert(&value, &unit_s, &base)?;
        let scale = self
            .units
            .scale(&unit_s)?
            .div(self.units.scale(&base)?)
            .expect("div");
        self.steps.push(JsonValue::obj(vec![
            ("target", JsonValue::str("activity")),
            ("from_unit", JsonValue::str(unit_s.clone())),
            ("to_unit", JsonValue::str(base.clone())),
            ("scale", JsonValue::str(scale.to_py_str())),
        ]));
        Ok((converted, Some(base)))
    }

    fn factor_to_base(
        &mut self,
        value: &PyDec,
        unit: Option<&str>,
        activity_base: Option<&str>,
    ) -> Result<(PyDec, String), OrganError> {
        let (numerator, denominator) = split_compound_unit(unit);
        let emission_unit = numerator.unwrap_or(UNIT_EMISSION).to_string();
        let Some(den) = denominator else {
            return Ok((value.clone(), emission_unit));
        };
        if !self.units.known(den) {
            return Err(gerr(format!(
                "因子单位的分母未知：{}（因子单位 {}）",
                den,
                unit.unwrap_or("None")
            )));
        }
        if is_dimensionless(activity_base) {
            return Err(gerr(format!(
                "活动数据无单位，无法换算因子 {}（因子分母 {}）",
                unit.unwrap_or("None"),
                den
            )));
        }
        let act_base = activity_base.unwrap();
        if self.units.dimension_of(den)? != self.units.dimension_of(act_base)? {
            return Err(gerr(format!(
                "因子分母与活动数据量纲不一致：{}({}) vs {}({})",
                den,
                self.units.dimension_of(den)?,
                act_base,
                self.units.dimension_of(act_base)?
            )));
        }
        let scale = self
            .units
            .scale(act_base)?
            .div(self.units.scale(den)?)
            .expect("div");
        if scale == PyDec::from_i64(1) {
            return Ok((value.clone(), emission_unit));
        }
        let converted = value.mul(&scale);
        self.steps.push(JsonValue::obj(vec![
            ("target", JsonValue::str("factor")),
            ("from_unit", JsonValue::str(unit.unwrap_or("None"))),
            (
                "to_unit",
                JsonValue::str(format!("{}{}{}", emission_unit, PER_SEPARATOR, act_base)),
            ),
            ("scale", JsonValue::str(scale.to_py_str())),
        ]));
        Ok((converted, emission_unit))
    }

    fn emission_to_unit(&mut self, value: &PyDec, unit: &str) -> Result<PyDec, OrganError> {
        if unit == "1" || unit.is_empty() || unit == UNIT_EMISSION {
            return Ok(value.clone());
        }
        if !self.units.known(unit) {
            return Err(gerr(format!("排放量单位未知：{}", unit)));
        }
        let converted = self.units.convert(value, unit, UNIT_EMISSION)?;
        let scale = self
            .units
            .scale(unit)?
            .div(self.units.scale(UNIT_EMISSION)?)
            .expect("div");
        self.steps.push(JsonValue::obj(vec![
            ("target", JsonValue::str("emission")),
            ("from_unit", JsonValue::str(unit.to_string())),
            ("to_unit", JsonValue::str(UNIT_EMISSION)),
            ("scale", JsonValue::str(scale.to_py_str())),
        ]));
        Ok(converted)
    }

    fn trace(&self) -> JsonValue {
        JsonValue::Array(self.steps.clone())
    }
}

// ------------------------------------------------------------------ expression tree

const OPS: [&str; 6] = ["mul", "add", "sub", "div", "var", "const"];

fn expr_validate(expr: &JsonValue, path: &str) -> Result<(), OrganError> {
    if expr.as_object().is_none() {
        return Err(gerr(format!("表达式节点必须是对象，位置 {}", path)));
    }
    let op_val = expr.get("op");
    let op = op_val.and_then(|v| v.as_str());
    let Some(op_s) = op else {
        return Err(gerr(format!(
            "非法运算符 {}，位置 {}",
            repr_opt(op_val),
            path
        )));
    };
    if !OPS.contains(&op_s) {
        return Err(gerr(format!(
            "非法运算符 {}，位置 {}",
            repr_opt(op_val),
            path
        )));
    }
    let mut extra: Vec<String> = expr
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| k != "op" && k != "args" && k != "ref")
        .collect();
    if !extra.is_empty() {
        extra.sort();
        return Err(gerr(format!(
            "表达式节点含未知字段 {}，位置 {}",
            list_repr(&extra),
            path
        )));
    }
    if op_s == "var" || op_s == "const" {
        let r = expr.get("ref");
        let ok_ref = r.and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty());
        if !ok_ref {
            return Err(gerr(format!("{} 节点缺少 ref，位置 {}", op_s, path)));
        }
        if obj_has(expr, "args") {
            return Err(gerr(format!("{} 节点不得含 args，位置 {}", op_s, path)));
        }
        return Ok(());
    }
    let args = expr.get("args");
    let arg_slice = match args {
        Some(JsonValue::Array(items)) if !items.is_empty() => items,
        _ => return Err(gerr(format!("{} 节点缺少 args，位置 {}", op_s, path))),
    };
    if (op_s == "sub" || op_s == "div") && arg_slice.len() != 2 {
        return Err(gerr(format!("{} 需要恰好 2 个参数，位置 {}", op_s, path)));
    }
    for (idx, child) in arg_slice.iter().enumerate() {
        expr_validate(child, &format!("{}.args[{}]", path, idx))?;
    }
    Ok(())
}

fn expr_evaluate(expr: &JsonValue, scope: &BTreeMap<String, PyDec>) -> Result<PyDec, OrganError> {
    expr_validate(expr, "$")?;
    let op = expr.get("op").and_then(|v| v.as_str()).unwrap();
    if op == "var" {
        let r = expr.get("ref").and_then(|v| v.as_str()).unwrap_or("");
        return lookup_ref(r, scope, "变量");
    }
    if op == "const" {
        let r = expr.get("ref").and_then(|v| v.as_str()).unwrap_or("");
        return lookup_ref(r, scope, "系数");
    }
    let mut values = Vec::new();
    for child in expr.get("args").and_then(|v| v.as_array()).unwrap_or(&[]) {
        values.push(expr_evaluate(child, scope)?);
    }
    match op {
        "mul" => {
            let mut acc = values[0].clone();
            for v in &values[1..] {
                acc = acc.mul(v);
            }
            Ok(acc)
        }
        "add" => {
            let mut acc = values[0].clone();
            for v in &values[1..] {
                acc = acc.add(v);
            }
            Ok(acc)
        }
        "sub" => Ok(values[0].sub(&values[1])),
        "div" => {
            if values[1].is_zero() {
                return Err(gerr(format!("除数为 0，表达式 {}", expr.py_repr())));
            }
            Ok(values[0].div(&values[1]).unwrap())
        }
        _ => Err(gerr(format!("非法运算符 {}", py_repr_str(op)))),
    }
}

fn lookup_ref(
    ref_id: &str,
    scope: &BTreeMap<String, PyDec>,
    kind: &str,
) -> Result<PyDec, OrganError> {
    match scope.get(ref_id) {
        Some(v) => Ok(v.clone()),
        None => Err(gerr(format!("表达式引用的{}不存在：{}", kind, ref_id))),
    }
}

fn collect_refs(expr: &JsonValue) -> Vec<String> {
    fn visit(node: &JsonValue, refs: &mut BTreeSet<String>) {
        if node.as_object().is_some() {
            let op = node.get("op").and_then(|v| v.as_str());
            if (op == Some("var") || op == Some("const"))
                && node.get("ref").and_then(|v| v.as_str()).is_some()
            {
                refs.insert(
                    node.get("ref")
                        .and_then(|v| v.as_str())
                        .unwrap()
                        .to_string(),
                );
            }
            if let Some(args) = node.get("args").and_then(|v| v.as_array()) {
                for arg in args {
                    visit(arg, refs);
                }
            }
        }
    }
    let mut refs = BTreeSet::new();
    visit(expr, &mut refs);
    refs.into_iter().collect()
}

// ------------------------------------------------------------------ boundary

fn clause_text(clause: Option<&JsonValue>) -> String {
    let Some(clause) = clause else {
        return String::new();
    };
    if !clause.truthy() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    for key in ["code", "article"] {
        if let Some(v) = clause.get(key) {
            if v.truthy() {
                parts.push(py_str(v));
            }
        }
    }
    parts.join(" ")
}

fn catalog_of(pack: &JsonValue) -> Result<BTreeMap<String, JsonValue>, OrganError> {
    let mut out = BTreeMap::new();
    let sources = pack
        .get("boundary")
        .and_then(|b| b.get("sources"))
        .and_then(|s| s.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for src in sources {
        let sid_v = src.get("id");
        let truthy = sid_v.is_some_and(|v| v.truthy());
        if !truthy {
            return Err(gerr("规则包排放源条目缺少 id"));
        }
        let sid = py_str(sid_v.unwrap());
        if out.contains_key(&sid) {
            return Err(gerr(format!("规则包排放源 id 重复：{}", sid)));
        }
        out.insert(sid, src);
    }
    Ok(out)
}

fn provided_of(payload: &JsonValue) -> Result<BTreeMap<String, JsonValue>, OrganError> {
    let mut out = BTreeMap::new();
    let sources = payload
        .get("sources")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for item in sources {
        let sid_v = item.get("source_id");
        let truthy = sid_v.is_some_and(|v| v.truthy());
        if !truthy {
            return Err(gerr("档案中存在缺少 source_id 的排放源条目"));
        }
        let sid = py_str(sid_v.unwrap());
        if out.contains_key(&sid) {
            return Err(gerr(format!("档案中排放源重复：{}", sid)));
        }
        out.insert(sid, item);
    }
    Ok(out)
}

fn has_activity(item: Option<&JsonValue>) -> bool {
    let Some(item) = item else { return false };
    if !item.truthy() {
        return false;
    }
    let activity = or_empty(item.get("activity"));
    activity.get("value").is_some_and(|v| !v.is_null())
}

fn source_report(
    src: &JsonValue,
    provided: &BTreeMap<String, JsonValue>,
    include_optional: bool,
) -> JsonValue {
    let sid = py_str(src.get("id").unwrap_or(&JsonValue::Null));
    let required = matches!(src.get("required"), Some(JsonValue::Bool(true)));
    let has_input = provided.get(&sid).is_some_and(|it| has_activity(Some(it)));
    let included = has_input && (required || include_optional);
    let reason = if included && required {
        "应核算排放源，档案已提供活动数据"
    } else if included {
        "选填排放源，档案已提供活动数据（按 include_optional 纳入）"
    } else if required {
        "应核算排放源，但档案未提供活动数据（缺失输入）"
    } else {
        "非应核算排放源，档案未提供活动数据（排除）"
    };
    let ct = clause_text(src.get("clause"));
    let reason = if !ct.is_empty() {
        format!("{}；依据 {}", reason, ct)
    } else {
        reason.to_string()
    };
    JsonValue::obj(vec![
        ("id", JsonValue::str(sid)),
        ("name", src.get("name").cloned().unwrap_or(JsonValue::Null)),
        (
            "category",
            src.get("category").cloned().unwrap_or(JsonValue::Null),
        ),
        ("required", JsonValue::Bool(required)),
        (
            "clause",
            src.get("clause").cloned().unwrap_or(JsonValue::Null),
        ),
        ("included", JsonValue::Bool(included)),
        ("reason", JsonValue::str(reason)),
    ])
}

struct BoundaryReport {
    coordinate: JsonValue,
    coordinate_key: String,
    sources: Vec<JsonValue>,
    included: Vec<String>,
    excluded: Vec<String>,
    missing_inputs: Vec<String>,
    required_count: usize,
    included_count: usize,
}

impl BoundaryReport {
    fn to_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("coordinate", self.coordinate.clone()),
            (
                "coordinate_key",
                JsonValue::str(self.coordinate_key.clone()),
            ),
            ("sources", JsonValue::Array(self.sources.clone())),
            (
                "included",
                JsonValue::Array(
                    self.included
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
            (
                "excluded",
                JsonValue::Array(
                    self.excluded
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
            (
                "missing_inputs",
                JsonValue::Array(
                    self.missing_inputs
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
            ("required_count", JsonValue::Int(self.required_count as i64)),
            ("included_count", JsonValue::Int(self.included_count as i64)),
            ("schema", JsonValue::str("ghg-boundaryreport/v1")),
        ])
    }
}

fn identify_boundary(
    payload: &JsonValue,
    coord: &Coord,
    pack: &JsonValue,
    include_optional: bool,
) -> Result<BoundaryReport, OrganError> {
    let catalog = catalog_of(pack)?;
    let provided = provided_of(payload)?;
    let unknown: Vec<String> = provided
        .keys()
        .filter(|k| !catalog.contains_key(*k))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(gerr(format!(
            "档案含规则包未定义的排放源 id：{}（坐标 {}）",
            unknown.join("、"),
            coord.key()
        )));
    }
    let mut sources = Vec::new();
    for src in catalog.values() {
        sources.push(source_report(src, &provided, include_optional));
    }
    let included: Vec<String> = sources
        .iter()
        .filter(|s| matches!(s.get("included"), Some(JsonValue::Bool(true))))
        .map(|s| {
            s.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let missing_inputs: Vec<String> = sources
        .iter()
        .filter(|s| {
            matches!(s.get("required"), Some(JsonValue::Bool(true)))
                && !matches!(s.get("included"), Some(JsonValue::Bool(true)))
        })
        .map(|s| {
            s.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let excluded: Vec<String> = sources
        .iter()
        .filter(|s| {
            !matches!(s.get("included"), Some(JsonValue::Bool(true)))
                && !matches!(s.get("required"), Some(JsonValue::Bool(true)))
        })
        .map(|s| {
            s.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let required_count = sources
        .iter()
        .filter(|s| matches!(s.get("required"), Some(JsonValue::Bool(true))))
        .count();
    let included_count = included.len();
    Ok(BoundaryReport {
        coordinate: coord.as_json(),
        coordinate_key: coord.key(),
        sources,
        included,
        excluded,
        missing_inputs,
        required_count,
        included_count,
    })
}

const COMPARED_FIELDS: [&str; 3] = ["name", "category", "required"];
const DELTA_VALUES: [&str; 4] = ["same", "added", "removed", "adjusted"];

fn structural_changes(old_src: &JsonValue, new_src: &JsonValue) -> Vec<JsonValue> {
    let mut changes = Vec::new();
    for field in COMPARED_FIELDS {
        let before = old_src.get(field).cloned().unwrap_or(JsonValue::Null);
        let after = new_src.get(field).cloned().unwrap_or(JsonValue::Null);
        if before != after {
            changes.push(JsonValue::obj(vec![
                ("field", JsonValue::str(field)),
                ("from", before),
                ("to", after),
            ]));
        }
    }
    changes
}

fn diff_boundary(
    coord_old: &Coord,
    coord_new: &Coord,
    index: &RulesIndex,
) -> Result<JsonValue, OrganError> {
    if coord_old.standard == coord_new.standard {
        return Err(gerr(format!(
            "双标尺差异需要两个不同通则坐标，收到同一通则：{}",
            coord_old.standard
        )));
    }
    let old = catalog_of(index.pack(coord_old)?)?;
    let new = catalog_of(index.pack(coord_new)?)?;
    let old_keys: BTreeSet<&String> = old.keys().collect();
    let new_keys: BTreeSet<&String> = new.keys().collect();
    let added: Vec<JsonValue> = new_keys
        .difference(&old_keys)
        .map(|k| JsonValue::str((*k).clone()))
        .collect();
    let removed: Vec<JsonValue> = old_keys
        .difference(&new_keys)
        .map(|k| JsonValue::str((*k).clone()))
        .collect();
    let mut adjusted: Vec<JsonValue> = Vec::new();
    let mut unchanged: Vec<JsonValue> = Vec::new();
    let mut adjusted_ids: BTreeSet<String> = BTreeSet::new();
    for sid in old_keys.intersection(&new_keys) {
        let old_src = &old[*sid];
        let new_src = &new[*sid];
        let declared_v = new_src.get("delta_vs_2015");
        let declared = declared_v.and_then(|v| v.as_str());
        let Some(declared_s) = declared else {
            return Err(gerr(format!(
                "排放源 {} 的 delta_vs_2015 取值非法：{}",
                sid,
                repr_opt(declared_v)
            )));
        };
        if !DELTA_VALUES.contains(&declared_s) {
            return Err(gerr(format!(
                "排放源 {} 的 delta_vs_2015 取值非法：{}",
                sid,
                repr_opt(declared_v)
            )));
        }
        let mut changes = structural_changes(old_src, new_src);
        if declared_s == "adjusted" {
            if changes.is_empty() {
                changes.push(JsonValue::obj(vec![
                    ("field", JsonValue::str("clause")),
                    ("from", JsonValue::str(clause_text(old_src.get("clause")))),
                    ("to", JsonValue::str(clause_text(new_src.get("clause")))),
                ]));
            }
            for change in changes {
                let mut row = change;
                row.set("id", JsonValue::str((*sid).clone()));
                row.set("declared_delta", JsonValue::str(declared_s));
                adjusted_ids.insert((*sid).clone());
                adjusted.push(row);
            }
        } else {
            if !changes.is_empty() {
                let fields: Vec<String> = changes
                    .iter()
                    .map(|c| {
                        c.get("field")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect();
                return Err(gerr(format!(
                    "排放源 {} 声明 delta_vs_2015={}，但结构字段实际变化 {}（口径不一致）",
                    sid,
                    declared_s,
                    list_repr(&fields)
                )));
            }
            unchanged.push(JsonValue::str((*sid).clone()));
        }
    }
    let added_count = added.len();
    let removed_count = removed.len();
    let adjusted_count = adjusted_ids.len();
    let unchanged_count = unchanged.len();
    Ok(JsonValue::obj(vec![
        ("base", JsonValue::str(coord_old.key())),
        ("target", JsonValue::str(coord_new.key())),
        ("added", JsonValue::Array(added)),
        ("removed", JsonValue::Array(removed)),
        ("adjusted", JsonValue::Array(adjusted)),
        ("unchanged", JsonValue::Array(unchanged)),
        ("added_count", JsonValue::Int(added_count as i64)),
        ("removed_count", JsonValue::Int(removed_count as i64)),
        ("adjusted_count", JsonValue::Int(adjusted_count as i64)),
        ("unchanged_count", JsonValue::Int(unchanged_count as i64)),
        ("schema", JsonValue::str("ghg-boundarydiff/v1")),
    ]))
}

// ------------------------------------------------------------------ calc

fn factor_text(value: &PyDec) -> String {
    to_text(value, FACTOR_PLACES)
}

fn coefficient<'a>(pack: &'a JsonValue, name: &str) -> Result<&'a JsonValue, OrganError> {
    let entry = pack
        .get("engine")
        .and_then(|e| e.get("coefficients"))
        .and_then(|c| c.get(name));
    match entry {
        None | Some(JsonValue::Null) => Err(gerr(format!("规则包缺少系数：{}", name))),
        Some(v) => Ok(v),
    }
}

fn default_factor_entry<'a>(
    pack: &'a JsonValue,
    category: Option<&str>,
) -> (Option<&'a JsonValue>, String) {
    let defaults = or_empty(
        pack.get("factors")
            .and_then(|f| f.get("industry_default_values")),
    );
    let by_category = or_empty(defaults.get("by_category"));
    if let Some(cat) = category {
        if !cat.is_empty() {
            if let Some(entry) = by_category.get(cat) {
                if !entry.is_null() {
                    return (Some(entry), format!("industry_default:{}", cat));
                }
            }
        }
    }
    let default = defaults.get("default_factor").filter(|v| !v.is_null());
    (default, "industry_default".to_string())
}

struct FactorSelection {
    value: PyDec,
    unit: JsonValue,
    source_label: String,
    provenance: JsonValue,
}

fn select_factor(
    profile_source: &JsonValue,
    pack: &JsonValue,
    category: Option<&str>,
) -> Result<FactorSelection, OrganError> {
    let priority: Vec<String> = pack
        .get("factors")
        .and_then(|f| f.get("priority"))
        .and_then(|p| p.as_array())
        .map(|arr| arr.iter().map(py_str).collect())
        .unwrap_or_default();
    let declared_opt = profile_source.get("factor").filter(|v| v.truthy());
    let declared_value = declared_opt
        .and_then(|d| d.get("value"))
        .filter(|v| !v.is_null());
    if let (Some(declared), Some(val)) = (declared_opt, declared_value) {
        let label_v = declared.get("source");
        let label = label_v.and_then(|v| v.as_str());
        let allowed = ["measured", "official_db", "industry_default"];
        let Some(label_s) = label else {
            return Err(gerr(format!(
                "档案自报因子来源非法：{}（允许：{}）",
                repr_opt(label_v),
                allowed.join("、")
            )));
        };
        if !allowed.contains(&label_s) {
            return Err(gerr(format!(
                "档案自报因子来源非法：{}（允许：{}）",
                repr_opt(label_v),
                allowed.join("、")
            )));
        }
        if !priority.is_empty() && !priority.iter().any(|p| p == label_s) {
            return Err(gerr(format!(
                "档案自报因子来源 {} 不在规则包优先级 {} 内",
                py_repr_str(label_s),
                list_repr(&priority)
            )));
        }
        if label_s == "industry_default" {
            let (entry, _) = default_factor_entry(pack, category);
            let expected = entry.and_then(|e| e.get("value")).filter(|v| !v.is_null());
            let ok = match expected {
                Some(exp) => as_dec(val)? == as_dec(exp)?,
                None => false,
            };
            if !ok {
                return Err(gerr(format!(
                    "档案自报行业缺省因子，但数值与规则包缺省值不一致（源 {}）",
                    str_opt(profile_source.get("source_id"))
                )));
            }
        }
        let provenance = JsonValue::obj(vec![
            (
                "declared_source",
                declared.get("source").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "ref",
                declared.get("ref").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        return Ok(FactorSelection {
            value: as_dec(val)?,
            unit: declared.get("unit").cloned().unwrap_or(JsonValue::Null),
            source_label: label_s.to_string(),
            provenance,
        });
    }
    let (entry, label) = default_factor_entry(pack, category);
    let usable = match entry {
        Some(e) => {
            !e.get("value").map_or(true, |v| v.is_null())
                && e.get("status").and_then(|v| v.as_str()) == Some("verified")
        }
        None => false,
    };
    if !usable {
        return Err(gerr(format!(
            "排放源类别 {} 的行业缺省因子不可用（未核对或缺失）；实测/官方因子库亦未提供 → 不得静默取 0 或 1",
            category.unwrap_or("None")
        )));
    }
    let e = entry.unwrap();
    let provenance = JsonValue::obj(vec![
        ("ref", e.get("ref").cloned().unwrap_or(JsonValue::Null)),
        (
            "clause",
            e.get("clause").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    Ok(FactorSelection {
        value: as_dec(e.get("value").unwrap())?,
        unit: e.get("unit").cloned().unwrap_or(JsonValue::Null),
        source_label: label,
        provenance,
    })
}

fn oxidation_ratio(
    pack: &JsonValue,
    category: Option<&str>,
    units: &UnitTable,
) -> Result<PyDec, OrganError> {
    if category != Some("combustion") {
        return Ok(PyDec::from_i64(1));
    }
    let entry = coefficient(pack, "oxidation_rate")?;
    let value_ok = entry.get("value").is_some_and(|v| !v.is_null());
    if !value_ok || entry.get("status").and_then(|v| v.as_str()) != Some("verified") {
        return Err(gerr("氧化率系数不可用（未核对）：oxidation_rate"));
    }
    let unit = opt_str(entry.get("unit"));
    if is_dimensionless(unit.as_deref()) {
        return as_dec(entry.get("value").unwrap());
    }
    let u = unit.unwrap();
    units.convert(&as_dec(entry.get("value").unwrap())?, &u, "1")
}

fn json_unit(unit: &Option<String>) -> JsonValue {
    match unit {
        Some(s) => JsonValue::str(s.clone()),
        None => JsonValue::Null,
    }
}

fn compute(
    payload: &JsonValue,
    coord: &Coord,
    pack: &JsonValue,
    units: &UnitTable,
) -> Result<JsonValue, OrganError> {
    let formula = pack.get("engine").and_then(|e| e.get("formula"));
    let formula = match formula {
        None | Some(JsonValue::Null) => return Err(gerr("规则包缺少公式定义")),
        Some(f) => f,
    };
    let expr = formula
        .get("expr")
        .ok_or_else(|| gerr("规则包缺少公式定义"))?;
    expr_validate(expr, "$")?;
    let refs = collect_refs(expr);

    let include_optional = payload.get("include_optional").is_some_and(|v| v.truthy());
    let report = identify_boundary(payload, coord, pack, include_optional)?;
    if !report.missing_inputs.is_empty() {
        return Err(gerr(format!(
            "档案缺少应核算排放源的活动数据：{}（缺失输入 → 不得静默按空核算）",
            report.missing_inputs.join("、")
        )));
    }

    let catalog = catalog_of(pack)?;
    let provided = provided_of(payload)?;

    let mut lines: Vec<JsonValue> = Vec::new();
    let mut total = PyDec::zero();
    for sid in &report.included {
        let src = &catalog[sid];
        let item = &provided[sid];
        let category_v = src.get("category").cloned().unwrap_or(JsonValue::Null);
        let category = category_v.as_str().map(|s| s.to_string());
        let activity = or_empty(item.get("activity"));
        let act_unit = opt_str(activity.get("unit"));

        let mut chain = UnitChain::new(units);
        let act_val_raw = as_dec(activity.get("value").unwrap_or(&JsonValue::Null))?;
        let (act_value, act_base) = chain.activity_to_base(&act_val_raw, act_unit)?;
        let sel = select_factor(item, pack, category.as_deref())?;
        let factor_unit_str = sel.unit.as_str().map(|s| s.to_string());
        let (factor_base, emission_unit) =
            chain.factor_to_base(&sel.value, factor_unit_str.as_deref(), act_base.as_deref())?;
        let oxidation = oxidation_ratio(pack, category.as_deref(), units)?;

        let mut scope: BTreeMap<String, PyDec> = BTreeMap::new();
        scope.insert("activity_data".to_string(), act_value.clone());
        scope.insert("emission_factor".to_string(), factor_base.clone());
        if refs.iter().any(|r| r == "oxidation_rate") {
            scope.insert("oxidation_rate".to_string(), oxidation.clone());
        }
        let emission_raw_val = expr_evaluate(expr, &scope)?;
        let emission = chain.emission_to_unit(&emission_raw_val, &emission_unit)?;
        total = total.add(&emission);

        let act_base_str = act_base.clone().unwrap_or_else(|| "None".to_string());
        let factor_base_unit = format!("{}{}{}", emission_unit, PER_SEPARATOR, act_base_str);
        let line = JsonValue::obj(vec![
            ("source_id", JsonValue::str(sid.clone())),
            (
                "source_name",
                src.get("name").cloned().unwrap_or(JsonValue::Null),
            ),
            ("category", category_v.clone()),
            (
                "activity",
                JsonValue::obj(vec![
                    (
                        "value",
                        activity.get("value").cloned().unwrap_or(JsonValue::Null),
                    ),
                    (
                        "unit",
                        activity.get("unit").cloned().unwrap_or(JsonValue::Null),
                    ),
                ]),
            ),
            (
                "activity_base",
                JsonValue::obj(vec![
                    ("value", JsonValue::str(to_text(&act_value, OUTPUT_PLACES))),
                    ("unit", json_unit(&act_base)),
                ]),
            ),
            (
                "factor",
                JsonValue::obj(vec![
                    ("value", JsonValue::str(factor_text(&sel.value))),
                    ("unit", sel.unit.clone()),
                    ("source", JsonValue::str(sel.source_label.clone())),
                ]),
            ),
            (
                "factor_base",
                JsonValue::obj(vec![
                    ("value", JsonValue::str(factor_text(&factor_base))),
                    ("unit", JsonValue::str(factor_base_unit)),
                ]),
            ),
            ("oxidation_rate", JsonValue::str(oxidation.to_py_str())),
            ("unit_chain", chain.trace()),
            (
                "emission",
                JsonValue::str(to_text(&emission, OUTPUT_PLACES)),
            ),
            ("emission_raw", JsonValue::str(emission.to_py_str())),
            (
                "clause",
                src.get("clause").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "provenance",
                JsonValue::obj(vec![
                    ("rule_entry_id", JsonValue::str(sid.clone())),
                    ("coordinate", JsonValue::str(coord.key())),
                    (
                        "source_clause",
                        src.get("clause").cloned().unwrap_or(JsonValue::Null),
                    ),
                    ("factor", sel.provenance),
                ]),
            ),
        ]);
        lines.push(line);
    }

    Ok(JsonValue::obj(vec![
        ("coordinate", coord.as_json()),
        ("coordinate_key", JsonValue::str(coord.key())),
        ("unit", JsonValue::str(UNIT_EMISSION)),
        ("lines", JsonValue::Array(lines.clone())),
        ("total", JsonValue::str(to_text(&total, OUTPUT_PLACES))),
        ("total_raw", JsonValue::str(total.to_py_str())),
        ("line_count", JsonValue::Int(lines.len() as i64)),
        ("boundary", report.to_json()),
        ("schema", JsonValue::str("ghg-calcresult/v1")),
    ]))
}

// ------------------------------------------------------------------ quality checks

const LEVELS: [&str; 3] = ["error", "warning", "info"];
const LEVEL_WARNING: &str = "warning";
const TYPE_UNIT: &str = "unit_consistency";
const TYPE_MAGNITUDE: &str = "magnitude_outlier";
const TYPE_YOY: &str = "yoy_jump";
const TYPE_INTENSITY: &str = "intensity_plausibility";

fn threshold_of(pack: &JsonValue, key: &str) -> Result<Option<PyDec>, OrganError> {
    let entry = pack
        .get("quality")
        .and_then(|q| q.get("thresholds"))
        .and_then(|t| t.get(key));
    let Some(e) = entry else { return Ok(None) };
    if e.as_object().is_none() {
        return Ok(None);
    }
    if e.get("status").and_then(|v| v.as_str()) != Some("verified") {
        return Ok(None);
    }
    match e.get("value") {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => Ok(Some(as_dec(v)?)),
    }
}

fn make_issue(
    rule: &JsonValue,
    source_id: Option<&str>,
    message: String,
    level: Option<&str>,
) -> JsonValue {
    let lvl = match level {
        Some(l) => JsonValue::str(l.to_string()),
        None => rule.get("level").cloned().unwrap_or(JsonValue::Null),
    };
    JsonValue::obj(vec![
        (
            "rule_id",
            rule.get("id").cloned().unwrap_or(JsonValue::Null),
        ),
        ("type", rule.get("type").cloned().unwrap_or(JsonValue::Null)),
        ("level", lvl),
        (
            "source_id",
            match source_id {
                Some(s) => JsonValue::str(s.to_string()),
                None => JsonValue::Null,
            },
        ),
        ("message", JsonValue::str(message)),
        (
            "clause",
            rule.get("clause").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "advice",
            rule.get("advice").cloned().unwrap_or(JsonValue::Null),
        ),
    ])
}

fn unit_known(units: Option<&UnitTable>, unit: Option<&str>) -> bool {
    if is_dimensionless(unit) {
        return true;
    }
    match units {
        None => true,
        Some(u) => u.known(unit.unwrap()),
    }
}

fn check_unit_consistency(
    units: Option<&UnitTable>,
    profile: &JsonValue,
    calc: &JsonValue,
    rules_list: &[&JsonValue],
) -> Result<Option<Vec<JsonValue>>, OrganError> {
    let mut issues: Vec<JsonValue> = Vec::new();
    let lines: BTreeMap<String, &JsonValue> = calc
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|l| {
                    (
                        l.get("source_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        l,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let declared_map: BTreeMap<String, &JsonValue> = {
        let mut m = BTreeMap::new();
        if let Some(arr) = profile.get("sources").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(sid) = item.get("source_id") {
                    if sid.truthy() {
                        m.insert(py_str(sid), item);
                    }
                }
            }
        }
        m
    };
    for rule in rules_list {
        for (sid, item) in &declared_map {
            let activity = or_empty(item.get("activity"));
            let unit_v = activity.get("unit");
            if activity.get("value").map_or(true, |v| v.is_null()) {
                continue;
            }
            if !unit_known(units, unit_v.and_then(|v| v.as_str())) {
                let msg = format!(
                    "活动数据单位无法识别：{}（不在单位换算表中）",
                    repr_opt(unit_v)
                );
                issues.push(make_issue(rule, Some(sid), msg, None));
            }
        }
        for (sid, line) in &lines {
            let act_unit_v = line.get("activity").and_then(|a| a.get("unit"));
            let fac_unit_v = line.get("factor").and_then(|f| f.get("unit"));
            let fac_unit = fac_unit_v.and_then(|v| v.as_str());
            let (_num, denominator) = split_compound_unit(fac_unit);
            let Some(den) = denominator else { continue };
            let Some(units) = units else { continue };
            let act_unit = act_unit_v.and_then(|v| v.as_str());
            if !unit_known(Some(units), act_unit) {
                continue;
            }
            if !units.known(den) {
                let msg = format!(
                    "因子单位分母无法识别：{}（因子单位 {}）",
                    py_repr_str(den),
                    str_opt(fac_unit_v)
                );
                issues.push(make_issue(rule, Some(sid), msg, None));
                continue;
            }
            let act_u = act_unit.unwrap_or("None");
            if units.dimension_of(den)? != units.dimension_of(act_u)? {
                let msg = format!(
                    "因子分母与活动数据量纲不一致：{} vs {}（因子单位 {}）",
                    den,
                    act_u,
                    str_opt(fac_unit_v)
                );
                issues.push(make_issue(rule, Some(sid), msg, None));
                continue;
            }
            if den != act_u {
                let msg = format!(
                    "活动数据单位 {} 与因子单位分母 {} 口径不一致（已显式换算）",
                    act_u, den
                );
                issues.push(make_issue(rule, Some(sid), msg, Some(LEVEL_WARNING)));
            }
        }
    }
    Ok(Some(issues))
}

fn emission_raw_of(line: &JsonValue) -> Result<PyDec, OrganError> {
    let v = line.get("emission_raw").unwrap_or(&JsonValue::Null);
    match v {
        JsonValue::Str(s) => as_dec_str(s),
        other => as_dec(other),
    }
}

fn check_magnitude(
    pack: &JsonValue,
    calc: &JsonValue,
    rules_list: &[&JsonValue],
) -> Result<Option<Vec<JsonValue>>, OrganError> {
    let Some(threshold) = threshold_of(pack, "magnitude")? else {
        return Ok(None);
    };
    let lines = calc.get("lines").and_then(|v| v.as_array()).unwrap_or(&[]);
    if lines.len() < 2 {
        return Ok(Some(Vec::new()));
    }
    let mut total = PyDec::zero();
    for line in lines {
        total = total.add(&emission_raw_of(line)?);
    }
    if total.is_zero() {
        return Ok(Some(Vec::new()));
    }
    let mut issues = Vec::new();
    for rule in rules_list {
        for line in lines {
            let share = emission_raw_of(line)?.div(&total).expect("nonzero total");
            if share.cmp_val(&threshold) == Ordering::Greater {
                let msg = format!(
                    "单源排放量占全厂合计 {}，超过规则包量级筛查阈值 {}",
                    ratio_text(&share),
                    ratio_text(&threshold)
                );
                let sid = line.get("source_id").and_then(|v| v.as_str());
                issues.push(make_issue(rule, sid, msg, None));
            }
        }
    }
    Ok(Some(issues))
}

fn activity_value_of(line: &JsonValue) -> Result<Option<PyDec>, OrganError> {
    let base = or_empty(line.get("activity_base"));
    match base.get("value") {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => Ok(Some(as_dec(v)?)),
    }
}

fn check_yoy(
    pack: &JsonValue,
    calc: &JsonValue,
    rules_list: &[&JsonValue],
    baseline: Option<&JsonValue>,
) -> Result<Option<Vec<JsonValue>>, OrganError> {
    let Some(baseline) = baseline else {
        return Ok(None);
    };
    let Some(threshold) = threshold_of(pack, "yoy")? else {
        return Ok(None);
    };
    fn map_of(c: &JsonValue) -> BTreeMap<String, &JsonValue> {
        let mut m = BTreeMap::new();
        if let Some(arr) = c.get("lines").and_then(|v| v.as_array()) {
            for line in arr {
                m.insert(
                    line.get("source_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    line,
                );
            }
        }
        m
    }
    let now = map_of(calc);
    let before = map_of(baseline);
    let mut issues = Vec::new();
    for rule in rules_list {
        let common: Vec<&String> = now.keys().filter(|k| before.contains_key(*k)).collect();
        for sid in common {
            let new_v = activity_value_of(now[sid])?;
            let old_v = activity_value_of(before[sid])?;
            let (Some(new_value), Some(old_value)) = (new_v, old_v) else {
                continue;
            };
            if old_value.is_zero() {
                continue;
            }
            let diff = new_value.sub(&old_value);
            let diff_abs = if diff.cmp_val(&PyDec::zero()) == Ordering::Less {
                diff.neg()
            } else {
                diff
            };
            let old_abs = if old_value.cmp_val(&PyDec::zero()) == Ordering::Less {
                old_value.neg()
            } else {
                old_value.clone()
            };
            let change = diff_abs.div(&old_abs).expect("nonzero old");
            if change.cmp_val(&threshold) == Ordering::Greater {
                let msg = format!(
                    "活动数据跨年度变化率 {}，超过规则包阈值 {}（上年度 {} → 本年度 {}）",
                    ratio_text(&change),
                    ratio_text(&threshold),
                    plain_dec(&old_value),
                    plain_dec(&new_value)
                );
                issues.push(make_issue(rule, Some(sid), msg, None));
            }
        }
    }
    Ok(Some(issues))
}

fn check_intensity(
    pack: &JsonValue,
    profile: &JsonValue,
    calc: &JsonValue,
    rules_list: &[&JsonValue],
) -> Result<Option<Vec<JsonValue>>, OrganError> {
    let Some(low) = threshold_of(pack, "intensity_min")? else {
        return Ok(None);
    };
    let Some(high) = threshold_of(pack, "intensity_max")? else {
        return Ok(None);
    };
    let output = or_empty(profile.get("output"));
    if output.get("value").map_or(true, |v| v.is_null()) {
        return Ok(None);
    }
    let quantity = as_dec(output.get("value").unwrap())?;
    if quantity.is_zero() {
        return Ok(None);
    }
    let mut total = PyDec::zero();
    for line in calc.get("lines").and_then(|v| v.as_array()).unwrap_or(&[]) {
        total = total.add(&emission_raw_of(line)?);
    }
    let intensity = total.div(&quantity).expect("nonzero quantity");
    if low.cmp_val(&intensity) != Ordering::Greater && intensity.cmp_val(&high) != Ordering::Greater
    {
        return Ok(Some(Vec::new()));
    }
    let mut issues = Vec::new();
    for rule in rules_list {
        let msg = format!(
            "比强度 {} 落在规则包区间 [{}, {}] 之外（排放量 {} / 产量 {} {}）",
            ratio_text(&intensity),
            ratio_text(&low),
            ratio_text(&high),
            plain_dec(&total),
            plain_dec(&quantity),
            or_dash(output.get("unit"))
        );
        issues.push(make_issue(rule, None, msg, None));
    }
    Ok(Some(issues))
}

fn skip_reason(check_type: &str, baseline: Option<&JsonValue>) -> String {
    if check_type == TYPE_YOY && baseline.is_none() {
        return "未提供上一年度核算结果（yoy_jump 需跨年度对比）".to_string();
    }
    if check_type == TYPE_INTENSITY {
        return "档案未提供产量（output）或规则包比强度阈值未生效".to_string();
    }
    if check_type == TYPE_MAGNITUDE {
        return "规则包量级阈值未生效".to_string();
    }
    "规则包阈值未生效（未核对）".to_string()
}

fn run_checks(
    profile: &JsonValue,
    calc: &JsonValue,
    coord: &Coord,
    pack: &JsonValue,
    units: Option<&UnitTable>,
    baseline: Option<&JsonValue>,
) -> Result<JsonValue, OrganError> {
    let mut by_type: BTreeMap<String, Vec<&JsonValue>> = BTreeMap::new();
    if let Some(rules) = pack
        .get("quality")
        .and_then(|q| q.get("rules"))
        .and_then(|r| r.as_array())
    {
        for rule in rules {
            let key = rule
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            by_type.entry(key).or_default().push(rule);
        }
    }
    let mut issues: Vec<JsonValue> = Vec::new();
    let mut executed: Vec<String> = Vec::new();
    let mut skipped: Vec<JsonValue> = Vec::new();
    let mut rules_total = 0usize;

    let dispatch = |check_type: &str,
                    result: Option<Vec<JsonValue>>,
                    rules_list: &[&JsonValue],
                    executed: &mut Vec<String>,
                    issues: &mut Vec<JsonValue>,
                    skipped: &mut Vec<JsonValue>| {
        if rules_list.is_empty() {
            return;
        }
        match result {
            None => {
                let rule_ids = rules_list
                    .iter()
                    .map(|r| r.get("id").cloned().unwrap_or(JsonValue::Null))
                    .collect();
                skipped.push(JsonValue::obj(vec![
                    ("type", JsonValue::str(check_type.to_string())),
                    ("rule_ids", JsonValue::Array(rule_ids)),
                    ("reason", JsonValue::str(skip_reason(check_type, baseline))),
                ]));
            }
            Some(res) => {
                for r in rules_list {
                    executed.push(py_str(r.get("id").unwrap_or(&JsonValue::Null)));
                }
                issues.extend(res);
            }
        }
    };

    let unit_rules: Vec<&JsonValue> = by_type.get(TYPE_UNIT).cloned().unwrap_or_default();
    let res_unit = if unit_rules.is_empty() {
        None
    } else {
        check_unit_consistency(units, profile, calc, &unit_rules)?
    };
    dispatch(
        TYPE_UNIT,
        res_unit,
        &unit_rules,
        &mut executed,
        &mut issues,
        &mut skipped,
    );

    let mag_rules: Vec<&JsonValue> = by_type.get(TYPE_MAGNITUDE).cloned().unwrap_or_default();
    let res_mag = if mag_rules.is_empty() {
        None
    } else {
        check_magnitude(pack, calc, &mag_rules)?
    };
    dispatch(
        TYPE_MAGNITUDE,
        res_mag,
        &mag_rules,
        &mut executed,
        &mut issues,
        &mut skipped,
    );

    let yoy_rules: Vec<&JsonValue> = by_type.get(TYPE_YOY).cloned().unwrap_or_default();
    let res_yoy = if yoy_rules.is_empty() {
        None
    } else {
        check_yoy(pack, calc, &yoy_rules, baseline)?
    };
    dispatch(
        TYPE_YOY,
        res_yoy,
        &yoy_rules,
        &mut executed,
        &mut issues,
        &mut skipped,
    );

    let int_rules: Vec<&JsonValue> = by_type.get(TYPE_INTENSITY).cloned().unwrap_or_default();
    let res_int = if int_rules.is_empty() {
        None
    } else {
        check_intensity(pack, profile, calc, &int_rules)?
    };
    dispatch(
        TYPE_INTENSITY,
        res_int,
        &int_rules,
        &mut executed,
        &mut issues,
        &mut skipped,
    );

    for v in by_type.values() {
        rules_total += v.len();
    }

    let mut counts = JsonValue::obj(vec![
        ("error", JsonValue::Int(0)),
        ("warning", JsonValue::Int(0)),
        ("info", JsonValue::Int(0)),
    ]);
    for issue in &issues {
        let lvl = issue
            .get("level")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        let cur = counts.get(&lvl).and_then(|v| v.as_i64()).unwrap_or(0);
        counts.set(&lvl, JsonValue::Int(cur + 1));
    }

    let rank = |lvl: &str| -> usize {
        LEVELS
            .iter()
            .position(|l| *l == lvl)
            .unwrap_or(LEVELS.len())
    };
    let mut ordered = issues.clone();
    ordered.sort_by(|a, b| {
        let la = a.get("level").and_then(|v| v.as_str()).unwrap_or("");
        let lb = b.get("level").and_then(|v| v.as_str()).unwrap_or("");
        let ka = (
            rank(la),
            a.get("rule_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            a.get("source_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        );
        let kb = (
            rank(lb),
            b.get("rule_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            b.get("source_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        );
        ka.cmp(&kb)
    });

    let mut exec_set: BTreeSet<String> = BTreeSet::new();
    for e in executed {
        exec_set.insert(e);
    }
    Ok(JsonValue::obj(vec![
        ("schema", JsonValue::str("ghg-qualityreport/v1")),
        ("coordinate", JsonValue::str(coord.key())),
        ("issues", JsonValue::Array(ordered.clone())),
        ("counts", counts),
        ("issue_count", JsonValue::Int(ordered.len() as i64)),
        ("rules_total", JsonValue::Int(rules_total as i64)),
        (
            "rules_executed",
            JsonValue::Array(exec_set.into_iter().map(JsonValue::str).collect()),
        ),
        ("rules_skipped", JsonValue::Array(skipped)),
    ]))
}

// ------------------------------------------------------------------ quota

#[derive(Clone)]
enum ParamVal {
    Raw(JsonValue),
    Dec(Option<PyDec>),
}

fn scalar_from_raw(v: Option<&JsonValue>, label: &str) -> Result<Option<PyDec>, OrganError> {
    let Some(v) = v else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    let inner: &JsonValue = if v.as_object().is_some() {
        match v.get("value") {
            None | Some(JsonValue::Null) => {
                return Err(gerr(format!("配额试算输入 {} 缺少 value 字段", label)));
            }
            Some(x) => x,
        }
    } else {
        v
    };
    match inner {
        JsonValue::Bool(_) | JsonValue::Float(_) | JsonValue::Array(_) | JsonValue::Object(_) => {
            Err(gerr(format!(
                "配额试算输入 {} 类型非法：{}",
                label,
                py_repr_str(inner.type_name())
            )))
        }
        JsonValue::Int(i) => Ok(Some(PyDec::from_i64(*i))),
        JsonValue::BigInt(s) => Ok(Some(PyDec::parse(s).ok_or_else(|| {
            gerr(format!(
                "配额试算输入 {} 无法解析为数值：{}",
                label,
                py_repr_str(s)
            ))
        })?)),
        JsonValue::Str(s) => match PyDec::parse(py_strip(s)) {
            Some(d) => Ok(Some(d)),
            None => Err(gerr(format!(
                "配额试算输入 {} 无法解析为数值：{}",
                label,
                py_repr_str(s)
            ))),
        },
        JsonValue::Null => Ok(None),
    }
}

fn scalar_param(
    params: &BTreeMap<String, ParamVal>,
    key: &str,
) -> Result<Option<PyDec>, OrganError> {
    match params.get(key) {
        None => Ok(None),
        Some(ParamVal::Dec(d)) => Ok(d.clone()),
        Some(ParamVal::Raw(v)) => scalar_from_raw(Some(v), key),
    }
}

struct QuotaInputs {
    benchmark_value: Option<PyDec>,
    correction_factor: Option<PyDec>,
    output: Option<PyDec>,
    historical_intensity: Option<PyDec>,
}

fn trial_inputs(params: &BTreeMap<String, ParamVal>) -> Result<QuotaInputs, OrganError> {
    Ok(QuotaInputs {
        benchmark_value: scalar_param(params, "benchmark_value")?,
        correction_factor: scalar_param(params, "correction_factor")?,
        output: scalar_param(params, "output")?,
        historical_intensity: scalar_param(params, "historical_intensity")?,
    })
}

fn quota_inputs_from_profile(
    profile: &JsonValue,
) -> Result<Vec<(String, Option<PyDec>)>, OrganError> {
    let mut explicit: Vec<(String, JsonValue)> = Vec::new();
    if let Some(obj) = profile.get("quota_inputs").filter(|v| v.truthy()) {
        if let Some(pairs) = obj.as_object() {
            for (k, v) in pairs {
                explicit.push((k.clone(), v.clone()));
            }
        }
    }
    if let Some(out_v) = profile.get("output") {
        if !out_v.is_null() {
            let has_output = explicit
                .iter()
                .find(|(k, _)| k == "output")
                .map(|(_, v)| !v.is_null())
                .unwrap_or(false);
            if !has_output {
                explicit.push(("output".to_string(), out_v.clone()));
            }
        }
    }
    let mut out = Vec::new();
    for (k, v) in explicit {
        out.push((k.clone(), scalar_from_raw(Some(&v), &k)?));
    }
    Ok(out)
}

fn pof(v: Option<&JsonValue>) -> &JsonValue {
    match v {
        Some(x) if x.truthy() => x,
        _ => empty_obj(),
    }
}

fn entry_of<'a>(pack: &'a JsonValue, path: &str) -> Option<&'a JsonValue> {
    let mut node = pack;
    for part in path.split('.') {
        node = node.get(part)?;
    }
    Some(node)
}

fn verified_entry(entry: Option<&JsonValue>, label: &str) -> Result<PyDec, OrganError> {
    let Some(e) = entry else {
        return Err(gerr(format!("配额参数缺失：{}", label)));
    };
    if e.as_object().is_none() {
        return Err(gerr(format!("配额参数缺失：{}", label)));
    }
    if e.get("status").and_then(|v| v.as_str()) != Some("verified")
        || e.get("value").map_or(true, |v| v.is_null())
    {
        return Err(gerr(format!("配额参数 {} 未核对（不得参与试算）", label)));
    }
    as_dec(e.get("value").unwrap())
}

fn resolve_param(
    entry: Option<&JsonValue>,
    label: &str,
    supplied: Option<&PyDec>,
) -> Result<(PyDec, String), OrganError> {
    if let Some(e) = entry {
        if e.as_object().is_some()
            && e.get("status").and_then(|v| v.as_str()) == Some("verified")
            && e.get("value").is_some_and(|v| !v.is_null())
        {
            return Ok((as_dec(e.get("value").unwrap())?, "ruleset".to_string()));
        }
    }
    if let Some(s) = supplied {
        return Ok((s.clone(), "caller".to_string()));
    }
    if let Some(e) = entry {
        if e.as_object().is_some()
            && e.get("status").and_then(|v| v.as_str()) == Some("input_required")
        {
            let note = {
                let clause = or_empty(e.get("clause"));
                match clause.get("note") {
                    Some(v) if v.truthy() => py_strip(&py_str(v)).to_string(),
                    _ => String::new(),
                }
            };
            return Err(gerr(format!(
                "配额参数 {} 需外部提供（规则包不承载该数值{}）；试算层不得静默取 0 —— 请通过参数显式给出",
                label,
                if !note.is_empty() { format!("：{}", note) } else { String::new() }
            )));
        }
    }
    Err(gerr(format!("配额参数 {} 不可用（未核对或缺失）", label)))
}

fn resolve_method(
    pack: &JsonValue,
    override_v: Option<&JsonValue>,
) -> Result<JsonValue, OrganError> {
    let quota = pof(pack.get("quota"));
    let allowed: Vec<String> = quota
        .get("allowed_methods")
        .filter(|v| v.truthy())
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(py_str).collect())
        .unwrap_or_default();
    let method: Option<&JsonValue> = match override_v {
        Some(v) if v.truthy() => Some(v),
        _ => quota.get("method").filter(|v| v.truthy()),
    };
    let Some(m) = method else {
        return Err(gerr("规则包未声明配额方法学（quota.method）"));
    };
    if !allowed.is_empty() {
        let ok = match m.as_str() {
            Some(s) => allowed.iter().any(|a| a == s),
            None => false,
        };
        if !ok {
            return Err(gerr(format!(
                "配额方法学 {} 不在规则包允许集合内：{}",
                m.py_repr(),
                list_repr(&allowed)
            )));
        }
    }
    Ok(m.clone())
}

fn derive_alpha(
    pack: &JsonValue,
    benchmark: &PyDec,
    intensity: &PyDec,
) -> Result<(PyDec, PyDec), OrganError> {
    let derivation = pof(pack.get("quota").and_then(|q| q.get("derivation")));
    let slope = verified_entry(derivation.get("slope"), "quota.derivation.slope")?;
    let band = verified_entry(derivation.get("band"), "quota.derivation.band")?;
    let cap = verified_entry(derivation.get("cap"), "quota.derivation.cap")?;
    if benchmark.is_zero() {
        return Err(gerr("行业平衡值（BP）为 0，无法计算碳排放强度偏离度"));
    }
    let x = benchmark
        .sub(intensity)
        .div(benchmark)
        .expect("nonzero benchmark");
    if x.cmp_val(&band) != Ordering::Less {
        return Ok((cap, x));
    }
    let neg_band = band.neg();
    if x.cmp_val(&neg_band) != Ordering::Greater {
        return Ok((cap.neg(), x));
    }
    Ok((slope.mul(&x), x))
}

fn compute_quota(
    pack: &JsonValue,
    coord: &Coord,
    actual: &PyDec,
    params: &BTreeMap<String, ParamVal>,
) -> Result<JsonValue, OrganError> {
    let quota = pof(pack.get("quota"));
    let override_v = match params.get("method") {
        Some(ParamVal::Raw(v)) => Some(v),
        _ => None,
    };
    let method_json = resolve_method(pack, override_v)?;
    let supplied = trial_inputs(params)?;
    let actual_value = actual.clone();
    let mut notes: Vec<String> = Vec::new();
    let mut allocated: Option<PyDec> = None;
    let mut parameters: Vec<(String, JsonValue)> = Vec::new();
    let method_s = method_json.as_str().unwrap_or("");

    if method_s == "none" {
        notes.push("规则包声明本坐标不适用配额试算（method=none），未产生配额量".to_string());
    } else if method_s == "benchmark" {
        let Some(output) = supplied.output.clone() else {
            return Err(gerr(
                "基准法试算需要产量/发电量（output）——试算层不得静默取 0",
            ));
        };
        let (benchmark, bm_source) = resolve_param(
            entry_of(pack, "quota.params.benchmark_value"),
            "quota.params.benchmark_value",
            supplied.benchmark_value.as_ref(),
        )?;
        let (factor, ff_source) = resolve_param(
            entry_of(pack, "quota.params.correction_factor"),
            "quota.params.correction_factor",
            supplied.correction_factor.as_ref(),
        )?;
        allocated = Some(output.mul(&benchmark).mul(&factor));
        parameters.push((
            "output".to_string(),
            JsonValue::str(to_text(&output, QUOTA_PLACES)),
        ));
        parameters.push((
            "benchmark_value".to_string(),
            JsonValue::obj(vec![
                ("value", JsonValue::str(to_text(&benchmark, QUOTA_PLACES))),
                ("source", JsonValue::str(bm_source)),
            ]),
        ));
        parameters.push((
            "correction_factor".to_string(),
            JsonValue::obj(vec![
                ("value", JsonValue::str(to_text(&factor, QUOTA_PLACES))),
                ("source", JsonValue::str(ff_source)),
            ]),
        ));
    } else if method_s == "intensity_coefficient" {
        let explicit_alpha = supplied.correction_factor.clone();
        let alpha: PyDec;
        let alpha_source: String;
        if let Some(a) = explicit_alpha {
            alpha = a;
            alpha_source = "caller".to_string();
            notes.push("强度系数 α 由调用方显式给定（未按偏离度分段推导）".to_string());
        } else {
            let Some(output) = supplied.output.clone() else {
                return Err(gerr(
                    "强度系数法推导 α 需要产量（output）以计算企业实际强度 Ii；或直接显式给出 correction_factor",
                ));
            };
            let (benchmark, bm_source) = resolve_param(
                entry_of(pack, "quota.params.benchmark_value"),
                "quota.params.benchmark_value",
                supplied.benchmark_value.as_ref(),
            )?;
            let intensity = actual_value.div(&output).expect("nonzero output");
            let (a, dev) = derive_alpha(pack, &benchmark, &intensity)?;
            alpha = a;
            alpha_source = "derived".to_string();
            parameters.push((
                "benchmark_value".to_string(),
                JsonValue::obj(vec![
                    ("value", JsonValue::str(to_text(&benchmark, QUOTA_PLACES))),
                    ("source", JsonValue::str(bm_source)),
                ]),
            ));
            parameters.push((
                "output".to_string(),
                JsonValue::str(to_text(&output, QUOTA_PLACES)),
            ));
            parameters.push((
                "intensity".to_string(),
                JsonValue::str(to_text(&intensity, QUOTA_PLACES)),
            ));
            parameters.push((
                "deviation".to_string(),
                JsonValue::str(to_text(&dev, QUOTA_PLACES)),
            ));
        }
        let one_plus = PyDec::from_i64(1).add(&alpha);
        allocated = Some(actual_value.mul(&one_plus));
        parameters.push((
            "correction_factor".to_string(),
            JsonValue::obj(vec![
                ("value", JsonValue::str(to_text(&alpha, QUOTA_PLACES))),
                ("source", JsonValue::str(alpha_source)),
            ]),
        ));
    } else if method_s == "historical_intensity" {
        let Some(output) = supplied.output.clone() else {
            return Err(gerr("历史强度法试算需要产量（output）——试算层不得静默取 0"));
        };
        let Some(intensity) = supplied.historical_intensity.clone() else {
            return Err(gerr(
                "历史强度法试算需要历史强度（historical_intensity）——试算层不得静默取 0",
            ));
        };
        allocated = Some(output.mul(&intensity));
        parameters.push((
            "output".to_string(),
            JsonValue::str(to_text(&output, QUOTA_PLACES)),
        ));
        parameters.push((
            "historical_intensity".to_string(),
            JsonValue::obj(vec![
                ("value", JsonValue::str(to_text(&intensity, QUOTA_PLACES))),
                ("source", JsonValue::str("caller")),
            ]),
        ));
    } else {
        return Err(gerr(format!(
            "未实现的配额方法学：{}",
            method_json.py_repr()
        )));
    }

    let (gap, gap_ratio, status) = match &allocated {
        None => (None, None, "not_applicable"),
        Some(alloc) => {
            let gap = alloc.sub(&actual_value);
            let ratio = if actual_value.is_zero() {
                None
            } else {
                Some(gap.div(&actual_value).expect("nonzero actual"))
            };
            (Some(gap), ratio, "ok")
        }
    };
    let disclaimer = pof(pack.get("report"))
        .get("disclaimer")
        .cloned()
        .unwrap_or(JsonValue::Null);
    Ok(JsonValue::obj(vec![
        ("schema", JsonValue::str("ghg-quotaresult/v1")),
        ("coordinate", JsonValue::str(coord.key())),
        ("method", method_json.clone()),
        (
            "method_clause",
            quota
                .get("method_clause")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        ("status", JsonValue::str(status)),
        (
            "actual",
            JsonValue::str(to_text(&actual_value, QUOTA_PLACES)),
        ),
        (
            "allocated",
            match &allocated {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(to_text(v, QUOTA_PLACES)),
            },
        ),
        (
            "gap",
            match &gap {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(to_text(v, QUOTA_PLACES)),
            },
        ),
        (
            "gap_ratio",
            match &gap_ratio {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(to_text(v, QUOTA_PLACES)),
            },
        ),
        ("actual_raw", JsonValue::str(actual_value.to_py_str())),
        (
            "allocated_raw",
            match &allocated {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(v.to_py_str()),
            },
        ),
        (
            "gap_raw",
            match &gap {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(v.to_py_str()),
            },
        ),
        (
            "gap_ratio_raw",
            match &gap_ratio {
                None => JsonValue::Null,
                Some(v) => JsonValue::str(v.to_py_str()),
            },
        ),
        ("unit", JsonValue::str(UNIT_EMISSION)),
        ("parameters", JsonValue::Object(parameters)),
        (
            "notes",
            JsonValue::Array(notes.into_iter().map(JsonValue::str).collect()),
        ),
        ("disclaimer_required", JsonValue::Bool(true)),
        ("disclaimer", disclaimer),
    ]))
}

// ------------------------------------------------------------------ organ entry

fn validate_subject(subject: &JsonValue) -> Result<(), OrganError> {
    if subject.as_object().is_none() {
        return Err(gerr(format!(
            "输入必须是 JSON 对象，得到 {}",
            subject.type_name()
        )));
    }
    let profile = subject.get("profile");
    let Some(profile) = profile.filter(|p| p.as_object().is_some()) else {
        return Err(gerr("缺少 profile（企业排放档案）"));
    };
    match profile.get("sources") {
        None => {}
        Some(JsonValue::Array(items)) => {
            for item in items {
                let sid_ok = item.get("source_id").is_some_and(|v| v.truthy());
                if item.as_object().is_none() || !sid_ok {
                    return Err(gerr("profile.sources 条目必须是含 source_id 的对象"));
                }
            }
        }
        Some(_) => return Err(gerr("profile.sources 必须是数组")),
    }
    match subject.get("baseline") {
        None | Some(JsonValue::Null) => {}
        Some(JsonValue::Object(_)) => {}
        Some(_) => return Err(gerr("baseline 必须是对象（上一年度档案）")),
    }
    match subject.get("scopes") {
        None | Some(JsonValue::Null) => {}
        Some(JsonValue::Array(items)) => {
            if items.is_empty() {
                return Err(gerr("scopes 必须是非空数组（calc / check / quota）"));
            }
            for scope in items {
                let s = scope.as_str();
                if s.map_or(true, |x| !ALL_SCOPES.contains(&x)) {
                    return Err(gerr(format!("未知检查路径：{}", scope.py_repr())));
                }
            }
        }
        Some(_) => return Err(gerr("scopes 必须是非空数组（calc / check / quota）")),
    }
    Ok(())
}

fn gate_findings(
    index: &RulesIndex,
    coord: &Coord,
    scopes: &[String],
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    let mut findings = Vec::new();
    for scope in scopes {
        let report = index.gate_report(coord, Some(scope))?;
        if matches!(report.get("effective"), Some(JsonValue::Bool(true))) {
            continue;
        }
        let pending_count = report
            .get("pending_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let entries: Vec<String> = report
            .get("pending")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .take(5)
                    .map(|p| p.get("entry").map(py_str).unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        let anchor: &Clause = basis.anchor(C_GATE)?;
        let f = Finding::new(
            format!("{}:{}", RULE_GATE, scope),
            FAIL,
            format!(
                "坐标 {} 的 {} 路径门控拦截：{} 项未核对（{}）",
                coord.key(),
                scope,
                pending_count,
                entries.join("、")
            ),
            Some(anchor),
        )
        .evidence_entries(vec![
            ("coordinate".to_string(), JsonValue::str(coord.key())),
            ("scope".to_string(), JsonValue::str(scope.clone())),
            (
                "pending".to_string(),
                report.get("pending").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        findings.push(f);
    }
    Ok(findings)
}

fn source_findings(result: &JsonValue, basis: &Basis) -> Result<Vec<Finding>, OrganError> {
    let mut findings = Vec::new();
    let sources = result
        .get("boundary")
        .and_then(|b| b.get("sources"))
        .and_then(|s| s.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for source in &sources {
        let sid = source.get("id").map(py_str).unwrap_or_default();
        let reason = source.get("reason").map(py_str).unwrap_or_default();
        let included = matches!(source.get("included"), Some(JsonValue::Bool(true)));
        let verdict = if included { PASS } else { NOT_APPLICABLE };
        let anchor = basis.anchor(C_BOUNDARY)?;
        let f = Finding::new(
            format!("{}:{}", RULE_SOURCE, sid),
            verdict,
            format!("{}：{}", sid, reason),
            Some(anchor),
        )
        .evidence_entries(vec![
            ("source_id".to_string(), JsonValue::str(sid.clone())),
            (
                "category".to_string(),
                source.get("category").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "required".to_string(),
                source.get("required").cloned().unwrap_or(JsonValue::Null),
            ),
            ("included".to_string(), JsonValue::Bool(included)),
        ]);
        findings.push(f);
    }
    let lines = result
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let unit = result.get("unit").map(py_str).unwrap_or_default();
    for line in &lines {
        let sid = line.get("source_id").map(py_str).unwrap_or_default();
        let activity = line.get("activity").cloned().unwrap_or(JsonValue::Null);
        let act_value = activity
            .get("value")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        let act_unit = or_dash(activity.get("unit"));
        let factor = line.get("factor").cloned().unwrap_or(JsonValue::Null);
        let factor_value = factor.get("value").map(py_str).unwrap_or_default();
        let factor_source = factor.get("source").map(py_str).unwrap_or_default();
        let oxidation = line.get("oxidation_rate").map(py_str).unwrap_or_default();
        let emission = line.get("emission").map(py_str).unwrap_or_default();
        let anchor = basis.anchor(C_FACTOR_PRIORITY)?;
        let f = Finding::new(
            format!("{}:{}", RULE_LINE, sid),
            PASS,
            format!(
                "{}：活动数据 {} {} × 因子 {}（{}）× 氧化率 {} = {} {}",
                sid, act_value, act_unit, factor_value, factor_source, oxidation, emission, unit
            ),
            Some(anchor),
        )
        .evidence_entries(vec![
            ("source_id".to_string(), JsonValue::str(sid.clone())),
            (
                "activity".to_string(),
                line.get("activity").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "activity_base".to_string(),
                line.get("activity_base")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "factor".to_string(),
                line.get("factor").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "factor_base".to_string(),
                line.get("factor_base").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "oxidation_rate".to_string(),
                line.get("oxidation_rate")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "emission".to_string(),
                line.get("emission").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "unit_chain".to_string(),
                line.get("unit_chain").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "provenance".to_string(),
                line.get("provenance").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        findings.push(f);
    }
    Ok(findings)
}

fn quality_findings(report: &JsonValue, basis: &Basis) -> Result<Vec<Finding>, OrganError> {
    let mut findings = Vec::new();
    let issues = report
        .get("issues")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for issue in &issues {
        let level = issue.get("level").map(py_str).unwrap_or_default();
        let verdict = if level == "error" {
            FAIL
        } else {
            NOT_APPLICABLE
        };
        let rule_id = issue.get("rule_id").map(py_str).unwrap_or_default();
        let source_id = issue.get("source_id").and_then(|v| v.as_str());
        let src_label = match source_id {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => "facility".to_string(),
        };
        let message = issue.get("message").map(py_str).unwrap_or_default();
        let advice = issue.get("advice").map(|v| v.truthy()).unwrap_or(false);
        let advice_part = if advice {
            format!("— {}", issue.get("advice").map(py_str).unwrap_or_default())
        } else {
            String::new()
        };
        let anchor = basis.anchor(C_QUALITY)?;
        let f = Finding::new(
            format!("{}:{}:{}", RULE_QUALITY, rule_id, src_label),
            verdict,
            format!("{}（{}）{}", message, level, advice_part),
            Some(anchor),
        )
        .evidence_entries(vec![
            (
                "rule_id".to_string(),
                issue.get("rule_id").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "type".to_string(),
                issue.get("type").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "level".to_string(),
                issue.get("level").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "source_id".to_string(),
                issue.get("source_id").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "clause".to_string(),
                issue.get("clause").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        findings.push(f);
    }
    let skips = report
        .get("rules_skipped")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for skip in &skips {
        let typ = skip.get("type").map(py_str).unwrap_or_default();
        let reason = skip.get("reason").map(py_str).unwrap_or_default();
        let rule_ids: Vec<String> = skip
            .get("rule_ids")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(py_str).collect())
            .unwrap_or_default();
        let anchor = basis.anchor(C_QUALITY)?;
        let f = Finding::new(
            format!("{}:{}", RULE_QUALITY_SKIP, typ),
            NOT_APPLICABLE,
            format!(
                "校核检查 {} 未执行：{}（规则 {}）",
                typ,
                reason,
                rule_ids.join("、")
            ),
            Some(anchor),
        )
        .evidence_entries(vec![
            (
                "type".to_string(),
                skip.get("type").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "reason".to_string(),
                skip.get("reason").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "rule_ids".to_string(),
                skip.get("rule_ids").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        findings.push(f);
    }
    Ok(findings)
}

fn quota_findings(report: &JsonValue, basis: &Basis) -> Result<Vec<Finding>, OrganError> {
    let status = report.get("status").map(py_str).unwrap_or_default();
    let method = report.get("method").map(py_str).unwrap_or_default();
    if status == "not_applicable" {
        let notes: Vec<String> = report
            .get("notes")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(py_str).collect())
            .unwrap_or_default();
        let notes_text = if notes.is_empty() {
            "无备注".to_string()
        } else {
            notes.join("；")
        };
        let anchor = basis.anchor(C_QUOTA)?;
        let f = Finding::new(
            RULE_QUOTA,
            NOT_APPLICABLE,
            format!("配额试算不适用（method={}）：{}", method, notes_text),
            Some(anchor),
        )
        .evidence_entries(vec![
            (
                "method".to_string(),
                report.get("method").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "status".to_string(),
                report.get("status").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "disclaimer_required".to_string(),
                report
                    .get("disclaimer_required")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
        ]);
        return Ok(vec![f]);
    }
    let anchor = basis.anchor(C_QUOTA)?;
    let f = Finding::new(
        RULE_QUOTA,
        PASS,
        format!(
            "配额试算（method={}）：配额 {} {}，实际排放 {} {}，缺口 {}（{}）",
            method,
            str_opt(report.get("allocated")),
            str_opt(report.get("unit")),
            str_opt(report.get("actual")),
            str_opt(report.get("unit")),
            str_opt(report.get("gap")),
            str_opt(report.get("gap_ratio"))
        ),
        Some(anchor),
    )
    .evidence_entries(vec![
        (
            "method".to_string(),
            report.get("method").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "status".to_string(),
            report.get("status").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "allocated".to_string(),
            report.get("allocated").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "actual".to_string(),
            report.get("actual").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "gap".to_string(),
            report.get("gap").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "gap_ratio".to_string(),
            report.get("gap_ratio").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "parameters".to_string(),
            report.get("parameters").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "disclaimer_required".to_string(),
            report
                .get("disclaimer_required")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "disclaimer".to_string(),
            report.get("disclaimer").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    Ok(vec![f])
}

fn old_standard_coord(index: &RulesIndex, coord: &Coord) -> Option<Coord> {
    for standard in index.standards() {
        if standard == coord.standard {
            continue;
        }
        if let Ok(candidate) = index.resolve(&standard, coord.year, &coord.industry) {
            return Some(candidate);
        }
    }
    None
}

fn finding_counts(findings: &[Finding]) -> (i64, i64, i64) {
    let mut p = 0;
    let mut f = 0;
    let mut na = 0;
    for x in findings {
        if x.verdict == PASS {
            p += 1;
        } else if x.verdict == FAIL {
            f += 1;
        } else if x.verdict == NOT_APPLICABLE {
            na += 1;
        }
    }
    (p, f, na)
}

fn find_all(
    payload: &JsonValue,
    coord: &Coord,
    scopes: &[String],
    index: &RulesIndex,
    units: &UnitTable,
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    let mut findings: Vec<Finding> = Vec::new();
    let gate = gate_findings(index, coord, scopes, basis)?;
    let mut gate_blocked: BTreeSet<String> = BTreeSet::new();
    for f in &gate {
        for (k, v) in &f.evidence {
            if k == "scope" {
                gate_blocked.insert(py_str(v));
            }
        }
    }
    findings.extend(gate);

    let mut result: Option<JsonValue> = None;
    if scopes.iter().any(|s| s == "calc") && !gate_blocked.contains("calc") {
        let pack = index.effective_ruleset(coord, "calc")?;
        let res = compute(payload, coord, pack, units)?;
        findings.extend(source_findings(&res, basis)?);
        if let Some(old_coord) = old_standard_coord(index, coord) {
            let diff = diff_boundary(&old_coord, coord, index)?;
            let anchor = basis.anchor(C_BOUNDARY)?;
            let f = Finding::new(
                RULE_BOUNDARY_DIFF,
                PASS,
                format!(
                    "双标尺边界差异：{} → {}；新增 {} / 废止 {} / 口径调整 {} / 不变 {}",
                    str_opt(diff.get("base")),
                    str_opt(diff.get("target")),
                    str_opt(diff.get("added_count")),
                    str_opt(diff.get("removed_count")),
                    str_opt(diff.get("adjusted_count")),
                    str_opt(diff.get("unchanged_count"))
                ),
                Some(anchor),
            )
            .evidence_entries(vec![
                (
                    "base".to_string(),
                    diff.get("base").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "target".to_string(),
                    diff.get("target").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "added".to_string(),
                    diff.get("added").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "removed".to_string(),
                    diff.get("removed").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "adjusted".to_string(),
                    diff.get("adjusted").cloned().unwrap_or(JsonValue::Null),
                ),
            ]);
            findings.push(f);
        }
        result = Some(res);
    }

    let needs_result = (scopes.iter().any(|s| s == "check") || scopes.iter().any(|s| s == "quota"))
        && !gate_blocked.contains("calc");
    if result.is_none() && needs_result {
        let pack = index.effective_ruleset(coord, "calc")?;
        result = Some(compute(payload, coord, pack, units)?);
    }

    if scopes.iter().any(|s| s == "check") && !gate_blocked.contains("check") {
        if let Some(res) = result.as_ref() {
            let pack = index.effective_ruleset(coord, "check")?;
            let baseline = payload.get("baseline");
            let baseline_calc = match baseline {
                Some(b) if b.as_object().is_some() => {
                    let bpack = index.effective_ruleset(coord, "calc")?;
                    Some(compute(b, coord, bpack, units)?)
                }
                _ => None,
            };
            let report = run_checks(
                payload,
                res,
                coord,
                pack,
                Some(units),
                baseline_calc.as_ref(),
            )?;
            findings.extend(quality_findings(&report, basis)?);
        } else {
            let anchor = basis.anchor(C_GATE)?;
            let f = Finding::new(
                format!("{}:{}", RULE_QUALITY_SKIP, "calc_dependency"),
                NOT_APPLICABLE,
                "校核路径未执行：核算路径门控拦截，校核依赖核算结果",
                Some(anchor),
            )
            .evidence_entries(vec![
                ("scope".to_string(), JsonValue::str("check")),
                ("reason".to_string(), JsonValue::str("calc_gate_blocked")),
            ]);
            findings.push(f);
        }
    }

    if scopes.iter().any(|s| s == "quota") && !gate_blocked.contains("quota") {
        if result.is_none() {
            let anchor = basis.anchor(C_GATE)?;
            let f = Finding::new(
                format!("{}:{}", RULE_QUOTA, "calc_dependency"),
                NOT_APPLICABLE,
                "配额路径未执行：核算路径门控拦截，试算依赖核算结果",
                Some(anchor),
            )
            .evidence_entries(vec![
                ("scope".to_string(), JsonValue::str("quota")),
                ("reason".to_string(), JsonValue::str("calc_gate_blocked")),
            ]);
            findings.push(f);
        } else {
            let pack = index.effective_ruleset(coord, "quota")?;
            let mut params: BTreeMap<String, ParamVal> = BTreeMap::new();
            if let Some(obj) = payload.get("quota_params").filter(|v| v.truthy()) {
                if let Some(pairs) = obj.as_object() {
                    for (k, v) in pairs {
                        params.insert(k.clone(), ParamVal::Raw(v.clone()));
                    }
                }
            }
            for (k, v) in quota_inputs_from_profile(payload)? {
                params.entry(k).or_insert(ParamVal::Dec(v));
            }
            let total_raw = result
                .as_ref()
                .and_then(|r| r.get("total_raw"))
                .and_then(|v| v.as_str())
                .unwrap_or("0");
            let actual = as_dec_str(total_raw)?;
            let quota_report = compute_quota(pack, coord, &actual, &params)?;
            findings.extend(quota_findings(&quota_report, basis)?);
        }
    }

    let (pass_n, fail_n, na_n) = finding_counts(&findings);
    let anchor = basis.anchor(C_THREE_AXIS)?;
    let result_ref = result.as_ref();
    let f = Finding::new(
        RULE_RESULT,
        PASS,
        format!(
            "三维核查完成（{}）：pass {} / fail {} / na {}",
            coord.key(),
            pass_n,
            fail_n,
            na_n
        ),
        Some(anchor),
    )
    .evidence_entries(vec![
        ("coordinate".to_string(), JsonValue::str(coord.key())),
        (
            "scopes".to_string(),
            JsonValue::Array(scopes.iter().map(|s| JsonValue::str(s.clone())).collect()),
        ),
        (
            "counts".to_string(),
            JsonValue::obj(vec![
                ("pass", JsonValue::Int(pass_n)),
                ("fail", JsonValue::Int(fail_n)),
                ("not_applicable", JsonValue::Int(na_n)),
            ]),
        ),
        (
            "total".to_string(),
            result_ref
                .and_then(|r| r.get("total"))
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "line_count".to_string(),
            result_ref
                .and_then(|r| r.get("line_count"))
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
    ]);
    findings.push(f);
    Ok(findings)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包快照 {} 核对，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    validate_subject(subject)?;
    let data_ref = ghg_data();
    let profile = subject.get("profile").unwrap();
    let mut payload = profile.clone();
    if let Some(b) = subject.get("baseline") {
        if !b.is_null() {
            payload.set("baseline", b.clone());
        }
    }
    if let Some(q) = subject.get("quota_params") {
        if !q.is_null() {
            payload.set("quota_params", q.clone());
        }
    }
    let index = RulesIndex::new(data_ref);
    let coord = parse_payload_coordinate(&payload, &index)?;
    let scopes: Vec<String> = match subject.get("scopes") {
        Some(JsonValue::Array(items)) if !items.is_empty() => items.iter().map(py_str).collect(),
        _ => vec!["calc".to_string()],
    };
    let units = UnitTable::new(data_ref.units)?;
    let findings = find_all(&payload, &coord, &scopes, &index, &units, basis)?;
    to_records(findings)
}
