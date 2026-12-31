//! CPython `decimal.Decimal` replica (default context: precision 28, ROUND_HALF_EVEN).
//!
//! Enough of the IEEE 754-2008 / General Decimal Arithmetic subset that the
//! legacy engines rely on: parse, +, -, *, /, quantize (HALF_UP / HALF_EVEN),
//! comparisons, `str(d)` and `format(d, "f")`.

use std::cmp::Ordering;

pub const PRECISION: usize = 28;

#[derive(Clone, Debug)]
pub struct PyDec {
    pub neg: bool,
    /// Coefficient digits, most significant first, no leading zeros (zero => [0]).
    pub digits: Vec<u8>,
    pub exp: i32,
}

fn strip_leading(v: &mut Vec<u8>) {
    let first = v.iter().position(|&d| d != 0);
    match first {
        Some(i) => {
            if i > 0 {
                v.drain(..i);
            }
        }
        None => {
            v.clear();
            v.push(0);
        }
    }
}

/// Compare two non-negative big-endian digit vectors.
fn cmp_mag(a: &[u8], b: &[u8]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for (x, y) in a.iter().zip(b.iter()) {
        if x != y {
            return x.cmp(y);
        }
    }
    Ordering::Equal
}

fn add_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let n = a.len().max(b.len());
    let mut out = vec![0u8; n + 1];
    let mut carry = 0u8;
    for i in 0..n {
        let da = if i < a.len() { a[a.len() - 1 - i] } else { 0 };
        let db = if i < b.len() { b[b.len() - 1 - i] } else { 0 };
        let s = da + db + carry;
        out[n - i] = s % 10;
        carry = s / 10;
    }
    out[0] = carry;
    let mut v = out;
    strip_leading(&mut v);
    v
}

/// a - b for a >= b (magnitude).
fn sub_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let n = a.len();
    let mut out = vec![0u8; n];
    let mut borrow = 0i8;
    for i in 0..n {
        let da = a[n - 1 - i] as i8;
        let db = if i < b.len() {
            b[b.len() - 1 - i] as i8
        } else {
            0
        };
        let mut d = da - db - borrow;
        if d < 0 {
            d += 10;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out[n - 1 - i] = d as u8;
    }
    let mut v = out;
    strip_leading(&mut v);
    v
}

fn mul_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let n = a.len();
    let m = b.len();
    let mut acc = vec![0u32; n + m];
    for i in 0..n {
        let da = a[n - 1 - i] as u32;
        if da == 0 {
            continue;
        }
        for j in 0..m {
            let db = b[m - 1 - j] as u32;
            acc[n + m - 1 - i - j] += da * db;
        }
    }
    let mut carry = 0u32;
    for k in (0..acc.len()).rev() {
        let s = acc[k] + carry;
        acc[k] = s % 10;
        carry = s / 10;
    }
    let mut v: Vec<u8> = acc.into_iter().map(|x| x as u8).collect();
    // carry cannot remain (max 81*len < 10^... ) — prepend if any
    while carry > 0 {
        v.insert(0, (carry % 10) as u8);
        carry /= 10;
    }
    strip_leading(&mut v);
    v
}

fn inc_mag(v: &mut Vec<u8>) {
    let mut i = v.len();
    loop {
        if i == 0 {
            v.insert(0, 1);
            return;
        }
        i -= 1;
        if v[i] == 9 {
            v[i] = 0;
        } else {
            v[i] += 1;
            return;
        }
    }
}

fn pad_zeros(v: &[u8], k: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() + k);
    out.extend_from_slice(v);
    out.resize(v.len() + k, 0);
    out
}

impl PyDec {
    pub fn zero() -> PyDec {
        PyDec {
            neg: false,
            digits: vec![0],
            exp: 0,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.digits.len() == 1 && self.digits[0] == 0
    }

    pub fn parse(s: &str) -> Option<PyDec> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let bytes = s.as_bytes();
        let mut i = 0;
        let mut neg = false;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            neg = bytes[i] == b'-';
            i += 1;
        }
        let mut digits: Vec<u8> = Vec::new();
        let mut seen_dot = false;
        let mut frac = 0i32;
        let mut any = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_digit() {
                digits.push(c - b'0');
                any = true;
                if seen_dot {
                    frac += 1;
                }
                i += 1;
            } else if c == b'.' && !seen_dot {
                seen_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if !any {
            return None;
        }
        let mut exp = -frac;
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            i += 1;
            let e: i32 = s[i..].parse().ok()?;
            exp += e;
        } else if i != bytes.len() {
            return None;
        }
        strip_leading(&mut digits);
        let zero = digits.len() == 1 && digits[0] == 0;
        if zero {
            neg = false;
        }
        Some(PyDec { neg, digits, exp })
    }

    pub fn from_i64(v: i64) -> PyDec {
        let neg = v < 0;
        let d = v
            .unsigned_abs()
            .to_string()
            .into_bytes()
            .into_iter()
            .map(|b| b - b'0')
            .collect();
        PyDec {
            neg,
            digits: d,
            exp: 0,
        }
    }

    /// JSON float literal -> Decimal (legacy packs load with `parse_float=Decimal`).
    pub fn from_json_float(f: f64) -> Option<PyDec> {
        if !f.is_finite() {
            return None;
        }
        let s = format!("{:?}", f);
        PyDec::parse(&s)
    }

    pub fn neg(&self) -> PyDec {
        let mut c = self.clone();
        if !c.is_zero() || c.neg {
            c.neg = !c.neg;
        } else {
            c.neg = true;
        }
        c
    }

    pub fn cmp_val(&self, o: &PyDec) -> Ordering {
        let az = self.is_zero();
        let bz = o.is_zero();
        if az && bz {
            return Ordering::Equal;
        }
        if az {
            return if o.neg {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        if bz {
            return if self.neg {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        if self.neg != o.neg {
            return if self.neg {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let ord = self.cmp_mag(o);
        if self.neg {
            ord.reverse()
        } else {
            ord
        }
    }

    fn cmp_mag(&self, o: &PyDec) -> Ordering {
        let adj_a = self.exp + self.digits.len() as i32 - 1;
        let adj_b = o.exp + o.digits.len() as i32 - 1;
        if adj_a != adj_b {
            return adj_a.cmp(&adj_b);
        }
        let n = self.digits.len().max(o.digits.len());
        for i in 0..n {
            let da = *self.digits.get(i).unwrap_or(&0);
            let db = *o.digits.get(i).unwrap_or(&0);
            if da != db {
                return da.cmp(&db);
            }
        }
        Ordering::Equal
    }

    fn round_kept(kept: &mut Vec<u8>, inc: bool) -> bool {
        // returns true when carry grew the coefficient by one digit
        if !inc {
            return false;
        }
        let before = kept.len();
        inc_mag(kept);
        kept.len() > before
    }

    /// Round to `PRECISION` significant digits (HALF_EVEN).
    fn round_prec(neg: bool, mut digits: Vec<u8>, exp: i32) -> PyDec {
        if digits.len() <= PRECISION {
            return PyDec { neg, digits, exp };
        }
        let k = digits.len() - PRECISION;
        let dropped = &digits[PRECISION..];
        let d0 = dropped[0];
        let rest_nonzero = dropped[1..].iter().any(|&d| d != 0);
        let last = digits[PRECISION - 1];
        let inc = if d0 > 5 {
            true
        } else if d0 < 5 {
            false
        } else if rest_nonzero {
            true
        } else {
            last % 2 == 1
        };
        digits.truncate(PRECISION);
        let mut exp = exp + k as i32;
        let grew = Self::round_kept(&mut digits, inc);
        if grew {
            digits.pop();
            exp += 1;
        }
        strip_leading(&mut digits);
        if digits.len() == 1 && digits[0] == 0 {
            return PyDec {
                neg: false,
                digits,
                exp,
            };
        }
        PyDec { neg, digits, exp }
    }

    pub fn add(&self, o: &PyDec) -> PyDec {
        let e = self.exp.min(o.exp);
        let a = pad_zeros(&self.digits, (self.exp - e) as usize);
        let b = pad_zeros(&o.digits, (o.exp - e) as usize);
        let (neg, mag) = if self.neg == o.neg {
            (self.neg, add_mag(&a, &b))
        } else {
            match cmp_mag(&a, &b) {
                Ordering::Equal => (false, vec![0]),
                Ordering::Greater => (self.neg, sub_mag(&a, &b)),
                Ordering::Less => (o.neg, sub_mag(&b, &a)),
            }
        };
        let neg = if mag.len() == 1 && mag[0] == 0 {
            false
        } else {
            neg
        };
        Self::round_prec(neg, mag, e)
    }

    pub fn sub(&self, o: &PyDec) -> PyDec {
        self.add(&o.neg())
    }

    pub fn mul(&self, o: &PyDec) -> PyDec {
        let mag = mul_mag(&self.digits, &o.digits);
        let neg = self.neg ^ o.neg;
        let exp = self.exp + o.exp;
        let neg = if mag.len() == 1 && mag[0] == 0 {
            false
        } else {
            neg
        };
        Self::round_prec(neg, mag, exp)
    }

    pub fn div(&self, o: &PyDec) -> Option<PyDec> {
        if o.is_zero() {
            return None;
        }
        let neg = self.neg ^ o.neg;
        if self.is_zero() {
            return Some(PyDec {
                neg: false,
                digits: vec![0],
                exp: self.exp - o.exp,
            });
        }
        let a = self.digits.clone();
        let b = o.digits.clone();
        let mut q: Vec<u8> = Vec::new();
        let mut rem: Vec<u8> = vec![0];
        let mut started = false;
        let mut sig = 0usize;
        // integer part: standard long division over digits of a
        for &d in &a {
            rem = mul_small(&rem, 10);
            rem = add_small(&rem, d);
            let mut qd = 0u8;
            while cmp_mag(&rem, &b) != Ordering::Less {
                rem = sub_mag(&rem, &b);
                qd += 1;
            }
            if qd != 0 || started {
                started = true;
                sig += 1;
                q.push(qd);
                if sig > PRECISION {
                    break;
                }
            }
        }
        let mut frac = 0i32;
        while !(rem.len() == 1 && rem[0] == 0) && sig <= PRECISION {
            rem = mul_small(&rem, 10);
            let mut qd = 0u8;
            while cmp_mag(&rem, &b) != Ordering::Less {
                rem = sub_mag(&rem, &b);
                qd += 1;
            }
            frac += 1;
            q.push(qd);
            if qd != 0 || started {
                started = true;
                sig += 1;
            }
            if sig > PRECISION {
                break;
            }
        }
        let exp0 = self.exp - o.exp - frac;
        let exact = rem.len() == 1 && rem[0] == 0;
        if exact {
            strip_leading(&mut q);
            let zero = q.len() == 1 && q[0] == 0;
            return Some(PyDec {
                neg: if zero { false } else { neg },
                digits: q,
                exp: exp0,
            });
        }
        // q holds PRECISION+1 significant digits (plus possible leading zeros already skipped since started)
        // Guard digit is the last one.
        let mut digits = q;
        // leading zeros can only appear if started was false — not possible here (rem nonzero => sig grew)
        strip_leading(&mut digits);
        let guard = digits.pop().unwrap_or(0);
        let sticky = true; // rem != 0
        let last = *digits.last().unwrap_or(&0);
        let inc = if guard > 5 {
            true
        } else if guard < 5 {
            false
        } else if sticky {
            true
        } else {
            last % 2 == 1
        };
        let mut exp = exp0 + 1;
        let grew = Self::round_kept(&mut digits, inc);
        if grew {
            digits.pop();
            exp += 1;
        }
        strip_leading(&mut digits);
        let zero = digits.len() == 1 && digits[0] == 0;
        Some(PyDec {
            neg: if zero { false } else { neg },
            digits,
            exp,
        })
    }

    /// Quantize to `exp` (e.g. exp = -3 for 3 decimal places).
    /// `half_up = true` mirrors ROUND_HALF_UP (ties away from zero); else ROUND_HALF_EVEN.
    pub fn quantize_exp(&self, target: i32, half_up: bool) -> Option<PyDec> {
        if self.exp >= target {
            let digits = pad_zeros(&self.digits, (self.exp - target) as usize);
            return Some(PyDec {
                neg: self.neg,
                digits,
                exp: target,
            });
        }
        let k = (target - self.exp) as usize;
        let len = self.digits.len();
        let (mut kept, inc) = if k < len {
            let kept = self.digits[..len - k].to_vec();
            let dropped = &self.digits[len - k..];
            let d0 = dropped[0];
            let rest = dropped[1..].iter().any(|&d| d != 0);
            let last = kept[kept.len() - 1];
            let inc = if half_up {
                d0 >= 5
            } else if d0 > 5 {
                true
            } else if d0 < 5 {
                false
            } else if rest {
                true
            } else {
                last % 2 == 1
            };
            (kept, inc)
        } else if k == len {
            let d0 = self.digits[0];
            let rest = self.digits[1..].iter().any(|&d| d != 0);
            let inc = if half_up {
                d0 >= 5
            } else {
                d0 > 5 || (d0 == 5 && rest)
            };
            (vec![0u8], inc)
        } else {
            (vec![0u8], false)
        };
        if inc {
            inc_mag(&mut kept);
        }
        strip_leading(&mut kept);
        Some(PyDec {
            neg: self.neg,
            digits: kept,
            exp: target,
        })
    }

    /// `int(d)` — truncate toward zero.
    pub fn to_i64_trunc(&self) -> i64 {
        let s = self.to_fixed();
        let v: i128 = match s.split_once('.') {
            Some((a, _)) => a.parse().unwrap_or(0),
            None => s.parse().unwrap_or(0),
        };
        v as i64
    }

    /// `int(d.to_integral_value(ROUND_FLOOR))` — floor toward -infinity.
    pub fn to_i64_floor(&self) -> i64 {
        let s = self.to_fixed();
        match s.split_once('.') {
            None => s.parse::<i64>().unwrap_or(0),
            Some((int_part, frac_part)) => {
                let base: i64 = int_part.parse().unwrap_or(0);
                let frac_nonzero = frac_part.chars().any(|c| c != '0');
                if self.neg && frac_nonzero {
                    base - 1
                } else {
                    base
                }
            }
        }
    }

    /// True when the decimal has no fractional digits.
    pub fn is_integral(&self) -> bool {
        if self.exp >= 0 {
            return true;
        }
        let k = (-self.exp) as usize;
        if k >= self.digits.len() {
            self.digits.iter().all(|&d| d == 0)
        } else {
            self.digits[self.digits.len() - k..].iter().all(|&d| d == 0)
        }
    }

    /// `float(d)` (used by CPython's `%f` formatting of Decimals).
    pub fn to_f64(&self) -> f64 {
        self.to_fixed().parse::<f64>().unwrap_or(0.0)
    }

    /// `str(d)` — CPython `Decimal.__str__` (to-scientific-string).
    pub fn to_py_str(&self) -> String {
        let s = self.format_str(false);
        if self.neg {
            format!("-{}", s)
        } else {
            s
        }
    }

    /// `format(d, "f")`.
    pub fn to_fixed(&self) -> String {
        let s = self.format_str(true);
        if self.neg {
            format!("-{}", s)
        } else {
            s
        }
    }

    fn format_str(&self, fixed: bool) -> String {
        let ds: String = self.digits.iter().map(|d| (b'0' + d) as char).collect();
        let len = self.digits.len() as i32;
        let adjusted = self.exp + len - 1;
        if fixed || (self.exp <= 0 && adjusted >= -6) {
            if self.exp >= 0 {
                format!("{}{}", ds, "0".repeat(self.exp as usize))
            } else {
                let point = len + self.exp;
                if point <= 0 {
                    format!("0.{}{}", "0".repeat((-point) as usize), ds)
                } else {
                    format!("{}.{}", &ds[..point as usize], &ds[point as usize..])
                }
            }
        } else {
            let e_sign = if self.exp >= 0 { '+' } else { '-' };
            let _ = e_sign; // scientific exponent is `adjusted`
            let exp_sign = if adjusted >= 0 { '+' } else { '-' };
            if ds.len() == 1 {
                format!("{}E{}{}", ds, exp_sign, adjusted.abs())
            } else {
                format!("{}.{}E{}{}", &ds[..1], &ds[1..], exp_sign, adjusted.abs())
            }
        }
    }
}

impl PartialEq for PyDec {
    fn eq(&self, other: &Self) -> bool {
        self.cmp_val(other) == Ordering::Equal
    }
}
impl Eq for PyDec {}

fn mul_small(v: &[u8], k: u8) -> Vec<u8> {
    if v.len() == 1 && v[0] == 0 {
        return vec![0];
    }
    let n = v.len();
    let mut out = vec![0u8; n + 1];
    let mut carry = 0u8;
    for i in 0..n {
        let d = v[n - 1 - i] * k + carry;
        out[n - i] = d % 10;
        carry = d / 10;
    }
    out[0] = carry;
    let mut v = out;
    strip_leading(&mut v);
    v
}

fn add_small(v: &[u8], k: u8) -> Vec<u8> {
    let mut out = v.to_vec();
    let mut i = out.len();
    let mut carry = k;
    while carry > 0 && i > 0 {
        i -= 1;
        let s = out[i] + carry;
        out[i] = s % 10;
        carry = s / 10;
    }
    while carry > 0 {
        out.insert(0, carry % 10);
        carry /= 10;
    }
    strip_leading(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> PyDec {
        PyDec::parse(s).unwrap()
    }

    #[test]
    fn parse_and_str_roundtrip() {
        assert_eq!(d("1.20").to_py_str(), "1.20");
        assert_eq!(d("0.000001").to_py_str(), "0.000001");
        assert_eq!(d("1e-7").to_py_str(), "1E-7");
        assert_eq!(d("1000").to_fixed(), "1000");
        assert_eq!(
            d("12345678901234567890").to_py_str(),
            "12345678901234567890"
        );
    }

    #[test]
    fn division_matches_cpython_precision() {
        assert_eq!(d("1.0").div(&d("2")).unwrap().to_py_str(), "0.5");
        assert_eq!(d("1.00").div(&d("2")).unwrap().to_py_str(), "0.50");
        assert_eq!(
            d("2").div(&d("3")).unwrap().to_py_str(),
            "0.6666666666666666666666666667"
        );
        assert_eq!(d("100").div(&d("10")).unwrap().to_py_str(), "10");
        assert_eq!(d("10").div(&d("0.5")).unwrap().to_py_str(), "2E+1");
        assert_eq!(d("10").div(&d("0.5")).unwrap().to_fixed(), "20");
        assert_eq!(d("1").div(&d("8")).unwrap().to_py_str(), "0.125");
        assert!(d("1").div(&d("0")).is_none());
    }

    #[test]
    fn add_sub_mul_keep_decimal_places() {
        assert_eq!(d("1.20").add(&d("3.4")).to_py_str(), "4.60");
        assert_eq!(d("2.66").mul(&d("100")).to_py_str(), "266.00");
        assert_eq!(d("1.5").mul(&d("1.5")).to_py_str(), "2.25");
        assert_eq!(d("0.3").sub(&d("0.1")).to_py_str(), "0.2");
    }

    #[test]
    fn quantize_half_up_and_half_even() {
        assert_eq!(d("2.5").quantize_exp(0, true).unwrap().to_fixed(), "3");
        assert_eq!(d("3.5").quantize_exp(0, true).unwrap().to_fixed(), "4");
        assert_eq!(d("-2.5").quantize_exp(0, true).unwrap().to_fixed(), "-3");
        assert_eq!(
            d("1.005").quantize_exp(-2, true).unwrap().to_fixed(),
            "1.01"
        );
        assert_eq!(
            d("1.004").quantize_exp(-2, true).unwrap().to_fixed(),
            "1.00"
        );
        assert_eq!(d("2.5").quantize_exp(0, false).unwrap().to_fixed(), "2");
        assert_eq!(d("3.5").quantize_exp(0, false).unwrap().to_fixed(), "4");
        assert_eq!(
            d("1.005").quantize_exp(-2, false).unwrap().to_fixed(),
            "1.00"
        );
        assert_eq!(
            d("9.999").quantize_exp(-2, true).unwrap().to_fixed(),
            "10.00"
        );
    }

    #[test]
    fn comparisons_and_integrals() {
        assert_eq!(d("1.0").cmp_val(&d("1.00")), Ordering::Equal);
        assert_eq!(d("1.01").cmp_val(&d("1.1")), Ordering::Less);
        assert_eq!(d("10").cmp_val(&d("9.99")), Ordering::Greater);
        assert!(d("2.00").is_integral());
        assert!(!d("2.5").is_integral());
        assert_eq!(d("-1.2").to_i64_floor(), -2);
        assert_eq!(d("-1.2").to_i64_trunc(), -1);
        assert_eq!(d("12").to_i64_trunc(), 12);
        assert_eq!(d("1.20").to_f64(), 1.2);
    }
}
