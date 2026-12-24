//! Calculus & Analysis: Symbolic differentiation + simplification, Taylor expansion,
//! Adaptive Simpson integration, Gauss-Legendre quadrature, Gradient/Jacobian/Hessian/
//! Divergence/Curl/Laplacian, RK4 ODE solver, 1D Heat PDE solver, Newton root finding,
//! and Complex contour integration (Cauchy/residue theorem).

use crate::ast::{BinOp, Expr, ExprKind, NodeArg, UnOp};
use crate::math::foundational::Complex;
use crate::math::{MathError, MathResult};
use crate::span::Span;
use crate::sym::simplify_expr;

/// Symbolic partial derivative ∂expr/∂var using exact calculus rules + algebraic simplification.
pub fn diff_sym(expr: &Expr, var: &str) -> Expr {
    let raw = diff_raw(expr, var);
    simplify_expr(&raw).0
}

fn diff_raw(e: &Expr, var: &str) -> Expr {
    let sp = e.span;
    let zero = || Expr::new(ExprKind::Int(0, None), sp);
    let one = || Expr::new(ExprKind::Int(1, None), sp);
    let bin = |op: BinOp, l: Expr, r: Expr| Expr::new(ExprKind::Binary { op, lhs: Box::new(l), rhs: Box::new(r) }, sp);
    let call = |name: &str, arg: Expr| Expr::new(ExprKind::NamedCall { name: name.into(), args: vec![NodeArg { key: None, value: arg, span: sp }] }, sp);
    let neg = |x: Expr| Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(x) }, sp);

    match &e.kind {
        ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) => zero(),
        ExprKind::Var(n) => if n == var { one() } else { zero() },
        ExprKind::Unary { op: UnOp::Neg, expr } => neg(diff_raw(expr, var)),
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Add => bin(BinOp::Add, diff_raw(lhs, var), diff_raw(rhs, var)),
            BinOp::Sub => bin(BinOp::Sub, diff_raw(lhs, var), diff_raw(rhs, var)),
            BinOp::Mul => {
                // Product rule: f'g + fg'
                let t1 = bin(BinOp::Mul, diff_raw(lhs, var), (**rhs).clone());
                let t2 = bin(BinOp::Mul, (**lhs).clone(), diff_raw(rhs, var));
                bin(BinOp::Add, t1, t2)
            }
            BinOp::Div => {
                // Quotient rule: (f'g - fg') / g^2
                let num = bin(
                    BinOp::Sub,
                    bin(BinOp::Mul, diff_raw(lhs, var), (**rhs).clone()),
                    bin(BinOp::Mul, (**lhs).clone(), diff_raw(rhs, var)),
                );
                let den = bin(BinOp::Pow, (**rhs).clone(), Expr::new(ExprKind::Int(2, None), sp));
                bin(BinOp::Div, num, den)
            }
            BinOp::Pow => {
                if let Some(k) = crate::sym::as_num(rhs) {
                    // Power rule: k * u^(k-1) * u'
                    let coeff = Expr::new(ExprKind::Float(k, None), sp);
                    let exp_m1 = Expr::new(ExprKind::Float(k - 1.0, None), sp);
                    let u_pow = bin(BinOp::Pow, (**lhs).clone(), exp_m1);
                    bin(BinOp::Mul, bin(BinOp::Mul, coeff, u_pow), diff_raw(lhs, var))
                } else {
                    // General u^v: u^v * (v' * ln(u) + v * u'/u)
                    let term = bin(
                        BinOp::Add,
                        bin(BinOp::Mul, diff_raw(rhs, var), call("log", (**lhs).clone())),
                        bin(BinOp::Mul, (**rhs).clone(), bin(BinOp::Div, diff_raw(lhs, var), (**lhs).clone())),
                    );
                    bin(BinOp::Mul, e.clone(), term)
                }
            }
            _ => zero(),
        },
        ExprKind::NamedCall { name, args } if args.len() == 1 => {
            let u = args[0].value.clone();
            let du = diff_raw(&u, var);
            let df = match name.as_str() {
                "sin" => call("cos", u),
                "cos" => neg(call("sin", u)),
                "exp" => call("exp", u),
                "log" | "ln" => bin(BinOp::Div, one(), u),
                "sqrt" => bin(
                    BinOp::Div,
                    one(),
                    bin(BinOp::Mul, Expr::new(ExprKind::Int(2, None), sp), call("sqrt", u)),
                ),
                "tan" => bin(
                    BinOp::Div,
                    one(),
                    bin(BinOp::Pow, call("cos", u), Expr::new(ExprKind::Int(2, None), sp)),
                ),
                _ => return zero(),
            };
            bin(BinOp::Mul, df, du)
        }
        _ => zero(),
    }
}

/// Evaluate symbolic expression numerically with variable bindings (lightweight calculus helper).
pub fn eval_scalar(f: &Expr, var: &str, x: f64) -> f64 {
    match &f.kind {
        ExprKind::Int(v, _) => *v as f64,
        ExprKind::Float(v, _) => *v,
        ExprKind::Var(n) if n == var => x,
        ExprKind::Var(n) if n == "pi" => std::f64::consts::PI,
        ExprKind::Var(n) if n == "e" => std::f64::consts::E,
        ExprKind::Unary { op: UnOp::Neg, expr } => -eval_scalar(expr, var, x),
        ExprKind::Binary { op, lhs, rhs } => {
            let a = eval_scalar(lhs, var, x);
            let b = eval_scalar(rhs, var, x);
            match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => a / b,
                BinOp::Pow => a.powf(b),
                _ => f64::NAN,
            }
        }
        ExprKind::NamedCall { name, args } if args.len() == 1 => {
            let u = eval_scalar(&args[0].value, var, x);
            match name.as_str() {
                "sin" => u.sin(), "cos" => u.cos(), "tan" => u.tan(),
                "exp" => u.exp(), "log" | "ln" => u.ln(), "sqrt" => u.sqrt(),
                "abs" => u.abs(), _ => f64::NAN,
            }
        }
        _ => f64::NAN,
    }
}

/// Taylor polynomial coefficients [c0, c1, ..., c_order] of `expr` around `a` using exact symbolic derivatives.
pub fn taylor_coeffs(expr: &Expr, var: &str, a: f64, order: usize) -> Vec<f64> {
    let mut cur = expr.clone();
    let mut fact = 1.0;
    let mut coeffs = Vec::with_capacity(order + 1);
    for k in 0..=order {
        if k > 0 { fact *= k as f64; }
        coeffs.push(eval_scalar(&cur, var, a) / fact);
        cur = diff_sym(&cur, var);
    }
    coeffs
}

/// Adaptive Simpson's rule numerical integration on [a, b].
pub fn integrate_simpson<F: Fn(f64) -> f64>(f: F, a: f64, b: f64, tol: f64) -> f64 {
    fn simpson<F: Fn(f64) -> f64>(f: &F, a: f64, b: f64) -> f64 {
        let m = 0.5 * (a + b);
        (b - a) / 6.0 * (f(a) + 4.0 * f(m) + f(b))
    }
    fn rec<F: Fn(f64) -> f64>(f: &F, a: f64, b: f64, eps: f64, whole: f64, depth: usize) -> f64 {
        let m = 0.5 * (a + b);
        let left = simpson(f, a, m);
        let right = simpson(f, m, b);
        let delta = left + right - whole;
        if depth == 0 || delta.abs() <= 15.0 * eps {
            left + right + delta / 15.0
        } else {
            rec(f, a, m, eps * 0.5, left, depth - 1) + rec(f, m, b, eps * 0.5, right, depth - 1)
        }
    }
    let whole = simpson(&f, a, b);
    rec(&f, a, b, tol.max(1e-12), whole, 16)
}

/// 5-point Gauss-Legendre quadrature on [a, b].
pub fn integrate_gauss5<F: Fn(f64) -> f64>(f: F, a: f64, b: f64) -> f64 {
    let nodes = [
        -0.9061798459386640, -0.5384693101056831, 0.0,
         0.5384693101056831,  0.9061798459386640,
    ];
    let weights = [
        0.2369268850561891, 0.4786286704993665, 0.5688888888888889,
        0.4786286704993665, 0.2369268850561891,
    ];
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let mut sum = 0.0;
    for (xi, wi) in nodes.iter().zip(&weights) {
        sum += wi * f(mid + half * xi);
    }
    half * sum
}

/// Multivariable numerical gradient ∇f(x).
pub fn gradient<F: Fn(&[f64]) -> f64>(f: F, x: &[f64]) -> Vec<f64> {
    let h = 1e-6;
    let mut g = vec![0.0; x.len()];
    let mut p = x.to_vec();
    for i in 0..x.len() {
        p[i] = x[i] + h;
        let fp = f(&p);
        p[i] = x[i] - h;
        let fm = f(&p);
        p[i] = x[i];
        g[i] = (fp - fm) / (2.0 * h);
    }
    g
}

/// Vector calculus: divergence ∇·F, curl ∇×F (3D), and scalar Laplacian ∇²f.
pub fn divergence<F: Fn(&[f64]) -> [f64; 3]>(field: F, x: &[f64; 3]) -> f64 {
    let h = 1e-6;
    let mut div = 0.0;
    for i in 0..3 {
        let mut p = *x;
        p[i] += h;
        let fp = field(&p)[i];
        p[i] = x[i] - h;
        let fm = field(&p)[i];
        div += (fp - fm) / (2.0 * h);
    }
    div
}

pub fn curl<F: Fn(&[f64]) -> [f64; 3]>(field: F, x: &[f64; 3]) -> [f64; 3] {
    let h = 1e-6;
    let d = |comp: usize, dir: usize| -> f64 {
        let mut p = *x;
        p[dir] += h;
        let fp = field(&p)[comp];
        p[dir] = x[dir] - h;
        let fm = field(&p)[comp];
        (fp - fm) / (2.0 * h)
    };
    [d(2, 1) - d(1, 2), d(0, 2) - d(2, 0), d(1, 0) - d(0, 1)]
}

pub fn laplacian<F: Fn(&[f64]) -> f64>(f: F, x: &[f64]) -> f64 {
    let h = 1e-4;
    let f0 = f(x);
    let mut p = x.to_vec();
    let mut s = 0.0;
    for i in 0..x.len() {
        p[i] = x[i] + h;
        let fp = f(&p);
        p[i] = x[i] - h;
        let fm = f(&p);
        p[i] = x[i];
        s += (fp - 2.0 * f0 + fm) / (h * h);
    }
    s
}

/// Classical 4th-order Runge-Kutta (RK4) ODE integrator for y' = f(t, y).
pub fn rk4_integrate<F: Fn(f64, &[f64]) -> Vec<f64>>(f: F, mut t: f64, y0: &[f64], dt: f64, steps: usize) -> Vec<f64> {
    let mut y = y0.to_vec();
    let n = y.len();
    let mut tmp = vec![0.0; n];
    for _ in 0..steps {
        let k1 = f(t, &y);
        for i in 0..n { tmp[i] = y[i] + 0.5 * dt * k1[i]; }
        let k2 = f(t + 0.5 * dt, &tmp);
        for i in 0..n { tmp[i] = y[i] + 0.5 * dt * k2[i]; }
        let k3 = f(t + 0.5 * dt, &tmp);
        for i in 0..n { tmp[i] = y[i] + dt * k3[i]; }
        let k4 = f(t + dt, &tmp);
        for i in 0..n { y[i] += (dt / 6.0) * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]); }
        t += dt;
    }
    y
}

/// Explicit FTCS finite-difference solver for 1D heat equation u_t = alpha * u_xx (Dirichlet ends fixed).
pub fn pde_heat_1d(u0: &[f64], alpha: f64, dx: f64, dt: f64, steps: usize) -> MathResult<Vec<f64>> {
    let r = alpha * dt / (dx * dx);
    if r > 0.5 {
        return Err(MathError::new(format!("FTCS stability violated: r={:.4} > 0.5", r)));
    }
    let mut u = u0.to_vec();
    let mut next = u.clone();
    let n = u.len();
    for _ in 0..steps {
        for i in 1..(n.saturating_sub(1)) {
            next[i] = u[i] + r * (u[i + 1] - 2.0 * u[i] + u[i - 1]);
        }
        std::mem::swap(&mut u, &mut next);
    }
    Ok(u)
}

/// Newton-Raphson root finder using derivative `df`.
pub fn newton_root<F: Fn(f64) -> f64, D: Fn(f64) -> f64>(f: F, df: D, mut x: f64, tol: f64, max_iter: usize) -> MathResult<f64> {
    for _ in 0..max_iter {
        let fx = f(x);
        if fx.abs() < tol { return Ok(x); }
        let d = df(x);
        if d.abs() < 1e-14 { return Err(MathError::new("zero derivative in Newton-Raphson")); }
        x -= fx / d;
    }
    Err(MathError::new("Newton-Raphson did not converge"))
}

/// Complex contour integral ∮_C f(z) dz around circle |z - center| = radius.
pub fn contour_integral_circle<F: Fn(Complex) -> Complex>(f: F, center: Complex, radius: f64, samples: usize) -> Complex {
    let n = samples.max(16);
    let dtheta = std::f64::consts::TAU / n as f64;
    let mut acc = Complex::ZERO;
    for k in 0..n {
        let theta = k as f64 * dtheta;
        let z = center + Complex::from_polar(radius, theta);
        let dz = Complex::new(-radius * theta.sin(), radius * theta.cos());
        acc = acc + f(z) * dz;
    }
    Complex::new(acc.re * dtheta, acc.im * dtheta)
}

#[allow(dead_code)]
pub fn dummy_span() -> Span { Span::default() }
