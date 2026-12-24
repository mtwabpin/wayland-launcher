//! Numbers for the calculator: exact fractions as long as they fit, so that 0.1 + 0.2 is 0.3, and floating point after that.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    /// A fraction in lowest terms. The lower part is above 0.
    Exact(i128, i128),
    Float(f64),
}
use Number::*;

fn common(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.try_into().unwrap_or(1)
}

impl Number {
    pub fn whole(n: i128) -> Number {
        Exact(n, 1)
    }

    fn fraction(up: i128, low: i128) -> Option<Number> {
        let c = common(up, low).max(1) * low.signum();
        let (up, low) = (up.checked_div(c)?, low.checked_div(c)?);
        (low > 0).then_some(Exact(up, low))
    }

    /// A floating point result, as a whole number when it is one. None for infinity and "not a number".
    pub fn float(f: f64) -> Option<Number> {
        if f.fract() == 0.0 && f.abs() < 9e15 {
            return Some(Exact(f as i128, 1));
        }
        f.is_finite().then_some(Float(f))
    }

    pub fn to_f64(self) -> f64 {
        match self {
            Exact(up, low) => up as f64 / low as f64,
            Float(f) => f,
        }
    }

    /// The whole number it is, if it is one.
    pub fn integer(self) -> Option<i128> {
        match self {
            Exact(n, 1) => Some(n),
            _ => None,
        }
    }

    pub fn is_zero(self) -> bool {
        self.to_f64() == 0.0
    }

    /// "1234.5", digits and at most one point.
    pub fn parse(digits: &str) -> Option<Number> {
        let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
        let part = part.trim_end_matches('0');
        let exact = || Number::fraction(format!("{whole}{part}").parse().ok()?, 10i128.checked_pow(part.len() as u32)?);
        exact().or_else(|| Number::float(digits.parse().ok()?))
    }

    pub fn neg(self) -> Number {
        match self {
            Exact(up, low) => up.checked_neg().map_or(Float(-self.to_f64()), |up| Exact(up, low)),
            Float(f) => Float(-f),
        }
    }

    pub fn add(self, other: Number) -> Option<Number> {
        let exact = || {
            let (Exact(a, b), Exact(c, d)) = (self, other) else { return None };
            let shared = common(b, d);
            let (left, right) = (d / shared, b / shared);
            Number::fraction(a.checked_mul(left)?.checked_add(c.checked_mul(right)?)?, b.checked_mul(left)?)
        };
        exact().or_else(|| Number::float(self.to_f64() + other.to_f64()))
    }

    pub fn mul(self, other: Number) -> Option<Number> {
        let exact = || {
            let (Exact(a, b), Exact(c, d)) = (self, other) else { return None };
            let (x, y) = (common(a, d).max(1), common(c, b).max(1));
            Number::fraction((a / x).checked_mul(c / y)?, (b / y).checked_mul(d / x)?)
        };
        exact().or_else(|| Number::float(self.to_f64() * other.to_f64()))
    }

    /// None when dividing by 0.
    pub fn div(self, other: Number) -> Option<Number> {
        match other {
            _ if other.is_zero() => None,
            Exact(up, low) if up != i128::MIN => self.mul(Exact(low * up.signum(), up.abs())),
            _ => Number::float(self.to_f64() / other.to_f64()),
        }
    }

    pub fn floor(self) -> Number {
        match self {
            Exact(up, low) => Exact(up.div_euclid(low), 1),
            Float(f) => Number::float(f.floor()).unwrap_or(self),
        }
    }

    pub fn pow(self, exponent: Number) -> Option<Number> {
        let exact = || {
            let (Exact(up, low), Some(n)) = (self, exponent.integer()) else { return None };
            if n < 0 {
                return Exact(1, 1).div(Exact(up, low))?.pow(Exact(n.checked_neg()?, 1));
            }
            // Only 0, 1 and -1 can have a large exponent and still fit.
            let n = if up.unsigned_abs() <= 1 && low == 1 { if n == 0 { 0 } else { 2 - (n % 2) as u32 } } else { n.try_into().ok()? };
            Some(Exact(up.checked_pow(n)?, low.checked_pow(n)?))
        };
        exact().or_else(|| Number::float(self.to_f64().powf(exponent.to_f64())))
    }

    /// Digits with a point and without separators, and whether something was rounded away.
    pub fn text(self) -> (String, bool) {
        if let Exact(up, low) = self
            && let Some(text) = decimal(up, low)
        {
            return (text, false);
        }
        let f = self.to_f64();
        if f == 0.0 {
            return ("0".into(), false);
        }
        let magnitude = f.abs().log10().floor() as i32;
        if !(-9..21).contains(&magnitude) {
            let text = format!("{f:.10e}");
            let (digits, exponent) = text.split_once('e').unwrap();
            return (format!("{}e{exponent}", trim(digits)), true);
        }
        // Up to 10 decimals, but no more than the 15 digits floating point can hold.
        let decimals = if magnitude < 0 { 9 - magnitude } else { (14 - magnitude).clamp(0, 10) };
        (trim(&format!("{f:.0$}", decimals as usize)).into(), true)
    }

    /// Like `text`, for measurements: a long number is cut to 8 digits, but never before the point.
    pub fn short(self) -> (String, bool) {
        let (text, rounded) = self.text();
        let digits = text.trim_start_matches(['-', '0', '.']).chars().filter(char::is_ascii_digit).count();
        if text.contains('e') || !text.contains('.') || (digits <= 11 && !rounded) {
            return (text, rounded);
        }
        let f = self.to_f64();
        let decimals = (7 - f.abs().log10().floor() as i32).max(0);
        (trim(&format!("{f:.0$}", decimals as usize)).into(), true)
    }
}

fn trim(digits: &str) -> &str {
    if digits.contains('.') { digits.trim_end_matches('0').trim_end_matches('.') } else { digits }
}

/// All digits of a fraction, if there are at most 20 after the point.
fn decimal(up: i128, low: i128) -> Option<String> {
    let mut text = format!("{}{}", if up < 0 { "-" } else { "" }, up.unsigned_abs() / low.unsigned_abs());
    let (mut rest, low) = (up.unsigned_abs() % low.unsigned_abs(), low.unsigned_abs());
    if rest > 0 {
        text.push('.');
    }
    for _ in 0..20 {
        if rest == 0 {
            break;
        }
        rest = rest.checked_mul(10)?;
        text.push((b'0' + (rest / low) as u8) as char);
        rest %= low;
    }
    (rest == 0).then_some(text)
}

/// 1234567.891 becomes 1,234,567.891
pub fn grouped(digits: &str) -> String {
    let start = digits.starts_with('-') as usize;
    let end = digits.find(['.', 'e']).unwrap_or(digits.len());
    let mut out = digits[..start].to_string();
    for (i, c) in digits[start..end].chars().enumerate() {
        if i > 0 && (end - start - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + &digits[end..]
}
