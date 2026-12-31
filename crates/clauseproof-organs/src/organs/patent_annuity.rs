//! Organ patent-annuity — 1:1 port of legacy src/clauseproof/packs/patent-annuity/.

use clauseproof_core::basis::Basis;
use clauseproof_core::data;
use clauseproof_core::finding::{to_records, Finding, FAIL, NOT_APPLICABLE, PASS};
use clauseproof_core::pyutil::py_strip;
use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, py_str, JsonValue};
use organ_core::ledger::Record;
use std::cmp::Ordering;
use std::sync::OnceLock;

const VERSION: &str = "2026-10-14";
const RULE_ANNUITY: &str = "patent.annuity";
const RULE_LATE: &str = "patent.late";
const RULE_REDUCTION: &str = "patent.reduction";
const RULE_PORTFOLIO: &str = "patent.portfolio";
const CLAUSE_GATE: &str = "contract.gate";
const CLAUSE_LEDGER: &str = "contract.ledger";
const ALLOWED_KEYS: [&str; 7] = [
    "case_id",
    "patent",
    "late",
    "reduction",
    "portfolio",
    "note",
    "preview",
];
const POLICY_KEYS: [&str; 8] = [
    "reduction.threshold.individual_monthly_income",
    "reduction.threshold.individual_annual_income",
    "reduction.threshold.entity_taxable_income",
    "reduction.rate.sole",
    "reduction.rate.combined",
    "reduction.threshold.effective_from",
    "reduction.open_license_discount",
    "reduction.no_double_benefit",
];
const RELATED_FEE_KEYS: [(&str, &str); 2] = [
    ("check.fee.ruc", "恢复权利请求费"),
    ("check.fee.evaluation_report", "专利权评价报告请求费"),
];

// --------------------------------------------------------------------- Decimal

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dec {
    mant: i128,
    exp: i32,
}

impl Dec {
    fn from_i64(v: i64) -> Dec {
        Dec {
            mant: v as i128,
            exp: 0,
        }
    }
    fn parse_str(s: &str) -> Option<Dec> {
        let s = py_strip(s);
        if s.is_empty() {
            return None;
        }
        let (neg, s) = match s.as_bytes()[0] {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let (body, exp) = match s.find(['e', 'E']) {
            Some(i) => (&s[..i], s[i + 1..].parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (int_part, frac_part) = match body.find('.') {
            Some(i) => (&body[..i], &body[i + 1..]),
            None => (body, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            return None;
        }
        if !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let digits = format!("{}{}", int_part, frac_part);
        let mut m: i128 = digits.parse().ok()?;
        if neg {
            m = -m;
        }
        Some(Dec {
            mant: m,
            exp: exp - frac_part.len() as i32,
        })
    }
    fn align(a: Dec, b: Dec) -> (i128, i128, i32) {
        let e = a.exp.min(b.exp);
        let sa = (a.exp - e) as u32;
        let sb = (b.exp - e) as u32;
        (a.mant * 10i128.pow(sa), b.mant * 10i128.pow(sb), e)
    }
    fn cmp_dec(&self, o: &Dec) -> Ordering {
        let (a, b, _) = Dec::align(*self, *o);
        a.cmp(&b)
    }
    fn add(&self, o: &Dec) -> Dec {
        let (a, b, e) = Dec::align(*self, *o);
        Dec {
            mant: a + b,
            exp: e,
        }
    }
    fn sub(&self, o: &Dec) -> Dec {
        let (a, b, e) = Dec::align(*self, *o);
        Dec {
            mant: a - b,
            exp: e,
        }
    }
    fn mul(&self, o: &Dec) -> Dec {
        Dec {
            mant: self.mant * o.mant,
            exp: self.exp + o.exp,
        }
    }
    /// quantize to 0.01 with ROUND_HALF_UP (away from zero on ties).
    fn quantize(&self) -> Dec {
        let target = -2i32;
        if self.exp >= target {
            Dec {
                mant: self.mant * 10i128.pow((self.exp - target) as u32),
                exp: target,
            }
        } else {
            let p = 10i128.pow((target - self.exp) as u32);
            let neg = self.mant < 0;
            let a = self.mant.abs();
            let q = a / p;
            let r = a % p;
            let mut m = q;
            if r * 2 >= p {
                m += 1;
            }
            Dec {
                mant: if neg { -m } else { m },
                exp: target,
            }
        }
    }
    fn to_i64(self) -> i64 {
        if self.exp >= 0 {
            (self.mant * 10i128.pow(self.exp as u32)) as i64
        } else {
            (self.mant / 10i128.pow((-self.exp) as u32)) as i64
        }
    }
    fn fmt_py(&self) -> String {
        let neg = self.mant < 0;
        let digits = self.mant.abs().to_string();
        let out = if self.exp >= 0 {
            format!("{}{}", digits, "0".repeat(self.exp as usize))
        } else {
            let point = digits.len() as i32 + self.exp;
            if point > 0 {
                format!(
                    "{}.{}",
                    &digits[..point as usize],
                    &digits[point as usize..]
                )
            } else {
                format!("0.{}{}", "0".repeat((-point) as usize), digits)
            }
        };
        if neg {
            format!("-{}", out)
        } else {
            out
        }
    }
}

fn json_to_dec(v: &JsonValue) -> Option<Dec> {
    match v {
        JsonValue::Int(i) => Some(Dec::from_i64(*i)),
        JsonValue::BigInt(s) => Dec::parse_str(s),
        JsonValue::Float(f) => Dec::parse_str(&py_float_repr(*f)),
        JsonValue::Str(s) => Dec::parse_str(s),
        _ => None,
    }
}

// --------------------------------------------------------------------- Date

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Date {
    y: i32,
    m: i32,
    d: i32,
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: i32) -> i32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl Date {
    fn new(y: i32, m: i32, d: i32) -> Option<Date> {
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) {
            return None;
        }
        if d < 1 || d > days_in_month(y, m) {
            return None;
        }
        Some(Date { y, m, d })
    }
    fn from_iso(s: &str) -> Option<Date> {
        let b = s.as_bytes();
        if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
            if !(0..10).all(|i| i == 4 || i == 7 || b[i].is_ascii_digit()) {
                return None;
            }
            let y = s[0..4].parse::<i32>().ok()?;
            let m = s[5..7].parse::<i32>().ok()?;
            let d = s[8..10].parse::<i32>().ok()?;
            return Date::new(y, m, d);
        }
        if b.len() == 8 && b.iter().all(|c| c.is_ascii_digit()) {
            let y = s[0..4].parse::<i32>().ok()?;
            let m = s[4..6].parse::<i32>().ok()?;
            let d = s[6..8].parse::<i32>().ok()?;
            return Date::new(y, m, d);
        }
        None
    }
    fn days(self) -> i64 {
        let y = if self.m <= 2 {
            self.y as i64 - 1
        } else {
            self.y as i64
        };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = (self.m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + self.d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }
    fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
}

fn add_calendar_months(d: Date, months: i64) -> Date {
    let m0 = d.m as i64 - 1 + months;
    let y = d.y as i64 + m0.div_euclid(12);
    let m = m0.rem_euclid(12) as i32 + 1;
    let day = d.d.min(days_in_month(y as i32, m));
    Date {
        y: y as i32,
        m,
        d: day,
    }
}

// --------------------------------------------------------------------- rules

struct Entry {
    key: String,
    kind: String,
    status: String,
    scopes: Vec<String>,
    doc_no: String,
    clause: String,
    url: String,
    retrieved: String,
    value: Option<JsonValue>,
    ladder: Vec<JsonValue>,
    ruleset_id: String,
    ruleset_version: String,
}

impl Entry {
    fn has_value(&self) -> bool {
        if self.kind == "ladder" {
            !self.ladder.is_empty()
        } else {
            self.value.is_some()
        }
    }
    fn decimal(&self) -> Option<Dec> {
        match &self.value {
            Some(JsonValue::Int(i)) => Some(Dec::from_i64(*i)),
            Some(JsonValue::BigInt(s)) => Dec::parse_str(s),
            Some(JsonValue::Str(s)) => Dec::parse_str(s),
            _ => None,
        }
    }
}

struct Ruleset {
    id: String,
    version: String,
    title: String,
    doc_no: String,
    anchor_from: String,
    anchor_to: String,
    sha256: JsonValue,
    entries: Vec<Entry>,
}

struct Library {
    manifest_schema: JsonValue,
    rulesets: Vec<Ruleset>,
    scopes: Vec<String>,
}

fn or_str(v: Option<&JsonValue>) -> String {
    match v {
        Some(x) if x.truthy() => py_str(x),
        _ => String::new(),
    }
}

fn load_ruleset(raw: &JsonValue, sha: JsonValue) -> Result<Ruleset, String> {
    let schema = raw.get("schema").cloned().unwrap_or(JsonValue::Null);
    if schema.as_str() != Some("patfee.ruleset/v1") {
        return Err(format!("ruleset schema 不符: {}", schema.py_repr()));
    }
    let id = or_str(raw.get("id"));
    let version = or_str(raw.get("version"));
    if id.is_empty() || version.is_empty() {
        return Err("ruleset 缺少 id/version".to_string());
    }
    let mut entries: Vec<Entry> = vec![];
    if let Some(arr) = raw.get("entries").and_then(|v| v.as_array()) {
        for item in arr {
            let key = or_str(item.get("key"));
            if key.is_empty() {
                return Err(format!("规则条目缺少 key（ruleset={}）", id));
            }
            let status_val = item
                .get("status")
                .filter(|v| v.truthy())
                .cloned()
                .unwrap_or_else(|| JsonValue::str("pending"));
            let status = py_str(&status_val);
            if !["verified", "pending", "input_required"].contains(&status.as_str()) {
                return Err(format!(
                    "规则条目 {} 的 status 非法: {}",
                    key,
                    status_val.py_repr()
                ));
            }
            let basis = item.get("basis");
            let bstr = |k: &str| -> String {
                basis
                    .and_then(|b| b.get(k))
                    .filter(|v| v.truthy())
                    .map(py_str)
                    .unwrap_or_default()
            };
            let value = match item.get("value") {
                None | Some(JsonValue::Null) => None,
                Some(v) => Some(v.clone()),
            };
            let scopes = item
                .get("scopes")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(py_str).collect())
                .unwrap_or_default();
            let ladder = item
                .get("ladder")
                .and_then(|v| v.as_array())
                .map(|a| a.to_vec())
                .unwrap_or_default();
            if entries.iter().any(|e: &Entry| e.key == key) {
                return Err(format!("ruleset {} 条目 key 重复: {}", id, key));
            }
            entries.push(Entry {
                key,
                kind: match item.get("kind").filter(|v| v.truthy()) {
                    Some(v) => py_str(v),
                    None => "scalar".to_string(),
                },
                status,
                scopes,
                doc_no: bstr("doc_no"),
                clause: bstr("clause"),
                url: bstr("url"),
                retrieved: bstr("retrieved"),
                value,
                ladder,
                ruleset_id: id.clone(),
                ruleset_version: version.clone(),
            });
        }
    }
    Ok(Ruleset {
        id,
        version,
        title: or_str(raw.get("title")),
        doc_no: or_str(raw.get("doc_no")),
        anchor_from: or_str(raw.get("anchor_from")),
        anchor_to: or_str(raw.get("anchor_to")),
        sha256: sha,
        entries,
    })
}

fn load_library() -> Result<Library, String> {
    let manifest = data::json_static("patent-annuity", "rules-manifest.json");
    let schema = manifest.get("schema").cloned().unwrap_or(JsonValue::Null);
    if schema.as_str() != Some("patfee.rules.manifest/v1") {
        return Err(format!("manifest schema 不符: {}", schema.py_repr()));
    }
    let mut rulesets: Vec<Ruleset> = vec![];
    if let Some(arr) = manifest.get("rulesets").and_then(|v| v.as_array()) {
        for meta in arr {
            let fname = meta.get("file").and_then(|v| v.as_str()).unwrap_or("");
            if fname.is_empty() {
                let idr = meta
                    .get("id")
                    .map(|v| v.py_repr())
                    .unwrap_or_else(|| "None".to_string());
                return Err(format!("manifest 条目缺少 file: {}", idr));
            }
            let raw = data::json_static("patent-annuity", fname);
            let mid = meta.get("id").cloned().unwrap_or(JsonValue::Null);
            let mver = meta.get("version").cloned().unwrap_or(JsonValue::Null);
            let raw_id = raw.get("id").cloned().unwrap_or(JsonValue::Null);
            let raw_ver = raw.get("version").cloned().unwrap_or(JsonValue::Null);
            if raw_id.as_str() != mid.as_str() {
                return Err(format!(
                    "manifest 与 ruleset id 不一致: {} vs {}",
                    mid.py_repr(),
                    raw_id.py_repr()
                ));
            }
            if raw_ver.as_str() != mver.as_str() {
                return Err(format!(
                    "manifest 与 ruleset version 不一致: {} {} vs {}",
                    py_str(&mid),
                    mver.py_repr(),
                    raw_ver.py_repr()
                ));
            }
            let sha = meta.get("sha256").cloned().unwrap_or(JsonValue::Null);
            rulesets.push(load_ruleset(raw, sha)?);
        }
    }
    let scopes: Vec<String> = match manifest.get("scopes").and_then(|v| v.as_array()) {
        Some(a) if !a.is_empty() => a.iter().map(py_str).collect(),
        _ => vec!["calc".to_string()],
    };
    Ok(Library {
        manifest_schema: schema,
        rulesets,
        scopes,
    })
}

fn library() -> Result<&'static Library, OrganError> {
    static LIB: OnceLock<Result<Library, String>> = OnceLock::new();
    let r = LIB.get_or_init(load_library);
    match r {
        Ok(lib) => Ok(lib),
        Err(msg) => Err(OrganError::value_error(msg.clone())),
    }
}

impl Library {
    fn entry(&self, key: &str) -> Option<&Entry> {
        for rs in &self.rulesets {
            for e in &rs.entries {
                if e.key == key {
                    return Some(e);
                }
            }
        }
        None
    }
    fn coordinate(&self) -> JsonValue {
        let mut list: Vec<&Ruleset> = self.rulesets.iter().collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        let rulesets: Vec<JsonValue> = list
            .iter()
            .map(|rs| {
                let mut verified = 0i64;
                let mut pending = 0i64;
                let mut input_required = 0i64;
                for e in &rs.entries {
                    match e.status.as_str() {
                        "verified" => verified += 1,
                        "pending" => pending += 1,
                        "input_required" => input_required += 1,
                        _ => {}
                    }
                }
                let counts = JsonValue::obj(vec![
                    ("verified", JsonValue::int(verified)),
                    ("pending", JsonValue::int(pending)),
                    ("input_required", JsonValue::int(input_required)),
                ]);
                JsonValue::obj(vec![
                    ("id", JsonValue::str(rs.id.clone())),
                    ("version", JsonValue::str(rs.version.clone())),
                    ("title", JsonValue::str(rs.title.clone())),
                    ("doc_no", JsonValue::str(rs.doc_no.clone())),
                    ("anchor_from", JsonValue::str(rs.anchor_from.clone())),
                    ("anchor_to", JsonValue::str(rs.anchor_to.clone())),
                    ("sha256", rs.sha256.clone()),
                    ("status_counts", counts),
                ])
            })
            .collect();
        JsonValue::obj(vec![
            ("manifest_schema", self.manifest_schema.clone()),
            ("rulesets", JsonValue::Array(rulesets)),
            (
                "scope_gate",
                JsonValue::Array(
                    self.scopes
                        .iter()
                        .map(|s| JsonValue::str(s.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

struct GateDecision {
    scope: String,
    allowed: bool,
    blocked: Vec<(String, String)>,
    required_inputs: Vec<String>,
    permitted_unverified: Vec<String>,
}

impl GateDecision {
    fn reasons(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for (_, code) in &self.blocked {
            if !out.contains(code) {
                out.push(code.clone());
            }
        }
        out
    }
}

fn evaluate_gate(
    entries: &[&Entry],
    scope: &str,
    preview: bool,
    provided: &[&str],
) -> GateDecision {
    let mut d = GateDecision {
        scope: scope.to_string(),
        allowed: true,
        blocked: vec![],
        required_inputs: vec![],
        permitted_unverified: vec![],
    };
    for entry in entries {
        if !entry.scopes.is_empty() && !entry.scopes.iter().any(|s| s == scope) {
            continue;
        }
        if entry.status == "verified" {
            if !entry.has_value() {
                d.blocked
                    .push((entry.key.clone(), "missing_value".to_string()));
                d.allowed = false;
            }
            continue;
        }
        if entry.status == "input_required" {
            if !provided.contains(&entry.key.as_str()) {
                d.required_inputs.push(entry.key.clone());
            }
            continue;
        }
        if entry.status == "pending" {
            if preview {
                d.permitted_unverified.push(entry.key.clone());
            } else {
                d.blocked
                    .push((entry.key.clone(), "gated_pending".to_string()));
                d.allowed = false;
            }
            continue;
        }
        d.blocked
            .push((entry.key.clone(), "gated_pending".to_string()));
        d.allowed = false;
    }
    if !d.required_inputs.is_empty() {
        d.allowed = false;
    }
    d
}

fn evaluate_keys(
    lib: &Library,
    keys: &[&str],
    scope: &str,
    preview: bool,
    provided: &[&str],
) -> GateDecision {
    let mut entries: Vec<&Entry> = vec![];
    let mut missing: Vec<(String, String)> = vec![];
    for key in keys {
        match lib.entry(key) {
            Some(e) => entries.push(e),
            None => missing.push((key.to_string(), "untracked_entry".to_string())),
        }
    }
    let mut d = evaluate_gate(&entries, scope, preview, provided);
    if !missing.is_empty() {
        let mut blocked = missing;
        blocked.extend(d.blocked);
        d.blocked = blocked;
        d.allowed = false;
    }
    d
}

// --------------------------------------------------------------------- models

#[derive(Clone)]
struct Tier {
    from_year: i64,
    to_year: i64,
    amount: Dec,
    label: String,
}

impl Tier {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("from_year", JsonValue::int(self.from_year)),
            ("to_year", JsonValue::int(self.to_year)),
            ("amount", JsonValue::str(self.amount.fmt_py())),
            ("label", JsonValue::str(self.label.clone())),
        ])
    }
}

#[derive(Clone)]
struct FeeBasis {
    ruleset_id: String,
    ruleset_version: String,
    entry_key: String,
    doc_no: String,
    clause: String,
    url: String,
    retrieved: String,
}

impl FeeBasis {
    fn coordinate(&self) -> String {
        format!(
            "{}@{}#{}",
            self.ruleset_id, self.ruleset_version, self.entry_key
        )
    }
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("ruleset_id", JsonValue::str(self.ruleset_id.clone())),
            (
                "ruleset_version",
                JsonValue::str(self.ruleset_version.clone()),
            ),
            ("entry_key", JsonValue::str(self.entry_key.clone())),
            ("doc_no", JsonValue::str(self.doc_no.clone())),
            ("clause", JsonValue::str(self.clause.clone())),
            ("url", JsonValue::str(self.url.clone())),
            ("retrieved", JsonValue::str(self.retrieved.clone())),
            ("coordinate", JsonValue::str(self.coordinate())),
        ])
    }
}

fn basis_from_entry(entry: &Entry, clause_override: Option<&str>) -> FeeBasis {
    let clause = match clause_override {
        Some(c) if !c.is_empty() => c.to_string(),
        _ => entry.clause.clone(),
    };
    FeeBasis {
        ruleset_id: entry.ruleset_id.clone(),
        ruleset_version: entry.ruleset_version.clone(),
        entry_key: entry.key.clone(),
        doc_no: entry.doc_no.clone(),
        clause,
        url: entry.url.clone(),
        retrieved: entry.retrieved.clone(),
    }
}

struct AnnuityResult {
    computed: bool,
    amount: Option<Dec>,
    tier: Option<Tier>,
    basis: Option<FeeBasis>,
    reasons: Vec<String>,
    warnings: Vec<String>,
    steps: Vec<String>,
    coordinate: JsonValue,
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for it in items {
        if !out.contains(&it) {
            out.push(it);
        }
    }
    out
}

fn tiers_from_entry(entry: &Entry) -> Result<Vec<Tier>, OrganError> {
    let mut tiers: Vec<Tier> = vec![];
    for raw in &entry.ladder {
        let from_year = raw.get("from_year").and_then(py_int);
        let to_year = raw.get("to_year").and_then(py_int);
        let (Some(fy), Some(ty)) = (from_year, to_year) else {
            return Err(OrganError::value_error(format!(
                "条目 {} 的阶梯区段非法: {}",
                entry.key,
                raw.py_repr()
            )));
        };
        let amount = match raw.get("amount") {
            None | Some(JsonValue::Null) => {
                return Err(OrganError::value_error(format!(
                    "条目 {} 的阶梯区段缺少金额: {}",
                    entry.key,
                    raw.py_repr()
                )))
            }
            Some(v) => json_to_dec(v).ok_or_else(|| {
                OrganError::value_error(format!(
                    "条目 {} 的阶梯区段非法: {}",
                    entry.key,
                    raw.py_repr()
                ))
            })?,
        };
        if fy > ty {
            return Err(OrganError::value_error(format!(
                "阶梯区间非法: {}-{}",
                fy, ty
            )));
        }
        tiers.push(Tier {
            from_year: fy,
            to_year: ty,
            amount,
            label: or_str(raw.get("label")),
        });
    }
    if tiers.is_empty() {
        return Err(OrganError::value_error(format!(
            "条目 {} 没有阶梯区段",
            entry.key
        )));
    }
    Ok(tiers)
}

fn find_tier(tiers: &[Tier], year: i64) -> Result<Tier, String> {
    for t in tiers {
        if t.from_year <= year && year <= t.to_year {
            return Ok(t.clone());
        }
    }
    let covered: Vec<String> = tiers
        .iter()
        .map(|t| format!("{}-{}", t.from_year, t.to_year))
        .collect();
    Err(format!(
        "缴费年度 {} 超出该专利类型的阶梯覆盖范围（已覆盖: {}）",
        year,
        covered.join(", ")
    ))
}

fn compute_annuity(
    lib: &Library,
    pt: &str,
    year: i64,
    preview: bool,
) -> Result<AnnuityResult, OrganError> {
    let key = format!("annuity.{}", pt);
    let decision = evaluate_keys(lib, &[key.as_str()], "calc", preview, &[]);
    let Some(entry) = lib.entry(&key) else {
        return Ok(AnnuityResult {
            computed: false,
            amount: None,
            tier: None,
            basis: None,
            reasons: vec!["untracked_entry".to_string()],
            warnings: vec![],
            steps: vec![format!("未在规则包中找到条目 {}", key)],
            coordinate: lib.coordinate(),
        });
    };
    if !decision.allowed {
        let mut reasons = decision.reasons();
        if !decision.required_inputs.is_empty() {
            reasons.push("input_required".to_string());
        }
        let steps = vec![format!(
            "门控拒绝（scope={}）：{}",
            decision.scope,
            decision.reasons().join(", ")
        )];
        return Ok(AnnuityResult {
            computed: false,
            amount: None,
            tier: None,
            basis: Some(basis_from_entry(entry, None)),
            reasons: dedupe(reasons),
            warnings: vec![],
            steps,
            coordinate: lib.coordinate(),
        });
    }
    let tiers = tiers_from_entry(entry)?;
    let tier = match find_tier(&tiers, year) {
        Ok(t) => t,
        Err(msg) => {
            return Ok(AnnuityResult {
                computed: false,
                amount: None,
                tier: None,
                basis: Some(basis_from_entry(entry, None)),
                reasons: vec!["out_of_range".to_string()],
                warnings: vec![],
                steps: vec![format!("超出阶梯覆盖范围：{}", msg)],
                coordinate: lib.coordinate(),
            })
        }
    };
    let amount = tier.amount.quantize();
    let mut warnings: Vec<String> = vec![];
    if !decision.permitted_unverified.is_empty() {
        warnings.push(format!(
            "预览口径：条目 {} 尚未核对（status=pending），金额不得作为缴费依据",
            decision.permitted_unverified.join(", ")
        ));
    }
    let tier_label = if tier.label.is_empty() {
        format!("第 {}-{} 年", tier.from_year, tier.to_year)
    } else {
        tier.label.clone()
    };
    let steps = vec![
        format!("专利类型={}", pt),
        format!("缴费年度=第 {} 年", year),
        format!(
            "命中区间={}（第 {}-{} 年）",
            tier_label, tier.from_year, tier.to_year
        ),
        format!("区间年费={}", tier.amount.fmt_py()),
        format!("结果={}", amount.fmt_py()),
    ];
    let b = basis_from_entry(entry, Some(&tier.label));
    Ok(AnnuityResult {
        computed: true,
        amount: Some(amount),
        tier: Some(tier),
        basis: Some(b),
        reasons: vec![],
        warnings,
        steps,
        coordinate: lib.coordinate(),
    })
}

fn required_scalar(lib: &Library, key: &str) -> Result<Dec, OrganError> {
    let entry = lib
        .entry(key)
        .ok_or_else(|| OrganError::value_error(format!("规则包缺条目: {}", key)))?;
    entry
        .decimal()
        .ok_or_else(|| OrganError::value_error(format!("条目 {} 值未入库（missing_value）", key)))
}

fn required_text(lib: &Library, key: &str) -> Result<String, OrganError> {
    match lib.entry(key).and_then(|e| e.value.as_ref()) {
        Some(v) => Ok(py_strip(&py_str(v)).to_string()),
        None => Err(OrganError::value_error(format!(
            "规则包缺条目或值未入库: {}",
            key
        ))),
    }
}

fn basis_text(lib: &Library) -> String {
    match lib.entry("late.month_basis").and_then(|e| e.value.as_ref()) {
        Some(v) => py_strip(&py_str(v)).to_string(),
        None => String::new(),
    }
}

fn related_fees(lib: &Library) -> Vec<(String, Option<Dec>)> {
    let mut out: Vec<(String, Option<Dec>)> = vec![];
    for (key, label) in RELATED_FEE_KEYS {
        if let Some(entry) = lib.entry(key) {
            out.push((label.to_string(), entry.decimal()));
        }
    }
    out
}

fn overdue_months_between(
    due_on: Date,
    paid_on: Date,
    month_basis: &str,
) -> Result<(i64, Vec<String>), OrganError> {
    if paid_on.days() <= due_on.days() {
        return Ok((0, vec!["未逾期（paid_on <= due_on），月数=0".to_string()]));
    }
    if month_basis == "thirty_day" {
        let days = paid_on.days() - due_on.days();
        let months = days / 30;
        return Ok((
            months,
            vec![format!(
                "口径=thirty_day：逾期 {} 天 ÷ 30 = {} 月（零头不计）",
                days, months
            )],
        ));
    }
    if month_basis == "calendar_month" {
        let mut months = 0i64;
        let mut probe = due_on;
        while add_calendar_months(due_on, months + 1).days() <= paid_on.days() {
            months += 1;
            probe = add_calendar_months(due_on, months);
        }
        return Ok((
            months,
            vec![format!(
                "口径=calendar_month：自 {} 整自然月推进至 {}，共 {} 个整月（零头不计）",
                due_on.iso(),
                probe.iso(),
                months
            )],
        ));
    }
    Err(OrganError::value_error(format!(
        "规则包 late.month_basis 值不识别: {}",
        py_repr_str(month_basis)
    )))
}

struct LateResult {
    computed: bool,
    overdue_months: Option<i64>,
    surcharge: Option<Dec>,
    payable: Option<Dec>,
    exceeds_cap: bool,
    reasons: Vec<String>,
    warnings: Vec<String>,
    steps: Vec<String>,
    coordinate: JsonValue,
}

fn compute_late(
    lib: &Library,
    pt: &str,
    year: i64,
    due_on: Date,
    paid_on: Date,
    preview: bool,
) -> Result<LateResult, OrganError> {
    let annuity_key = format!("annuity.{}", pt);
    let mut keys: Vec<&str> = vec!["late.monthly_rate", "late.grace_months", "late.month_basis"];
    keys.push(annuity_key.as_str());
    let decision = evaluate_keys(lib, &keys, "late", preview, &[]);
    let annuity_gate = evaluate_keys(lib, &[annuity_key.as_str()], "calc", false, &[]);
    let mut reasons = decision.reasons();
    if !annuity_gate.allowed {
        reasons.extend(annuity_gate.reasons());
    }
    let warnings: Vec<String> = vec![];
    let mut steps: Vec<String> = vec![];
    steps.push(format!("逾期区间: {} ~ {}", due_on.iso(), paid_on.iso()));
    let uncomputed = |reasons: &[String], steps: Vec<String>| -> LateResult {
        let mut rs = dedupe(reasons.to_vec());
        if rs.is_empty() {
            rs = vec!["gated_pending".to_string()];
        }
        LateResult {
            computed: false,
            overdue_months: None,
            surcharge: None,
            payable: None,
            exceeds_cap: false,
            reasons: rs,
            warnings: warnings.clone(),
            steps,
            coordinate: lib.coordinate(),
        }
    };
    if !decision.allowed || !annuity_gate.allowed {
        if !decision.required_inputs.is_empty() {
            steps.push(format!(
                "缺少必须显式提供的外部输入: {}",
                decision.required_inputs.join(", ")
            ));
        }
        return Ok(uncomputed(&reasons, steps));
    }
    let annuity_result = compute_annuity(lib, pt, year, preview)?;
    if !annuity_result.computed {
        reasons.extend(annuity_result.reasons.clone());
        steps.push(format!(
            "年费全额未判定: {}",
            annuity_result.reasons.join("; ")
        ));
        return Ok(uncomputed(&reasons, steps));
    }
    let full = annuity_result.amount.unwrap();
    steps.push(format!("年费全额: {} 元（第 {} 年）", full.fmt_py(), year));
    let rate = required_scalar(lib, "late.monthly_rate")?;
    let grace = required_scalar(lib, "late.grace_months")?.to_i64();
    let month_basis = basis_text(lib);
    steps.push(format!(
        "滞纳金费率={}/月（规则包 late.monthly_rate）",
        rate.fmt_py()
    ));
    steps.push(format!(
        "补缴上限={} 个月（规则包 late.grace_months）",
        grace
    ));
    steps.push(format!(
        "月数口径={}（规则包 late.month_basis）",
        month_basis
    ));
    let (months, month_steps) = overdue_months_between(due_on, paid_on, &month_basis)?;
    steps.extend(month_steps);
    let surcharge = full.mul(&rate).mul(&Dec::from_i64(months)).quantize();
    let exceeds_cap = months > grace;
    let payable = full.add(&surcharge).quantize();
    if exceeds_cap {
        reasons.push("late_exceeds_cap".to_string());
        steps.push(format!(
            "滞纳金={} × {} × {} = {} 元",
            full.fmt_py(),
            rate.fmt_py(),
            months,
            surcharge.fmt_py()
        ));
        steps.push(format!("应缴合计（年费+滞纳金）={} 元", payable.fmt_py()));
        let mut final_warnings = warnings.clone();
        final_warnings.push(format!(
            "逾期 {} 个月已超过规则包补缴上限 {} 个月：专利权自应当缴纳年费期满之日起终止（进入失效流程口径，须另行办理恢复权利）；本金额为风险测算，不构成法律判定",
            months, grace
        ));
        let related = related_fees(lib);
        for (label, val) in &related {
            if let Some(v) = val {
                steps.push(format!(
                    "关联费用 {}: {} 元（按费率表条目，另行缴纳）",
                    label,
                    v.fmt_py()
                ));
            }
        }
        return Ok(LateResult {
            computed: true,
            overdue_months: Some(months),
            surcharge: Some(surcharge),
            payable: Some(payable),
            exceeds_cap,
            reasons: dedupe(reasons),
            warnings: final_warnings,
            steps,
            coordinate: lib.coordinate(),
        });
    }
    steps.push(format!(
        "滞纳金={} × {} × {} = {} 元",
        full.fmt_py(),
        rate.fmt_py(),
        months,
        surcharge.fmt_py()
    ));
    steps.push(format!("应缴合计（年费+滞纳金）={} 元", payable.fmt_py()));
    let related = related_fees(lib);
    for (label, val) in &related {
        if let Some(v) = val {
            steps.push(format!(
                "关联费用 {}: {} 元（按费率表条目，另行缴纳）",
                label,
                v.fmt_py()
            ));
        }
    }
    Ok(LateResult {
        computed: true,
        overdue_months: Some(months),
        surcharge: Some(surcharge),
        payable: Some(payable),
        exceeds_cap,
        reasons: dedupe(reasons),
        warnings,
        steps,
        coordinate: lib.coordinate(),
    })
}

struct Applicant {
    kind: String,
    name: String,
    monthly: Option<Dec>,
    annual: Option<Dec>,
    taxable: Option<Dec>,
}

struct ReductionRequest {
    patent_type: String,
    year: i64,
    as_of_year: i64,
    applicants: Vec<Applicant>,
    open_license: bool,
    preview: bool,
}

struct PolicyCandidate {
    policy: String,
    rate: Dec,
    amount: Dec,
}

impl PolicyCandidate {
    fn as_json(&self) -> JsonValue {
        JsonValue::obj(vec![
            ("policy", JsonValue::str(self.policy.clone())),
            ("rate", JsonValue::str(self.rate.fmt_py())),
            ("amount", JsonValue::str(self.amount.fmt_py())),
        ])
    }
}

struct ReductionResult {
    computed: bool,
    applicant_count: usize,
    combined: bool,
    eligible: Option<bool>,
    thresholds: Vec<(String, Dec)>,
    full: Option<Dec>,
    reduction_rate: Option<Dec>,
    candidates: Vec<PolicyCandidate>,
    chosen: Option<usize>,
    no_double_benefit: String,
    payable: Option<Dec>,
    reasons: Vec<String>,
    steps: Vec<String>,
    coordinate: JsonValue,
}

fn optional_amount(raw: &JsonValue, field: &str, idx: usize) -> Result<Option<Dec>, OrganError> {
    let Some(value) = raw.get(field) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    if let JsonValue::Str(s) = value {
        if s.is_empty() {
            return Ok(None);
        }
    }
    if matches!(value, JsonValue::Float(_)) {
        return Err(OrganError::value_error(format!(
            "applicants[{}].{} 不接受浮点数（会引入 1 分尾差）: {}",
            idx,
            field,
            value.py_repr()
        )));
    }
    let d = json_to_dec(value).ok_or_else(|| {
        OrganError::value_error(format!(
            "applicants[{}].{} 不是合法金额: {}",
            idx,
            field,
            value.py_repr()
        ))
    })?;
    Ok(Some(d))
}

fn parse_applicants(payload: &JsonValue) -> Result<Vec<Applicant>, OrganError> {
    let arr = match payload.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Err(OrganError::value_error("applicants 必须是非空数组")),
    };
    let mut out: Vec<Applicant> = vec![];
    for (idx, raw) in arr.iter().enumerate() {
        if raw.as_object().is_none() {
            return Err(OrganError::value_error(format!(
                "applicants[{}] 必须是对象",
                idx
            )));
        }
        let kind_str = or_str(raw.get("kind"));
        let kind = py_strip(&kind_str).to_string();
        if kind != "individual" && kind != "entity" {
            return Err(OrganError::value_error(format!(
                "applicants[{}].kind 不识别: {}（应为 individual/entity）",
                idx,
                py_repr_str(&kind)
            )));
        }
        let name = or_str(raw.get("name"));
        if kind == "individual" {
            let monthly = optional_amount(raw, "monthly_avg_income", idx)?;
            let annual = optional_amount(raw, "annual_income", idx)?;
            if monthly.is_none() && annual.is_none() {
                return Err(OrganError::value_error(format!(
                    "applicants[{}] 个人主体须提供 monthly_avg_income 或 annual_income",
                    idx
                )));
            }
            out.push(Applicant {
                kind,
                name,
                monthly,
                annual,
                taxable: None,
            });
        } else {
            let taxable = optional_amount(raw, "taxable_income", idx)?;
            out.push(Applicant {
                kind,
                name,
                monthly: None,
                annual: None,
                taxable,
            });
        }
    }
    Ok(out)
}

fn thresholds_for_year(
    lib: &Library,
    as_of_year: i64,
) -> Result<(Vec<(String, Dec)>, bool), OrganError> {
    let anchor_text = required_text(lib, "reduction.threshold.effective_from")?;
    let first4: String = anchor_text.chars().take(4).collect();
    let anchor_year: i64 = first4.trim().parse().map_err(|_| {
        OrganError::value_error(format!(
            "条目 reduction.threshold.effective_from 值非法: {}",
            py_repr_str(&anchor_text)
        ))
    })?;
    let historical = as_of_year < anchor_year;
    let suffix = if historical { ".prev" } else { "" };
    let mut out: Vec<(String, Dec)> = vec![];
    for name in [
        "individual_monthly_income",
        "individual_annual_income",
        "entity_taxable_income",
    ] {
        let key = format!("reduction.threshold.{}{}", name, suffix);
        let v = required_scalar(lib, &key)?;
        out.push((name.to_string(), v));
    }
    Ok((out, historical))
}

fn applicant_eligible(app: &Applicant, thresholds: &[(String, Dec)]) -> bool {
    let get = |n: &str| {
        thresholds
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| *v)
            .unwrap()
    };
    if app.kind == "individual" {
        let mut ok = false;
        if let Some(m) = app.monthly {
            if m.cmp_dec(&get("individual_monthly_income")) == Ordering::Less {
                ok = true;
            }
        }
        if let Some(a) = app.annual {
            if a.cmp_dec(&get("individual_annual_income")) == Ordering::Less {
                ok = true;
            }
        }
        ok
    } else if app.kind == "entity" {
        match app.taxable {
            Some(t) => t.cmp_dec(&get("entity_taxable_income")) == Ordering::Less,
            None => false,
        }
    } else {
        false
    }
}

fn no_double_benefit_text(lib: &Library) -> String {
    match lib
        .entry("reduction.no_double_benefit")
        .and_then(|e| e.value.as_ref())
    {
        Some(v) => py_strip(&py_str(v)).to_string(),
        None => String::new(),
    }
}

fn compute_reduction(lib: &Library, req: &ReductionRequest) -> Result<ReductionResult, OrganError> {
    let annuity_key = format!("annuity.{}", req.patent_type);
    let decision = evaluate_keys(lib, &POLICY_KEYS, "reduction", req.preview, &[]);
    let annuity_gate = evaluate_keys(lib, &[annuity_key.as_str()], "calc", false, &[]);
    let mut reasons = decision.reasons();
    if !annuity_gate.allowed {
        reasons.extend(annuity_gate.reasons());
    }
    let n = req.applicants.len();
    let combined = n >= 2;
    let mut steps: Vec<String> = vec![
        format!(
            "主体构成: {} 人（{}）",
            n,
            if combined {
                "共同主体"
            } else {
                "单主体"
            }
        ),
        format!(
            "适用年度: {}（阈值按 316 号锚点前后取版本）",
            req.as_of_year
        ),
    ];
    let ndb = no_double_benefit_text(lib);
    let coordinate = lib.coordinate();
    let uncomputed = |reasons: &[String], steps: Vec<String>| -> ReductionResult {
        let mut rs = dedupe(reasons.to_vec());
        if rs.is_empty() {
            rs = vec!["gated_pending".to_string()];
        }
        ReductionResult {
            computed: false,
            applicant_count: n,
            combined,
            eligible: None,
            thresholds: vec![],
            full: None,
            reduction_rate: None,
            candidates: vec![],
            chosen: None,
            no_double_benefit: ndb.clone(),
            payable: None,
            reasons: rs,
            steps,
            coordinate: coordinate.clone(),
        }
    };
    steps.push(format!(
        "门控: reduction scope {}",
        if decision.allowed { "放行" } else { "拒绝" }
    ));
    if !decision.allowed || !annuity_gate.allowed {
        return Ok(uncomputed(&reasons, steps));
    }
    let (thresholds, historical) = thresholds_for_year(lib, req.as_of_year)?;
    let get_th = |name: &str| -> Dec {
        thresholds
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
            .unwrap()
    };
    steps.push(format!(
        "阈值（{} 口径）: 个人月均<{} 或 年收入<{}；单位应纳税所得额<{}",
        if historical { "历史" } else { "现行" },
        get_th("individual_monthly_income").fmt_py(),
        get_th("individual_annual_income").fmt_py(),
        get_th("entity_taxable_income").fmt_py()
    ));
    let mut eligible = true;
    for (idx, app) in req.applicants.iter().enumerate() {
        let ok = applicant_eligible(app, &thresholds);
        let display = if app.name.is_empty() {
            app.kind.clone()
        } else {
            app.name.clone()
        };
        steps.push(format!(
            "主体[{}] {}: {}",
            idx,
            display,
            if ok {
                "合格"
            } else {
                "不合格（须严格低于阈值，恰好等于不合格）"
            }
        ));
        if !ok {
            eligible = false;
        }
    }
    let annuity_result = compute_annuity(lib, &req.patent_type, req.year, req.preview)?;
    if !annuity_result.computed {
        reasons.extend(annuity_result.reasons.clone());
        return Ok(uncomputed(&reasons, steps));
    }
    let full = annuity_result.amount.unwrap();
    steps.push(format!(
        "年费全额: {} 元（第 {} 年）",
        full.fmt_py(),
        req.year
    ));
    let mut candidates: Vec<PolicyCandidate> = vec![];
    let rate_sole = required_scalar(lib, "reduction.rate.sole")?;
    let rate_combined = required_scalar(lib, "reduction.rate.combined")?;
    let reduction_rate = if combined { rate_combined } else { rate_sole };
    if eligible {
        let amount = full.mul(&Dec::from_i64(1).sub(&reduction_rate)).quantize();
        candidates.push(PolicyCandidate {
            policy: "费减".to_string(),
            rate: reduction_rate,
            amount,
        });
    }
    let open_discount = required_scalar(lib, "reduction.open_license_discount")?;
    if req.open_license {
        let amount = full.mul(&Dec::from_i64(1).sub(&open_discount)).quantize();
        candidates.push(PolicyCandidate {
            policy: "开放许可年费减免".to_string(),
            rate: open_discount,
            amount,
        });
    }
    let mut chosen: Option<usize> = None;
    let mut payable: Option<Dec> = None;
    if !candidates.is_empty() {
        let mut best = 0usize;
        for i in 1..candidates.len() {
            if candidates[i].amount.cmp_dec(&candidates[best].amount) == Ordering::Less {
                best = i;
            }
        }
        chosen = Some(best);
        payable = Some(candidates[best].amount);
        let parts: Vec<String> = candidates
            .iter()
            .map(|c| {
                format!(
                    "{}(费率{}→实缴{})",
                    c.policy,
                    c.rate.fmt_py(),
                    c.amount.fmt_py()
                )
            })
            .collect();
        steps.push(format!("候选政策: {}", parts.join("; ")));
        steps.push(format!(
            "选中: {}（实缴 {} 元；不叠加）",
            candidates[best].policy,
            candidates[best].amount.fmt_py()
        ));
    } else {
        steps.push("无可用减免政策 → 按全额缴纳".to_string());
    }
    Ok(ReductionResult {
        computed: payable.is_some(),
        applicant_count: n,
        combined,
        eligible: Some(eligible),
        thresholds,
        full: Some(full),
        reduction_rate: if eligible { Some(reduction_rate) } else { None },
        chosen,
        no_double_benefit: ndb,
        payable,
        reasons: dedupe(reasons),
        steps,
        coordinate,
        candidates,
    })
}

#[derive(Clone)]
struct PortfolioEntry {
    source: String,
    id: String,
    kind: String,
    patent_no: String,
    patent_type: String,
    year: Option<i64>,
    due_on: String,
    paid_on: String,
    days_until_due: Option<i64>,
    amount: Option<Dec>,
    reason: String,
}

impl PortfolioEntry {
    fn failed(source: &str, id: &str) -> PortfolioEntry {
        failed_entry(source, id, "", "", None, "")
    }
    fn as_entries(&self) -> Vec<(String, JsonValue)> {
        vec![
            ("source".to_string(), JsonValue::str(self.source.clone())),
            ("id".to_string(), JsonValue::str(self.id.clone())),
            ("kind".to_string(), JsonValue::str(self.kind.clone())),
            (
                "patent_no".to_string(),
                JsonValue::str(self.patent_no.clone()),
            ),
            (
                "patent_type".to_string(),
                JsonValue::str(self.patent_type.clone()),
            ),
            (
                "year".to_string(),
                match self.year {
                    Some(y) => JsonValue::int(y),
                    None => JsonValue::Null,
                },
            ),
            ("due_on".to_string(), JsonValue::str(self.due_on.clone())),
            ("paid_on".to_string(), JsonValue::str(self.paid_on.clone())),
            (
                "days_until_due".to_string(),
                match self.days_until_due {
                    Some(d) => JsonValue::int(d),
                    None => JsonValue::Null,
                },
            ),
            (
                "amount".to_string(),
                match &self.amount {
                    Some(a) => JsonValue::str(a.fmt_py()),
                    None => JsonValue::Null,
                },
            ),
            ("reason".to_string(), JsonValue::str(self.reason.clone())),
        ]
    }
}

fn failed_entry(
    source: &str,
    id: &str,
    patent_no: &str,
    patent_type: &str,
    year: Option<i64>,
    due_on: &str,
) -> PortfolioEntry {
    PortfolioEntry {
        source: source.to_string(),
        id: id.to_string(),
        kind: "failed".to_string(),
        patent_no: patent_no.to_string(),
        patent_type: patent_type.to_string(),
        year,
        due_on: due_on.to_string(),
        paid_on: String::new(),
        days_until_due: None,
        amount: None,
        reason: "bad_format".to_string(),
    }
}

fn parse_patent_type(raw: &str) -> Result<String, String> {
    let text = py_strip(raw);
    let value = match text {
        "invention" | "发明专利" => "invention",
        "utility_model" | "实用新型专利" => "utility_model",
        "design" | "外观设计专利" => "design",
        "design_intl" | "外观设计国际注册" => "design_intl",
        "发明" | "invention_patent" => "invention",
        "实用新型" | "utility" => "utility_model",
        "外观设计" | "design_patent" => "design",
        _ => return Err(format!("专利类型不识别: {}", py_repr_str(raw))),
    };
    Ok(value.to_string())
}

fn portfolio_entry_id(source: &str, payload: &JsonValue) -> String {
    let no = or_str(payload.get("patent_no"));
    if no.is_empty() {
        return source.to_string();
    }
    let year_part = match payload.get("year") {
        None | Some(JsonValue::Null) => "?".to_string(),
        Some(JsonValue::Str(s)) if s.is_empty() => "?".to_string(),
        Some(v) => py_str(v),
    };
    format!("{}#y{}", no, year_part)
}

fn build_portfolio_entry(
    source: &str,
    payload: &JsonValue,
    today: Date,
    lib: &Library,
) -> PortfolioEntry {
    if payload.as_object().is_none() {
        return PortfolioEntry::failed(source, source);
    }
    let entry_id = portfolio_entry_id(source, payload);
    let patent_no = or_str(payload.get("patent_no"));
    if patent_no.is_empty() {
        return failed_entry(source, &entry_id, "", "", None, "");
    }
    let type_raw = payload.get("patent_type");
    let type_empty = match type_raw {
        None | Some(JsonValue::Null) => true,
        Some(JsonValue::Str(s)) if s.is_empty() => true,
        _ => false,
    };
    if type_empty {
        return failed_entry(source, &entry_id, &patent_no, "", None, "");
    }
    let pt = match parse_patent_type(&py_str(type_raw.unwrap())) {
        Ok(p) => p,
        Err(_) => return failed_entry(source, &entry_id, &patent_no, "", None, ""),
    };
    let year = match payload.get("year").and_then(py_int) {
        Some(y) => y,
        None => return failed_entry(source, &entry_id, &patent_no, &pt, None, ""),
    };
    if year < 1 {
        return failed_entry(source, &entry_id, &patent_no, &pt, None, "");
    }
    let due_raw = or_str(payload.get("due_on"));
    let Some(due_on) = Date::from_iso(py_strip(&due_raw)) else {
        return failed_entry(source, &entry_id, &patent_no, &pt, Some(year), "");
    };
    let paid_raw = or_str(payload.get("paid_on"));
    let mut paid_on: Option<Date> = None;
    if !paid_raw.is_empty() {
        match Date::from_iso(py_strip(&paid_raw)) {
            Some(d) => paid_on = Some(d),
            None => {
                return failed_entry(
                    source,
                    &entry_id,
                    &patent_no,
                    &pt,
                    Some(year),
                    &due_on.iso(),
                )
            }
        }
    }
    let mut amount: Option<Dec> = None;
    if let Ok(ar) = compute_annuity(lib, &pt, year, false) {
        if ar.computed {
            amount = ar.amount;
        }
    }
    let days_until_due = due_on.days() - today.days();
    let kind = if paid_on.is_some() {
        "settled"
    } else if days_until_due < 0 {
        "unpaid"
    } else {
        "not_due"
    };
    PortfolioEntry {
        source: source.to_string(),
        id: entry_id,
        kind: kind.to_string(),
        patent_no,
        patent_type: pt,
        year: Some(year),
        due_on: due_on.iso(),
        paid_on: paid_on.map(|d| d.iso()).unwrap_or_default(),
        days_until_due: Some(days_until_due),
        amount,
        reason: String::new(),
    }
}

struct PortfolioResult {
    entries: Vec<PortfolioEntry>,
    failed: Vec<PortfolioEntry>,
    settled: Vec<String>,
    unpaid: Vec<String>,
    not_due: Vec<String>,
    due_soon: Vec<PortfolioEntry>,
}

fn scan_portfolio(
    sources: &[(String, Option<JsonValue>)],
    today: Date,
    window_months: i64,
    lib: &Library,
) -> PortfolioResult {
    let mut entries: Vec<PortfolioEntry> = vec![];
    for (source, payload) in sources {
        let entry = match payload {
            None => PortfolioEntry::failed(source, source),
            Some(p) => build_portfolio_entry(source, p, today, lib),
        };
        entries.push(entry);
    }
    let mut failed: Vec<PortfolioEntry> = entries
        .iter()
        .filter(|e| e.kind == "failed")
        .cloned()
        .collect();
    let live: Vec<&PortfolioEntry> = entries.iter().filter(|e| e.kind != "failed").collect();
    let mut settled: Vec<String> = live
        .iter()
        .filter(|e| e.kind == "settled")
        .map(|e| e.id.clone())
        .collect();
    settled.sort();
    let mut unpaid: Vec<String> = live
        .iter()
        .filter(|e| e.kind == "unpaid")
        .map(|e| e.id.clone())
        .collect();
    unpaid.sort();
    let mut not_due: Vec<String> = live
        .iter()
        .filter(|e| e.kind == "not_due")
        .map(|e| e.id.clone())
        .collect();
    not_due.sort();
    let upper = window_months * 31;
    let mut due_soon: Vec<PortfolioEntry> = live
        .iter()
        .filter(|e| {
            e.kind == "not_due" && {
                let d = e.days_until_due.unwrap_or(0);
                (0..=upper).contains(&d)
            }
        })
        .map(|e| (*e).clone())
        .collect();
    due_soon.sort_by(|a, b| {
        (a.days_until_due.unwrap_or(0), &a.id).cmp(&(b.days_until_due.unwrap_or(0), &b.id))
    });
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    failed.sort_by(|a, b| a.id.cmp(&b.id));
    PortfolioResult {
        entries,
        failed,
        settled,
        unpaid,
        not_due,
        due_soon,
    }
}

// --------------------------------------------------------------------- helpers

fn py_int(v: &JsonValue) -> Option<i64> {
    match v {
        JsonValue::Int(i) => Some(*i),
        JsonValue::BigInt(s) => s.parse().ok(),
        JsonValue::Bool(b) => Some(if *b { 1 } else { 0 }),
        JsonValue::Float(f) => Some(*f as i64),
        JsonValue::Str(s) => {
            let t = py_strip(s);
            let t2 = t.strip_prefix('+').unwrap_or(t);
            if t2.is_empty() {
                return None;
            }
            let (neg, digits) = match t2.strip_prefix('-') {
                Some(d) => (true, d),
                None => (false, t2),
            };
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n: i64 = digits.parse().ok()?;
            Some(if neg { -n } else { n })
        }
        _ => None,
    }
}

fn ask<'a>(mapping: &'a JsonValue, key: &str, label: &str) -> Result<&'a JsonValue, OrganError> {
    if mapping.as_object().is_none() {
        return Err(OrganError::value_error(format!("{} 必须是对象", label)));
    }
    mapping
        .get(key)
        .ok_or_else(|| OrganError::value_error(format!("{} 缺少 {}", label, key)))
}

fn patent_type_of(mapping: &JsonValue, label: &str) -> Result<String, OrganError> {
    let raw_val = ask(mapping, "patent_type", label)?;
    let raw = py_str(raw_val);
    parse_patent_type(&raw).map_err(|e| OrganError::value_error(format!("{}：{}", label, e)))
}

fn year_of(mapping: &JsonValue, label: &str) -> Result<i64, OrganError> {
    let v = ask(mapping, "year", label).ok();
    let year = v
        .and_then(py_int)
        .ok_or_else(|| OrganError::value_error(format!("{}.year 必须是整数", label)))?;
    if year < 1 {
        return Err(OrganError::value_error(format!("{}.year 必须 ≥ 1", label)));
    }
    Ok(year)
}

fn str_arr(items: &[String]) -> JsonValue {
    JsonValue::Array(items.iter().map(|s| JsonValue::str(s.clone())).collect())
}

// --------------------------------------------------------------------- findings

fn annuity_findings(
    subject: &JsonValue,
    lib: &Library,
    basis: &Basis,
    preview: bool,
) -> Result<Vec<Finding>, OrganError> {
    let Some(spec) = subject.get("patent").filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let pt = patent_type_of(spec, "patent")?;
    let year = year_of(spec, "patent")?;
    let result = compute_annuity(lib, &pt, year, preview)?;
    let rule_id = format!("{}:{}:{}", RULE_ANNUITY, pt, year);
    if !result.computed {
        let anchor = basis.anchor(CLAUSE_GATE)?;
        return Ok(vec![Finding::new(
            rule_id,
            NOT_APPLICABLE,
            format!("年费未判定（{}）", result.reasons.join("、")),
            Some(anchor),
        )
        .evidence("patent_type", JsonValue::str(pt))
        .evidence("year", JsonValue::int(year))
        .evidence("reasons", str_arr(&result.reasons))
        .evidence("coordinate", result.coordinate.clone())]);
    }
    let tier = result.tier.as_ref().unwrap();
    let b = result.basis.as_ref().unwrap();
    let amount = result.amount.unwrap();
    let anchor = basis.anchor(&b.entry_key)?;
    Ok(vec![Finding::new(
        rule_id,
        PASS,
        format!(
            "年费：{} 第 {} 年应缴 {} 元（区间 {}-{} 年）",
            pt,
            year,
            amount.fmt_py(),
            tier.from_year,
            tier.to_year
        ),
        Some(anchor),
    )
    .evidence("amount", JsonValue::str(amount.fmt_py()))
    .evidence("tier", tier.as_json())
    .evidence("basis", b.as_json())
    .evidence("warnings", str_arr(&result.warnings))
    .evidence("steps", str_arr(&result.steps))
    .evidence("coordinate", result.coordinate.clone())])
}

fn late_findings(
    subject: &JsonValue,
    lib: &Library,
    basis: &Basis,
    preview: bool,
) -> Result<Vec<Finding>, OrganError> {
    let Some(spec) = subject.get("late").filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let pt = patent_type_of(spec, "late")?;
    let year = year_of(spec, "late")?;
    let date_err =
        || OrganError::value_error("late.due_on / paid_on 必须是 ISO 日期（YYYY-MM-DD）");
    let due_on = ask(spec, "due_on", "late")
        .ok()
        .and_then(|v| {
            let s = py_str(v);
            Date::from_iso(py_strip(&s))
        })
        .ok_or_else(date_err)?;
    let paid_on = ask(spec, "paid_on", "late")
        .ok()
        .and_then(|v| {
            let s = py_str(v);
            Date::from_iso(py_strip(&s))
        })
        .ok_or_else(date_err)?;
    let result = compute_late(lib, &pt, year, due_on, paid_on, preview)?;
    let rule_id = format!("{}:{}:{}", RULE_LATE, pt, year);
    if !result.computed {
        let anchor = basis.anchor(CLAUSE_GATE)?;
        return Ok(vec![Finding::new(
            rule_id,
            NOT_APPLICABLE,
            format!("滞纳金未判定（{}）", result.reasons.join("、")),
            Some(anchor),
        )
        .evidence("reasons", str_arr(&result.reasons))
        .evidence("coordinate", result.coordinate.clone())]);
    }
    let months = result.overdue_months.unwrap_or(0);
    let surcharge = result.surcharge.unwrap();
    let payable = result.payable.unwrap();
    let msg = format!(
        "滞纳金：逾期 {} 个月，滞纳金 {} 元，应缴合计 {} 元{}",
        months,
        surcharge.fmt_py(),
        payable.fmt_py(),
        if result.exceeds_cap {
            "（超补缴上限，风险提示）"
        } else {
            ""
        }
    );
    let anchor = basis.anchor("late.monthly_rate")?;
    Ok(vec![Finding::new(rule_id, PASS, msg, Some(anchor))
        .evidence("overdue_months", JsonValue::int(months))
        .evidence("surcharge", JsonValue::str(surcharge.fmt_py()))
        .evidence("payable", JsonValue::str(payable.fmt_py()))
        .evidence("exceeds_cap", JsonValue::Bool(result.exceeds_cap))
        .evidence("warnings", str_arr(&result.warnings))
        .evidence("steps", str_arr(&result.steps))
        .evidence("coordinate", result.coordinate.clone())])
}

fn reduction_findings(
    subject: &JsonValue,
    lib: &Library,
    basis: &Basis,
    preview: bool,
) -> Result<Vec<Finding>, OrganError> {
    let Some(spec) = subject.get("reduction").filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let pt = patent_type_of(spec, "reduction")?;
    let year = year_of(spec, "reduction")?;
    let as_of_year = ask(spec, "as_of_year", "reduction")
        .ok()
        .and_then(py_int)
        .ok_or_else(|| OrganError::value_error("reduction.as_of_year 必须是整数"))?;
    let applicants_val = ask(spec, "applicants", "reduction")?;
    let applicants = parse_applicants(applicants_val)?;
    let open_license = spec
        .get("open_license")
        .map(|v| v.truthy())
        .unwrap_or(false);
    let req = ReductionRequest {
        patent_type: pt.clone(),
        year,
        as_of_year,
        applicants,
        open_license,
        preview,
    };
    let result = compute_reduction(lib, &req)?;
    let rule_id = format!("{}:{}:{}", RULE_REDUCTION, pt, year);
    if !result.computed {
        let anchor = basis.anchor(CLAUSE_GATE)?;
        return Ok(vec![Finding::new(
            rule_id,
            NOT_APPLICABLE,
            format!("费减未判定（{}）", result.reasons.join("、")),
            Some(anchor),
        )
        .evidence("reasons", str_arr(&result.reasons))
        .evidence("coordinate", result.coordinate.clone())]);
    }
    let combined = result.combined;
    let anchor_id = if combined {
        "reduction.rate.combined"
    } else {
        "reduction.rate.sole"
    };
    let anchor = basis.anchor(anchor_id)?;
    let eligible = result.eligible.unwrap_or(false);
    let payable = result.payable.unwrap();
    let chosen_part = match result.chosen {
        Some(i) => format!("；选中 {}", result.candidates[i].policy),
        None => String::new(),
    };
    let msg = format!(
        "费减：{}，{} 名主体，实缴 {} 元{}",
        if eligible {
            "合格"
        } else {
            "不合格（按全额缴纳）"
        },
        result.applicant_count,
        payable.fmt_py(),
        chosen_part
    );
    let thresholds = JsonValue::obj_owned(
        result
            .thresholds
            .iter()
            .map(|(k, v)| (k.clone(), JsonValue::str(v.fmt_py())))
            .collect(),
    );
    let candidates = JsonValue::Array(result.candidates.iter().map(|c| c.as_json()).collect());
    let chosen = match result.chosen {
        Some(i) => result.candidates[i].as_json(),
        None => JsonValue::Null,
    };
    let rate_val = match result.reduction_rate {
        Some(r) => JsonValue::str(r.fmt_py()),
        None => JsonValue::Null,
    };
    Ok(vec![Finding::new(rule_id, PASS, msg, Some(anchor))
        .evidence("eligible", JsonValue::Bool(eligible))
        .evidence("combined", JsonValue::Bool(combined))
        .evidence("thresholds", thresholds)
        .evidence(
            "full_annuity",
            JsonValue::str(result.full.unwrap().fmt_py()),
        )
        .evidence("reduction_rate", rate_val)
        .evidence("candidates", candidates)
        .evidence("chosen", chosen)
        .evidence(
            "no_double_benefit",
            JsonValue::str(result.no_double_benefit.clone()),
        )
        .evidence("payable", JsonValue::str(payable.fmt_py()))
        .evidence("steps", str_arr(&result.steps))
        .evidence("coordinate", result.coordinate.clone())])
}

fn portfolio_findings(
    subject: &JsonValue,
    lib: &Library,
    basis: &Basis,
) -> Result<Vec<Finding>, OrganError> {
    let Some(spec) = subject.get("portfolio").filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let Some(obj) = spec.as_object() else {
        return Err(OrganError::value_error("portfolio 必须是对象"));
    };
    let mut unknown: Vec<&str> = vec![];
    for (k, _) in obj {
        if !["today", "window_months", "items", "entries"].contains(&k.as_str()) {
            unknown.push(k.as_str());
        }
    }
    unknown.sort();
    if !unknown.is_empty() {
        return Err(OrganError::value_error(format!(
            "portfolio 含未知字段：{}",
            unknown.join(", ")
        )));
    }
    let today = ask(spec, "today", "portfolio")
        .ok()
        .and_then(|v| {
            let s = py_str(v);
            Date::from_iso(py_strip(&s))
        })
        .ok_or_else(|| OrganError::value_error("portfolio.today 必须是 ISO 日期（YYYY-MM-DD）"))?;
    let window: i64 = match spec.get("window_months") {
        None => 3,
        Some(v) => py_int(v)
            .ok_or_else(|| OrganError::value_error("portfolio.window_months 须为非负整数"))?,
    };
    if window < 0 {
        return Err(OrganError::value_error(
            "portfolio.window_months 须为非负整数",
        ));
    }
    let items_val = spec.get("items").or_else(|| spec.get("entries"));
    let Some(items) = items_val.and_then(|v| v.as_array()) else {
        return Err(OrganError::value_error("portfolio.items 必须是数组"));
    };
    let mut sources: Vec<(String, Option<JsonValue>)> = vec![];
    for (idx, item) in items.iter().enumerate() {
        let name = if item.as_object().is_some() {
            or_str(item.get("patent_no"))
        } else {
            String::new()
        };
        let source = if name.is_empty() {
            format!("item[{}]", idx)
        } else {
            name
        };
        sources.push((
            source,
            if item.is_null() {
                None
            } else {
                Some(item.clone())
            },
        ));
    }
    let result = scan_portfolio(&sources, today, window, lib);
    let due_ids: Vec<&str> = result.due_soon.iter().map(|e| e.id.as_str()).collect();
    let mut findings: Vec<Finding> = vec![];
    for entry in &result.entries {
        let mut anchor_id = CLAUSE_LEDGER.to_string();
        if !entry.patent_type.is_empty() {
            let candidate = format!("annuity.{}", entry.patent_type);
            if basis.clause(&candidate).is_some() {
                anchor_id = candidate;
            }
        }
        let in_due = due_ids.contains(&entry.id.as_str());
        let verdict = if entry.kind == "unpaid" {
            FAIL
        } else if entry.kind == "failed" || in_due {
            NOT_APPLICABLE
        } else {
            PASS
        };
        let anchor = basis.anchor(&anchor_id)?;
        let msg = format!(
            "组合排期 {}：{}{}",
            entry.id,
            entry.kind,
            if in_due { "（窗口内到期）" } else { "" }
        );
        findings.push(
            Finding::new(
                format!("{}:{}", RULE_PORTFOLIO, entry.id),
                verdict,
                msg,
                Some(anchor),
            )
            .evidence_entries(entry.as_entries()),
        );
    }
    let anchor = basis.anchor(CLAUSE_LEDGER)?;
    findings.push(
        Finding::new(
            format!("{}:summary", RULE_PORTFOLIO),
            PASS,
            format!(
                "组合排期：{} 件（已缴清 {} / 未缴 {} / 未到期 {} / 失败 {}）",
                result.entries.len(),
                result.settled.len(),
                result.unpaid.len(),
                result.not_due.len(),
                result.failed.len()
            ),
            Some(anchor),
        )
        .evidence(
            "counts",
            JsonValue::obj(vec![
                ("settled", JsonValue::int(result.settled.len() as i64)),
                ("unpaid", JsonValue::int(result.unpaid.len() as i64)),
                ("not_due", JsonValue::int(result.not_due.len() as i64)),
                ("failed", JsonValue::int(result.failed.len() as i64)),
                ("due_soon", JsonValue::int(result.due_soon.len() as i64)),
            ]),
        ),
    );
    Ok(findings)
}

pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if basis.version() != VERSION {
        return Err(OrganError::contract_error(format!(
            "条文库版本不符：本器官依据规则包核对日期 {}，条文库实为 {}",
            VERSION,
            basis.version()
        )));
    }
    let Some(obj) = subject.as_object() else {
        return Err(OrganError::value_error("输入必须是 JSON 对象"));
    };
    let mut unknown: Vec<&str> = vec![];
    for (k, _) in obj {
        if !ALLOWED_KEYS.contains(&k.as_str()) {
            unknown.push(k.as_str());
        }
    }
    unknown.sort();
    if !unknown.is_empty() {
        return Err(OrganError::value_error(format!(
            "输入含未知字段：{}",
            unknown.join(", ")
        )));
    }
    let case_ok = match subject.get("case_id").filter(|v| v.truthy()) {
        Some(v) => {
            let s = py_str(v);
            !py_strip(&s).is_empty()
        }
        None => false,
    };
    if !case_ok {
        return Err(OrganError::value_error(
            "输入缺少 case_id（一次判定运行的稳定标识）",
        ));
    }
    if !["patent", "late", "reduction", "portfolio"]
        .iter()
        .any(|k| subject.get(k).is_some())
    {
        return Err(OrganError::value_error(
            "输入至少需要 patent / late / reduction / portfolio 之一",
        ));
    }
    let preview = subject.get("preview").map(|v| v.truthy()).unwrap_or(false);
    let lib = library()?;
    let mut findings: Vec<Finding> = vec![];
    findings.extend(annuity_findings(subject, lib, basis, preview)?);
    findings.extend(late_findings(subject, lib, basis, preview)?);
    findings.extend(reduction_findings(subject, lib, basis, preview)?);
    findings.extend(portfolio_findings(subject, lib, basis)?);
    to_records(findings)
}
