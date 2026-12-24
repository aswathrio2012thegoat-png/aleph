//! Probability, Statistics, Bayesian Inference, Regression, and Information Theory.

use crate::math::{MathError, MathResult};

pub fn mean(xs: &[f64]) -> MathResult<f64> {
    if xs.is_empty() { return Err(MathError::new("mean of empty slice")); }
    Ok(xs.iter().sum::<f64>() / xs.len() as f64)
}

pub fn variance(xs: &[f64], sample: bool) -> MathResult<f64> {
    let n = xs.len();
    if n == 0 || (sample && n < 2) { return Err(MathError::new("insufficient samples for variance")); }
    let m = mean(xs)?;
    let denom = if sample { (n - 1) as f64 } else { n as f64 };
    Ok(xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / denom)
}

pub fn std_dev(xs: &[f64], sample: bool) -> MathResult<f64> {
    Ok(variance(xs, sample)?.sqrt())
}

pub fn median(xs: &[f64]) -> MathResult<f64> {
    if xs.is_empty() { return Err(MathError::new("median of empty slice")); }
    let mut s = xs.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = s.len() / 2;
    Ok(if s.len() % 2 == 1 { s[m] } else { 0.5 * (s[m - 1] + s[m]) })
}

pub fn pearson_corr(xs: &[f64], ys: &[f64]) -> MathResult<f64> {
    if xs.len() != ys.len() || xs.len() < 2 {
        return Err(MathError::new("pearson requires equal slices of len >= 2"));
    }
    let mx = mean(xs)?;
    let my = mean(ys)?;
    let mut num = 0.0;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        let dx = x - mx;
        let dy = y - my;
        num += dx * dy;
        dx2 += dx * dx;
        dy2 += dy * dy;
    }
    let denom = (dx2 * dy2).sqrt();
    if denom < 1e-15 { return Ok(0.0); }
    Ok(num / denom)
}

/// Error function erf(x) via Abramowitz & Stegun 7.1.26 (max error < 1.5e-7).
pub fn erf(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-ax * ax).exp();
    sign * y
}

pub fn normal_pdf(x: f64, mu: f64, sigma: f64) -> MathResult<f64> {
    if sigma <= 0.0 { return Err(MathError::new("sigma must be positive")); }
    let z = (x - mu) / sigma;
    Ok((-0.5 * z * z).exp() / (sigma * (std::f64::consts::TAU).sqrt()))
}

pub fn normal_cdf(x: f64, mu: f64, sigma: f64) -> MathResult<f64> {
    if sigma <= 0.0 { return Err(MathError::new("sigma must be positive")); }
    Ok(0.5 * (1.0 + erf((x - mu) / (sigma * std::f64::consts::SQRT_2))))
}

/// Lanczos approximation for ln(Γ(x)).
pub fn ln_gamma(z: f64) -> f64 {
    let p: [f64; 9] = [
        0.99999999999980993, 676.5203681218851, -1259.1392167224028,
        771.32342877765313, -176.61502916214059, 12.507343278686905,
        -0.13857109526572012, 9.9843695780195716e-6, 1.5056327351493116e-7,
    ];
    if z < 0.5 {
        std::f64::consts::PI.ln() - (std::f64::consts::PI * z).sin().ln() - ln_gamma(1.0 - z)
    } else {
        let z = z - 1.0;
        let mut x = p[0];
        for i in 1..9 { x += p[i] / (z + i as f64); }
        let t = z + 7.5;
        0.5 * std::f64::consts::TAU.ln() + (z + 0.5) * t.ln() - t + x.ln()
    }
}

pub fn poisson_pmf(k: u64, lambda: f64) -> MathResult<f64> {
    if lambda < 0.0 { return Err(MathError::new("lambda must be non-negative")); }
    Ok((k as f64 * lambda.ln() - lambda - ln_gamma(k as f64 + 1.0)).exp())
}

pub fn binomial_pmf(k: u64, n: u64, p: f64) -> MathResult<f64> {
    if k > n || !(0.0..=1.0).contains(&p) {
        return Err(MathError::new("invalid binomial parameters"));
    }
    let ln_c = ln_gamma(n as f64 + 1.0) - ln_gamma(k as f64 + 1.0) - ln_gamma((n - k) as f64 + 1.0);
    if p == 0.0 { return Ok(if k == 0 { 1.0 } else { 0.0 }); }
    if p == 1.0 { return Ok(if k == n { 1.0 } else { 0.0 }); }
    Ok((ln_c + k as f64 * p.ln() + (n - k) as f64 * (1.0 - p).ln()).exp())
}

/// Discrete Bayesian posterior update: P(H_i | E) ∝ P(E | H_i) * P(H_i).
pub fn bayes_discrete(priors: &[f64], likelihoods: &[f64]) -> MathResult<Vec<f64>> {
    if priors.len() != likelihoods.len() || priors.is_empty() {
        return Err(MathError::new("priors and likelihoods must have equal non-zero length"));
    }
    let unnorm: Vec<f64> = priors.iter().zip(likelihoods).map(|(p, l)| p * l).collect();
    let z: f64 = unnorm.iter().sum();
    if z <= 0.0 { return Err(MathError::new("evidence probability is zero")); }
    Ok(unnorm.into_iter().map(|v| v / z).collect())
}

/// Conjugate Beta-Binomial posterior update returning (alpha', beta', posterior_mean).
pub fn beta_binomial_update(alpha: f64, beta: f64, successes: u64, trials: u64) -> MathResult<(f64, f64, f64)> {
    if successes > trials || alpha <= 0.0 || beta <= 0.0 {
        return Err(MathError::new("invalid beta-binomial parameters"));
    }
    let a = alpha + successes as f64;
    let b = beta + (trials - successes) as f64;
    Ok((a, b, a / (a + b)))
}

/// Ordinary least squares linear regression: returns (slope, intercept, r_squared).
pub fn ols_linear(xs: &[f64], ys: &[f64]) -> MathResult<(f64, f64, f64)> {
    if xs.len() != ys.len() || xs.len() < 2 {
        return Err(MathError::new("OLS requires equal slices of len >= 2"));
    }
    let mx = mean(xs)?;
    let my = mean(ys)?;
    let mut sxy = 0.0;
    let mut sxx = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
    }
    if sxx < 1e-15 { return Err(MathError::new("zero variance in x")); }
    let slope = sxy / sxx;
    let intercept = my - slope * mx;
    let ss_tot: f64 = ys.iter().map(|y| (y - my).powi(2)).sum();
    let ss_res: f64 = xs.iter().zip(ys).map(|(x, y)| (y - (slope * x + intercept)).powi(2)).sum();
    let r2 = if ss_tot < 1e-15 { 1.0 } else { 1.0 - ss_res / ss_tot };
    Ok((slope, intercept, r2))
}

/// Shannon entropy H(P) in bits (log2).
pub fn shannon_entropy_bits(probs: &[f64]) -> MathResult<f64> {
    let mut h = 0.0;
    for &p in probs {
        if p < 0.0 { return Err(MathError::new("negative probability")); }
        if p > 0.0 { h -= p * p.log2(); }
    }
    Ok(h)
}

/// Kullback-Leibler divergence D_KL(P || Q) in bits.
pub fn kl_divergence_bits(p: &[f64], q: &[f64]) -> MathResult<f64> {
    if p.len() != q.len() { return Err(MathError::new("distribution length mismatch")); }
    let mut d = 0.0;
    for (&pi, &qi) in p.iter().zip(q) {
        if pi > 0.0 {
            if qi <= 0.0 { return Err(MathError::new("KL undefined: q=0 where p>0")); }
            d += pi * (pi / qi).log2();
        }
    }
    Ok(d)
}
