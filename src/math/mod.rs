//! ALEPH Phase 1 — Modular Pure-Rust Mathematics Engine (zero external deps).
//! Every submodule implements real numerical, symbolic, algebraic, geometric,
//! probabilistic, discrete, or applied computations with thorough unit tests.

pub mod foundational;
pub mod algebra;
pub mod geometry;
pub mod calculus;
pub mod prob_stats;
pub mod discrete_adv;
pub mod applied;

use std::fmt;

/// Unified error type for mathematical computations.
#[derive(Debug, Clone, PartialEq)]
pub struct MathError(pub String);

impl MathError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MathError: {}", self.0)
    }
}

impl std::error::Error for MathError {}

pub type MathResult<T> = Result<T, MathError>;

/// Summary of implemented mathematical domains (used by `aleph info` / `aleph audit`).
pub fn engine_domains() -> &'static [(&'static str, &'static str)] {
    &[
        ("foundational", "Exact Rational, Complex, Ratios/Pct, Miller-Rabin (u64 det.), Pollard-Rho Factor, egcd, mod_inv, CRT, Totient, Fib"),
        ("algebra", "Matrix (LU det/inv/solve/rank, Jacobi eig), Poly1 (add/mul/div/gcd/deriv/integ/quadratic_roots), Fp, Group axioms, N-D Tensor"),
        ("geometry", "Vec2/3, Shoelace, ConvexHull, RaySphere, Perspective4x4, Poincare Hyperbolic, Spherical, Curvature/Torsion, Simplicial Euler/Betti0"),
        ("calculus", "Symbolic d/dx + simplify, Taylor Series, Adaptive Simpson, Gauss-Legendre 5-pt, Grad/Div/Curl/Laplacian, RK4 ODE, 1D Heat PDE, Newton, Contour Integral"),
        ("prob_stats", "Mean/Var/Std/Median/Pearson, erf, Normal PDF/CDF, ln_gamma, Poisson/Binomial PMF, Discrete Bayes, Beta-Binomial, OLS R^2, Shannon/KL bits"),
        ("discrete_adv", "Factorial/nCr/nPr/Catalan/Stirling2/Partitions, Sets/Category axioms, Graph (BFS/DFS/Dijkstra/Bellman-Ford/Kruskal/Topo/Tarjan/Bipartite), Golden/GD/Adam/Simplex LP, 2x2 Nash, Logistic Lyapunov/Mandelbrot/Lorenz"),
        ("applied", "Relativity/IdealGas/Harmonic, 2-link FK/IK, PID & 1D Kalman Filter, Radix-2 FFT/IFFT/PowerSpec/Hamming/Conv1D, FIPS 180-4 SHA-256, HMAC-SHA256, DH & textbook u64 RSA"),
    ]
}
