use std::fmt;

/// Seven-dimensional abelian group exponent vector for compile-time dimensional analysis.
/// [Length(m), Time(s), Mass(kg), Angle(rad), Pixels(px), Normalized(unit), Frequency-base?].
/// Actually: Hz = T^-1, so we use [L(m), T(s), M(kg), A(rad), P(px), C(color/norm)].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Unit {
    pub m: i8,   // length (meters)
    pub s: i8,   // time (seconds)
    pub kg: i8,  // mass (kilograms)
    pub rad: i8, // angle (radians)
    pub px: i8,  // screen pixels
    pub u: i8,   // normalized unit ratio (e.g. color channel / alpha / UV)
}

impl Unit {
    pub const NONE: Unit = Unit { m: 0, s: 0, kg: 0, rad: 0, px: 0, u: 0 };
    pub const M: Unit = Unit { m: 1, s: 0, kg: 0, rad: 0, px: 0, u: 0 };
    pub const S: Unit = Unit { m: 0, s: 1, kg: 0, rad: 0, px: 0, u: 0 };
    pub const KG: Unit = Unit { m: 0, s: 0, kg: 1, rad: 0, px: 0, u: 0 };
    pub const RAD: Unit = Unit { m: 0, s: 0, kg: 0, rad: 1, px: 0, u: 0 };
    pub const PX: Unit = Unit { m: 0, s: 0, kg: 0, rad: 0, px: 1, u: 0 };
    pub const U: Unit = Unit { m: 0, s: 0, kg: 0, rad: 0, px: 0, u: 1 };
    pub const HZ: Unit = Unit { m: 0, s: -1, kg: 0, rad: 0, px: 0, u: 0 };
    pub const MPS: Unit = Unit { m: 1, s: -1, kg: 0, rad: 0, px: 0, u: 0 };
    pub const MPS2: Unit = Unit { m: 1, s: -2, kg: 0, rad: 0, px: 0, u: 0 };

    pub fn is_dimensionless(&self) -> bool {
        *self == Self::NONE
    }

    pub fn mul(self, rhs: Unit) -> Option<Unit> {
        Some(Unit {
            m: self.m.checked_add(rhs.m)?,
            s: self.s.checked_add(rhs.s)?,
            kg: self.kg.checked_add(rhs.kg)?,
            rad: self.rad.checked_add(rhs.rad)?,
            px: self.px.checked_add(rhs.px)?,
            u: self.u.checked_add(rhs.u)?,
        })
    }

    pub fn div(self, rhs: Unit) -> Option<Unit> {
        Some(Unit {
            m: self.m.checked_sub(rhs.m)?,
            s: self.s.checked_sub(rhs.s)?,
            kg: self.kg.checked_sub(rhs.kg)?,
            rad: self.rad.checked_sub(rhs.rad)?,
            px: self.px.checked_sub(rhs.px)?,
            u: self.u.checked_sub(rhs.u)?,
        })
    }

    pub fn pow(self, k: i8) -> Option<Unit> {
        Some(Unit {
            m: self.m.checked_mul(k)?,
            s: self.s.checked_mul(k)?,
            kg: self.kg.checked_mul(k)?,
            rad: self.rad.checked_mul(k)?,
            px: self.px.checked_mul(k)?,
            u: self.u.checked_mul(k)?,
        })
    }

    pub fn sqrt(self) -> Option<Unit> {
        if self.m % 2 != 0
            || self.s % 2 != 0
            || self.kg % 2 != 0
            || self.rad % 2 != 0
            || self.px % 2 != 0
            || self.u % 2 != 0
        {
            return None;
        }
        Some(Unit {
            m: self.m / 2,
            s: self.s / 2,
            kg: self.kg / 2,
            rad: self.rad / 2,
            px: self.px / 2,
            u: self.u / 2,
        })
    }

    /// Parse a literal suffix or unit name. Returns (unit, multiplier_to_canonical).
    pub fn from_suffix(s: &str) -> Option<(Unit, f64)> {
        match s {
            "m" => Some((Self::M, 1.0)),
            "cm" => Some((Self::M, 0.01)),
            "mm" => Some((Self::M, 0.001)),
            "km" => Some((Self::M, 1000.0)),
            "s" | "sec" => Some((Self::S, 1.0)),
            "ms" => Some((Self::S, 0.001)),
            "min" => Some((Self::S, 60.0)),
            "kg" => Some((Self::KG, 1.0)),
            "g" => Some((Self::KG, 0.001)),
            "rad" => Some((Self::RAD, 1.0)),
            "deg" => Some((Self::RAD, std::f64::consts::PI / 180.0)),
            "px" => Some((Self::PX, 1.0)),
            "norm" => Some((Self::U, 1.0)),
            "Hz" | "hz" => Some((Self::HZ, 1.0)),
            "kHz" | "khz" => Some((Self::HZ, 1000.0)),
            "mps" => Some((Self::MPS, 1.0)),
            "mps2" => Some((Self::MPS2, 1.0)),
            "N" | "newton" => Some((Unit { m: 1, s: -2, kg: 1, rad: 0, px: 0, u: 0 }, 1.0)),
            "J" | "joule" | "joules" => Some((Unit { m: 2, s: -2, kg: 1, rad: 0, px: 0, u: 0 }, 1.0)),
            "kJ" => Some((Unit { m: 2, s: -2, kg: 1, rad: 0, px: 0, u: 0 }, 1000.0)),
            "W" | "watt" | "watts" => Some((Unit { m: 2, s: -3, kg: 1, rad: 0, px: 0, u: 0 }, 1.0)),
            "kW" => Some((Unit { m: 2, s: -3, kg: 1, rad: 0, px: 0, u: 0 }, 1000.0)),
            "Pa" => Some((Unit { m: -1, s: -2, kg: 1, rad: 0, px: 0, u: 0 }, 1.0)),
            _ => None,
        }
    }

    /// Parse compound unit notation like "m/s", "m/s^2", "kg*m/s^2".
    pub fn parse_expr(text: &str) -> Option<Unit> {
        Self::parse_expr_with_scale(text).map(|(u, _)| u)
    }

    pub fn parse_expr_with_scale(text: &str) -> Option<(Unit, f64)> {
        let mut acc = Unit::NONE;
        let mut scale = 1.0f64;
        let mut div_mode = false;
        let mut i = 0;
        let bytes = text.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'*' {
                div_mode = false;
                i += 1;
                continue;
            }
            if bytes[i] == b'/' {
                div_mode = true;
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let name = &text[start..i];
            if name.is_empty() {
                return None;
            }
            let (base, s) = Self::from_suffix(name)?;
            let mut exp: i8 = 1;
            if i < bytes.len() && bytes[i] == b'^' {
                i += 1;
                let neg = if i < bytes.len() && bytes[i] == b'-' {
                    i += 1;
                    true
                } else {
                    false
                };
                let es = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let val: i8 = text[es..i].parse().ok()?;
                exp = if neg { -val } else { val };
            }
            let term = base.pow(exp)?;
            let factor = s.powi(exp as i32);
            acc = if div_mode { acc.div(term)? } else { acc.mul(term)? };
            scale = if div_mode { scale / factor } else { scale * factor };
        }
        Some((acc, scale))
    }

    pub fn format_short(&self) -> String {
        if self.is_dimensionless() {
            return String::new();
        }
        if *self == Self::HZ {
            return "Hz".to_string();
        }
        let mut num = Vec::new();
        let mut den = Vec::new();
        for (val, label) in [
            (self.m, "m"),
            (self.kg, "kg"),
            (self.px, "px"),
            (self.rad, "rad"),
            (self.u, "norm"),
            (self.s, "s"),
        ] {
            if val > 0 {
                if val == 1 {
                    num.push(label.to_string());
                } else {
                    num.push(format!("{}^{}", label, val));
                }
            } else if val < 0 {
                let p = -val;
                if p == 1 {
                    den.push(label.to_string());
                } else {
                    den.push(format!("{}^{}", label, p));
                }
            }
        }
        if num.is_empty() {
            den.iter().map(|d| format!("{}^-1", d)).collect::<Vec<_>>().join("*")
        } else if den.is_empty() {
            num.join("*")
        } else {
            format!("{}/{}", num.join("*"), den.join("*"))
        }
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.format_short();
        if s.is_empty() { write!(f, "1") } else { write!(f, "{}", s) }
    }
}
