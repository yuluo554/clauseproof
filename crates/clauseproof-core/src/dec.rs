//! Minimal CPython `decimal.Decimal` replica for exact comparison and formatting.

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dec {
    pub mant: i128,
    pub exp: i32,
}

fn digits_count(n: i128) -> usize {
    n.abs().to_string().len()
}

impl Dec {
    pub fn parse(s: &str) -> Option<Dec> {
        let s = s.trim();
        let (neg, s) = match s.as_bytes().first() {
            Some(b'-') => (true, &s[1..]),
            Some(b'+') => (false, &s[1..]),
            _ => (false, s),
        };
        let (mant, exp) = match s.split_once(['e', 'E']) {
            Some((body, e)) => (body, e.parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (int_part, frac_part) = match mant.split_once('.') {
            Some((a, b)) => (a, b),
            None => (mant, ""),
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
    pub fn from_f64(f: f64) -> Option<Dec> {
        if !f.is_finite() {
            return None;
        }
        let s = format!("{:?}", f);
        Self::parse(&s)
    }
    pub fn zero() -> Dec {
        Dec { mant: 0, exp: 0 }
    }
    pub fn cmp_dec(&self, o: &Dec) -> Ordering {
        let e = self.exp.min(o.exp);
        let a = self
            .mant
            .checked_mul(10i128.pow((self.exp - e) as u32))
            .unwrap_or(self.mant);
        let b = o
            .mant
            .checked_mul(10i128.pow((o.exp - e) as u32))
            .unwrap_or(o.mant);
        a.cmp(&b)
    }
    pub fn sub(&self, o: &Dec) -> Dec {
        let e = self.exp.min(o.exp);
        let a = self.mant * 10i128.pow((self.exp - e) as u32);
        let b = o.mant * 10i128.pow((o.exp - e) as u32);
        Dec {
            mant: a - b,
            exp: e,
        }
    }
    pub fn mul(&self, o: &Dec) -> Dec {
        Dec {
            mant: self.mant * o.mant,
            exp: self.exp + o.exp,
        }
    }
    pub fn div(&self, o: &Dec) -> Dec {
        if o.mant == 0 || self.mant == 0 {
            return Dec::zero();
        }
        let precision = 28i32;
        let mut shift =
            precision - digits_count(self.mant.abs()) as i32 + digits_count(o.mant.abs()) as i32;
        loop {
            if shift < 0 {
                shift = 0;
                break;
            }
            let Some(num) = self.mant.checked_mul(10i128.pow(shift as u32)) else {
                shift -= 1;
                continue;
            };
            let d = digits_count(num.abs() / o.mant.abs());
            if d < precision as usize {
                shift += 1;
            } else if d > precision as usize {
                shift -= 1;
            } else {
                break;
            }
        }
        let num = self.mant * 10i128.pow(shift as u32);
        let den = o.mant;
        let neg = (num < 0) ^ (den < 0);
        let an = num.abs();
        let bn = den.abs();
        let mut q = an / bn;
        let rem = an % bn;
        if rem * 2 > bn || (rem * 2 == bn && q % 2 != 0) {
            q += 1;
        }
        let mut exp = self.exp - o.exp - shift;
        if digits_count(q) > precision as usize {
            q /= 10;
            exp += 1;
        }
        while q % 10 == 0 && q != 0 {
            q /= 10;
            exp += 1;
        }
        let mut m = q;
        if neg {
            m = -m;
        }
        Dec { mant: m, exp }
    }
    pub fn fmt_py(&self) -> String {
        let neg = self.mant < 0;
        let digits = self.mant.abs().to_string();
        let exp = self.exp;
        let adjusted = digits.len() as i32 - 1 + exp;
        let out = if exp <= 0 && adjusted >= -6 {
            if exp == 0 {
                digits.clone()
            } else {
                let point = digits.len() as i32 + exp;
                if point <= 0 {
                    format!("0.{}{}", "0".repeat((-point) as usize), digits)
                } else {
                    format!(
                        "{}.{}",
                        &digits[..point as usize],
                        &digits[point as usize..]
                    )
                }
            }
        } else {
            let e_sign = if exp >= 0 { '+' } else { '-' };
            if digits.len() == 1 {
                format!("{}E{}{}", digits, e_sign, exp.abs())
            } else {
                format!("{}.{}E{}{}", &digits[..1], &digits[1..], e_sign, exp.abs())
            }
        };
        if neg {
            format!("-{}", out)
        } else {
            out
        }
    }
}
