//! Applied Mathematics: Physics/Relativity, 2-link Robotics Kinematics,
//! Control Theory (PID & 1D Kalman Filter), Signal Processing (Radix-2 FFT/IFFT,
//! Hamming Window, Convolution), and Cryptographic Math (FIPS 180-4 SHA-256,
//! HMAC-SHA256, Diffie-Hellman modular exchange, educational textbook RSA over u64).

use crate::math::foundational::{egcd, is_prime, mod_inv, mod_pow, Complex};
use crate::math::{MathError, MathResult};
use std::f64::consts::PI;

pub const SPEED_OF_LIGHT: f64 = 299_792_458.0; // m/s
pub const GAS_CONSTANT_R: f64 = 8.314_462_618; // J/(mol·K)

// ───────────────────── Physics, Engineering & Robotics ─────────────────────

/// Special-relativity Lorentz factor γ = 1 / sqrt(1 - v²/c²).
pub fn lorentz_factor(v_mps: f64) -> MathResult<f64> {
    let beta = v_mps / SPEED_OF_LIGHT;
    if beta.abs() >= 1.0 {
        return Err(MathError::new("velocity must satisfy |v| < c"));
    }
    Ok(1.0 / (1.0 - beta * beta).sqrt())
}

/// Relativistic kinetic energy (γ - 1) m c².
pub fn kinetic_energy_rel(mass_kg: f64, v_mps: f64) -> MathResult<f64> {
    if mass_kg < 0.0 {
        return Err(MathError::new("mass must be non-negative"));
    }
    let gamma = lorentz_factor(v_mps)?;
    Ok((gamma - 1.0) * mass_kg * SPEED_OF_LIGHT * SPEED_OF_LIGHT)
}

/// Ideal gas pressure P = nRT / V.
pub fn ideal_gas_pressure(moles: f64, temp_k: f64, volume_m3: f64) -> MathResult<f64> {
    if volume_m3 <= 0.0 || temp_k < 0.0 || moles < 0.0 {
        return Err(MathError::new("invalid gas parameters"));
    }
    Ok(moles * GAS_CONSTANT_R * temp_k / volume_m3)
}

/// Simple harmonic oscillator x(t) = A cos(ωt + φ).
pub fn harmonic_position(amp: f64, omega: f64, phi: f64, t: f64) -> f64 {
    amp * (omega * t + phi).cos()
}

/// Planar 2-link robotic arm forward kinematics: returns (x, y) of end effector.
pub fn planar_2link_fk(l1: f64, l2: f64, theta1: f64, theta2: f64) -> (f64, f64) {
    let x = l1 * theta1.cos() + l2 * (theta1 + theta2).cos();
    let y = l1 * theta1.sin() + l2 * (theta1 + theta2).sin();
    (x, y)
}

/// Planar 2-link inverse kinematics (elbow-down branch).
pub fn planar_2link_ik(l1: f64, l2: f64, x: f64, y: f64) -> MathResult<(f64, f64)> {
    let r2 = x * x + y * y;
    let cos_t2 = (r2 - l1 * l1 - l2 * l2) / (2.0 * l1 * l2);
    if !(-1.0..=1.0).contains(&cos_t2) {
        return Err(MathError::new("target unreachable for 2-link arm"));
    }
    let sin_t2 = (1.0 - cos_t2 * cos_t2).max(0.0).sqrt();
    let theta2 = sin_t2.atan2(cos_t2);
    let theta1 = y.atan2(x) - (l2 * sin_t2).atan2(l1 + l2 * cos_t2);
    Ok((theta1, theta2))
}

// ───────────────────────────── Control Theory ────────────────────────────

#[derive(Debug, Clone)]
pub struct PidController {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
    integral: f64,
    prev_err: f64,
    has_prev: bool,
    pub integral_limit: Option<f64>,
}

impl PidController {
    pub fn new(kp: f64, ki: f64, kd: f64, integral_limit: Option<f64>) -> Self {
        Self { kp, ki, kd, integral: 0.0, prev_err: 0.0, has_prev: false, integral_limit }
    }

    pub fn reset(&mut self) {
        self.integral = 0.0;
        self.prev_err = 0.0;
        self.has_prev = false;
    }

    pub fn step(&mut self, setpoint: f64, measured: f64, dt: f64) -> MathResult<f64> {
        if dt <= 0.0 {
            return Err(MathError::new("PID dt must be positive"));
        }
        let err = setpoint - measured;
        self.integral += err * dt;
        if let Some(lim) = self.integral_limit {
            self.integral = self.integral.clamp(-lim, lim);
        }
        let deriv = if self.has_prev { (err - self.prev_err) / dt } else { 0.0 };
        self.prev_err = err;
        self.has_prev = true;
        Ok(self.kp * err + self.ki * self.integral + self.kd * deriv)
    }
}

/// Scalar discrete-time Kalman filter.
#[derive(Debug, Clone)]
pub struct Kalman1D {
    pub x: f64, // state estimate
    pub p: f64, // estimate variance
    pub q: f64, // process noise variance
    pub r: f64, // measurement noise variance
}

impl Kalman1D {
    pub fn new(x0: f64, p0: f64, q: f64, r: f64) -> Self {
        Self { x: x0, p: p0, q, r }
    }

    pub fn predict(&mut self, u: f64) {
        self.x += u;
        self.p += self.q;
    }

    pub fn update(&mut self, measurement: f64) -> f64 {
        let k = self.p / (self.p + self.r);
        self.x += k * (measurement - self.x);
        self.p *= 1.0 - k;
        self.x
    }
}

// ─────────────────────────── Signal Processing ───────────────────────────

/// Iterative radix-2 Cooley-Tukey FFT (requires power-of-two length).
pub fn fft(input: &[Complex]) -> MathResult<Vec<Complex>> {
    fft_impl(input, false)
}

/// Inverse radix-2 FFT.
pub fn ifft(input: &[Complex]) -> MathResult<Vec<Complex>> {
    fft_impl(input, true)
}

fn fft_impl(input: &[Complex], inverse: bool) -> MathResult<Vec<Complex>> {
    let n = input.len();
    if n == 0 || !n.is_power_of_two() {
        return Err(MathError::new("FFT length must be a positive power of two"));
    }
    let mut a = input.to_vec();
    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= n {
        let ang = sign * 2.0 * PI / len as f64;
        let wlen = Complex::new(ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let mut w = Complex::ONE;
            for k in 0..(len / 2) {
                let u = a[i + k];
                let v = a[i + k + len / 2] * w;
                a[i + k] = u + v;
                a[i + k + len / 2] = u - v;
                w = w * wlen;
            }
        }
        len <<= 1;
    }
    if inverse {
        let inv_n = 1.0 / n as f64;
        for c in &mut a {
            c.re *= inv_n;
            c.im *= inv_n;
        }
    }
    Ok(a)
}

pub fn power_spectrum(signal: &[f64]) -> MathResult<Vec<f64>> {
    let cx: Vec<Complex> = signal.iter().map(|&x| Complex::new(x, 0.0)).collect();
    Ok(fft(&cx)?.into_iter().map(|c| c.norm_sq()).collect())
}

pub fn hamming_window(n: usize) -> Vec<f64> {
    if n <= 1 {
        return vec![1.0; n];
    }
    (0..n)
        .map(|i| 0.54 - 0.46 * (2.0 * PI * i as f64 / (n - 1) as f64).cos())
        .collect()
}

pub fn convolve_1d(signal: &[f64], kernel: &[f64]) -> Vec<f64> {
    if signal.is_empty() || kernel.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0.0; signal.len() + kernel.len() - 1];
    for (i, &s) in signal.iter().enumerate() {
        for (j, &k) in kernel.iter().enumerate() {
            out[i + j] += s * k;
        }
    }
    out
}

// ────────────────────────── Cryptographic Math ───────────────────────────

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Pure-Rust FIPS 180-4 SHA-256 digest.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    let d = sha256(data);
    let mut s = String::with_capacity(64);
    for byte in d {
        s.push_str(&format!("{:02x}", byte));
    }
    s
}

/// RFC 2104 HMAC-SHA256.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let hk = sha256(key);
        k[..32].copy_from_slice(&hk);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = Vec::with_capacity(64 + msg.len());
    let mut opad = Vec::with_capacity(96);
    for &b in &k {
        ipad.push(b ^ 0x36);
        opad.push(b ^ 0x5c);
    }
    ipad.extend_from_slice(msg);
    let inner = sha256(&ipad);
    opad.extend_from_slice(&inner);
    sha256(&opad)
}

/// Diffie-Hellman public value g^secret mod p.
pub fn dh_public(g: u64, secret: u64, p: u64) -> MathResult<u64> {
    if !is_prime(p) {
        return Err(MathError::new("Diffie-Hellman modulus p must be prime"));
    }
    Ok(mod_pow(g, secret, p))
}

pub fn dh_shared(peer_pub: u64, secret: u64, p: u64) -> u64 {
    mod_pow(peer_pub, secret, p)
}

/// Educational textbook RSA parameters over u64 (NOT for production security).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RsaKey64 {
    pub n: u64,
    pub e: u64,
    pub d: u64,
}

pub fn rsa_keygen_u64(p: u64, q: u64, e_pref: u64) -> MathResult<RsaKey64> {
    if p == q || !is_prime(p) || !is_prime(q) {
        return Err(MathError::new("RSA requires two distinct primes p and q"));
    }
    let n = p.checked_mul(q).ok_or_else(|| MathError::new("p*q overflow u64"))?;
    let phi = (p - 1) as i128 * (q - 1) as i128;
    let e = if egcd(e_pref as i128, phi).0 == 1 && e_pref > 1 && (e_pref as i128) < phi {
        e_pref
    } else {
        let mut cand = 3u64;
        while cand < phi as u64 && egcd(cand as i128, phi).0 != 1 {
            cand += 2;
        }
        cand
    };
    let d = mod_inv(e as i128, phi)? as u64;
    Ok(RsaKey64 { n, e, d })
}

pub fn rsa_transform(msg: u64, exp: u64, n: u64) -> MathResult<u64> {
    if msg >= n {
        return Err(MathError::new("message must be smaller than modulus n"));
    }
    Ok(mod_pow(msg, exp, n))
}
