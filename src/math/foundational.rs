//! Foundational Mathematics: exact Rationals, Complex numbers, Ratios/Percentages,
//! deterministic 64-bit Miller-Rabin primality, Pollard's Rho factorization, egcd,
//! modular inverse, Chinese Remainder Theorem, Euler's totient, fast Fibonacci.

use crate::math::{MathError, MathResult};
use std::fmt;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Exact greatest common divisor (non-negative).
pub fn gcd_i128(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

pub fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

pub fn lcm_i128(a: i128, b: i128) -> MathResult<i128> {
    if a == 0 || b == 0 {
        return Ok(0);
    }
    let g = gcd_i128(a, b);
    (a / g)
        .abs()
        .checked_mul(b.abs())
        .ok_or_else(|| MathError::new("lcm overflow"))
}

/// Extended Euclidean algorithm: returns (g, x, y) such that a*x + b*y == g.
pub fn egcd(a: i128, b: i128) -> (i128, i128, i128) {
    if b == 0 {
        if a >= 0 { (a, 1, 0) } else { (-a, -1, 0) }
    } else {
        let (g, x1, y1) = egcd(b, a % b);
        (g, y1, x1 - (a / b) * y1)
    }
}

/// Modular inverse of `a` mod `m` (if gcd(a, m) == 1).
pub fn mod_inv(a: i128, m: i128) -> MathResult<i128> {
    if m <= 0 {
        return Err(MathError::new("modulus must be positive"));
    }
    let (g, x, _) = egcd(a.rem_euclid(m), m);
    if g != 1 {
        return Err(MathError::new(format!("{} has no inverse modulo {}", a, m)));
    }
    Ok(x.rem_euclid(m))
}

/// Overflow-safe modular multiplication (a * b) % m for u64 via u128.
#[inline]
pub fn mod_mul(a: u64, b: u64, m: u64) -> u64 {
    ((a as u128 * b as u128) % m as u128) as u64
}

/// Binary exponentiation: base^exp mod m.
pub fn mod_pow(mut base: u64, mut exp: u64, m: u64) -> u64 {
    if m == 1 {
        return 0;
    }
    let mut result = 1u64;
    base %= m;
    while exp > 0 {
        if exp & 1 == 1 {
            result = mod_mul(result, base, m);
        }
        exp >>= 1;
        if exp > 0 {
            base = mod_mul(base, base, m);
        }
    }
    result
}

/// Deterministic Miller-Rabin primality test exact for ALL u64 integers.
pub fn is_prime(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    const SMALL: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
    for &p in &SMALL {
        if n == p {
            return true;
        }
        if n % p == 0 {
            return false;
        }
    }
    let mut d = n - 1;
    let mut s = 0u32;
    while d & 1 == 0 {
        d >>= 1;
        s += 1;
    }
    // Bases sufficient deterministically for all 64-bit integers.
    const BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
    'witness: for &a in &BASES {
        if a >= n {
            continue;
        }
        let mut x = mod_pow(a, d, n);
        if x == 1 || x == n - 1 {
            continue;
        }
        for _ in 1..s {
            x = mod_mul(x, x, n);
            if x == n - 1 {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

fn pollard_rho(n: u64) -> u64 {
    if n % 2 == 0 {
        return 2;
    }
    for c in 1u64..1000 {
        let f = |x: u64| -> u64 {
            let sq = mod_mul(x, x, n);
            if sq >= n - c { sq - (n - c) } else { sq + c }
        };
        let mut x = 2u64;
        let mut y = 2u64;
        let mut d = 1u64;
        while d == 1 {
            x = f(x);
            y = f(f(y));
            let diff = if x > y { x - y } else { y - x };
            d = gcd_u64(diff, n);
        }
        if d != n {
            return d;
        }
    }
    n
}

/// Complete sorted prime factorization of n as (prime, exponent) pairs.
pub fn factorize(mut n: u64) -> Vec<(u64, u32)> {
    if n <= 1 {
        return Vec::new();
    }
    let mut primes = Vec::new();
    // Trial division for tiny primes for speed
    for p in [2u64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31] {
        while n % p == 0 {
            primes.push(p);
            n /= p;
        }
    }
    fn rec(v: u64, out: &mut Vec<u64>) {
        if v == 1 {
            return;
        }
        if is_prime(v) {
            out.push(v);
            return;
        }
        let d = pollard_rho(v);
        if d == v {
            // Fallback odd trial division
            let mut k = 37u64;
            while k * k <= v {
                if v % k == 0 {
                    rec(k, out);
                    rec(v / k, out);
                    return;
                }
                k += 2;
            }
            out.push(v);
            return;
        }
        rec(d, out);
        rec(v / d, out);
    }
    rec(n, &mut primes);
    primes.sort_unstable();
    let mut grouped: Vec<(u64, u32)> = Vec::new();
    for p in primes {
        if let Some(last) = grouped.last_mut() {
            if last.0 == p {
                last.1 += 1;
                continue;
            }
        }
        grouped.push((p, 1));
    }
    grouped
}

/// Euler's totient φ(n).
pub fn totient(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut res = n;
    for (p, _) in factorize(n) {
        res = res / p * (p - 1);
    }
    res
}

/// Chinese Remainder Theorem: solves x ≡ r_i (mod m_i) for pairwise coprime m_i.
pub fn crt(congruences: &[(i128, i128)]) -> MathResult<(i128, i128)> {
    if congruences.is_empty() {
        return Ok((0, 1));
    }
    let (mut x, mut m) = (congruences[0].0.rem_euclid(congruences[0].1), congruences[0].1);
    for &(r, n) in &congruences[1..] {
        if n <= 0 {
            return Err(MathError::new("CRT modulus must be positive"));
        }
        let (g, s, _) = egcd(m, n);
        let diff = r - x;
        if diff % g != 0 {
            return Err(MathError::new("CRT system has no solution"));
        }
        let l = n / g;
        let k = ((diff / g) * s).rem_euclid(l);
        x += m * k;
        m = m.checked_mul(l).ok_or_else(|| MathError::new("CRT modulus overflow"))?;
        x = x.rem_euclid(m);
    }
    Ok((x, m))
}

/// Fast-doubling exact Fibonacci for n <= 185 (u128).
pub fn fib_u128(n: u32) -> MathResult<u128> {
    fn fd(k: u32) -> MathResult<(u128, u128)> {
        if k == 0 {
            return Ok((0, 1));
        }
        let (a, b) = fd(k >> 1)?;
        let two_b_minus_a = b
            .checked_mul(2)
            .and_then(|v| v.checked_sub(a))
            .ok_or_else(|| MathError::new("fib overflow"))?;
        let c = a.checked_mul(two_b_minus_a).ok_or_else(|| MathError::new("fib overflow"))?;
        let d = a
            .checked_mul(a)
            .and_then(|a2| b.checked_mul(b).and_then(|b2| a2.checked_add(b2)))
            .ok_or_else(|| MathError::new("fib overflow"))?;
        if k & 1 == 0 {
            Ok((c, d))
        } else {
            Ok((d, c.checked_add(d).ok_or_else(|| MathError::new("fib overflow"))?))
        }
    }
    Ok(fd(n)?.0)
}

/// Exact normalized Rational number num/den (den > 0, gcd(|num|, den) == 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rat {
    pub num: i128,
    pub den: i128,
}

impl Rat {
    pub const ZERO: Rat = Rat { num: 0, den: 1 };
    pub const ONE: Rat = Rat { num: 1, den: 1 };

    pub fn new(num: i128, den: i128) -> MathResult<Self> {
        if den == 0 {
            return Err(MathError::new("rational denominator cannot be zero"));
        }
        if num == 0 {
            return Ok(Self::ZERO);
        }
        let (mut n, mut d) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = gcd_i128(n, d);
        n /= g;
        d /= g;
        Ok(Self { num: n, den: d })
    }

    pub fn from_int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    pub fn recip(self) -> MathResult<Self> {
        Self::new(self.den, self.num)
    }

    pub fn percentage_of(part: Rat, whole: Rat) -> MathResult<Rat> {
        let ratio = (part / whole)?;
        Ok(ratio * Rat::from_int(100))
    }
}

impl fmt::Display for Rat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 { write!(f, "{}", self.num) } else { write!(f, "{}/{}", self.num, self.den) }
    }
}

impl Add for Rat {
    type Output = Rat;
    fn add(self, o: Rat) -> Rat {
        Rat::new(self.num * o.den + o.num * self.den, self.den * o.den).unwrap()
    }
}
impl Sub for Rat {
    type Output = Rat;
    fn sub(self, o: Rat) -> Rat {
        Rat::new(self.num * o.den - o.num * self.den, self.den * o.den).unwrap()
    }
}
impl Mul for Rat {
    type Output = Rat;
    fn mul(self, o: Rat) -> Rat {
        Rat::new(self.num * o.num, self.den * o.den).unwrap()
    }
}
impl Div for Rat {
    type Output = MathResult<Rat>;
    fn div(self, o: Rat) -> MathResult<Rat> {
        Rat::new(self.num * o.den, self.den * o.num)
    }
}
impl Neg for Rat {
    type Output = Rat;
    fn neg(self) -> Rat {
        Rat { num: -self.num, den: self.den }
    }
}

/// Complex number re + im·i over IEEE-754 f64.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    pub const ZERO: Complex = Complex { re: 0.0, im: 0.0 };
    pub const ONE: Complex = Complex { re: 1.0, im: 0.0 };
    pub const I: Complex = Complex { re: 0.0, im: 1.0 };

    pub fn new(re: f64, im: f64) -> Self { Self { re, im } }
    pub fn from_polar(r: f64, theta: f64) -> Self { Self { re: r * theta.cos(), im: r * theta.sin() } }
    pub fn conj(self) -> Self { Self { re: self.re, im: -self.im } }
    pub fn abs(self) -> f64 { self.re.hypot(self.im) }
    pub fn arg(self) -> f64 { self.im.atan2(self.re) }
    pub fn norm_sq(self) -> f64 { self.re * self.re + self.im * self.im }

    pub fn exp(self) -> Self {
        let er = self.re.exp();
        Self { re: er * self.im.cos(), im: er * self.im.sin() }
    }

    pub fn ln(self) -> MathResult<Self> {
        let r = self.abs();
        if r == 0.0 {
            return Err(MathError::new("ln(0) undefined"));
        }
        Ok(Self { re: r.ln(), im: self.arg() })
    }

    pub fn sqrt(self) -> Self {
        let r = self.abs();
        let re = ((r + self.re).max(0.0) * 0.5).sqrt();
        let im_mag = ((r - self.re).max(0.0) * 0.5).sqrt();
        Self { re, im: if self.im < 0.0 { -im_mag } else { im_mag } }
    }

    pub fn pow(self, exp: Complex) -> MathResult<Self> {
        if self.re == 0.0 && self.im == 0.0 {
            return Ok(if exp.re == 0.0 && exp.im == 0.0 { Self::ONE } else { Self::ZERO });
        }
        Ok((self.ln()? * exp).exp())
    }

    pub fn sin(self) -> Self {
        Self {
            re: self.re.sin() * self.im.cosh(),
            im: self.re.cos() * self.im.sinh(),
        }
    }

    pub fn cos(self) -> Self {
        Self {
            re: self.re.cos() * self.im.cosh(),
            im: -self.re.sin() * self.im.sinh(),
        }
    }
}

impl fmt::Display for Complex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.im >= 0.0 {
            write!(f, "{:.6}+{:.6}i", self.re, self.im)
        } else {
            write!(f, "{:.6}{:.6}i", self.re, self.im)
        }
    }
}

impl Add for Complex {
    type Output = Complex;
    fn add(self, o: Complex) -> Complex { Complex::new(self.re + o.re, self.im + o.im) }
}
impl Sub for Complex {
    type Output = Complex;
    fn sub(self, o: Complex) -> Complex { Complex::new(self.re - o.re, self.im - o.im) }
}
impl Mul for Complex {
    type Output = Complex;
    fn mul(self, o: Complex) -> Complex {
        Complex::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
}
impl Div for Complex {
    type Output = MathResult<Complex>;
    fn div(self, o: Complex) -> MathResult<Complex> {
        let d = o.norm_sq();
        if d == 0.0 {
            return Err(MathError::new("complex division by zero"));
        }
        Ok(Complex::new((self.re * o.re + self.im * o.im) / d, (self.im * o.re - self.re * o.im) / d))
    }
}
impl Neg for Complex {
    type Output = Complex;
    fn neg(self) -> Complex { Complex::new(-self.re, -self.im) }
}
