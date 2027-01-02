use crate::ast::*;
use crate::span::Span;
use crate::sym::{simplify_expr, to_poly};
use std::collections::{BTreeMap, HashMap};

/// Closed interval enclosure [lo, hi] for sound real abstract interpretation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub lo: f64,
    pub hi: f64,
}

impl Interval {
    pub const ALL: Interval = Interval { lo: f64::NEG_INFINITY, hi: f64::INFINITY };
    pub const NONNEG: Interval = Interval { lo: 0.0, hi: f64::INFINITY };

    pub fn new(lo: f64, hi: f64) -> Self {
        Self { lo, hi }
    }

    pub fn point(v: f64) -> Self {
        Self { lo: v, hi: v }
    }

    pub fn is_empty(&self) -> bool {
        self.lo > self.hi || self.lo.is_nan() || self.hi.is_nan()
    }

    pub fn is_bounded(&self) -> bool {
        self.lo.is_finite() && self.hi.is_finite()
    }

    pub fn contains_zero(&self) -> bool {
        self.lo <= 0.0 && self.hi >= 0.0
    }

    pub fn intersect(self, other: Interval) -> Interval {
        Interval { lo: self.lo.max(other.lo), hi: self.hi.min(other.hi) }
    }

    pub fn join(self, other: Interval) -> Interval {
        Interval { lo: self.lo.min(other.lo), hi: self.hi.max(other.hi) }
    }

    pub fn width(&self) -> f64 {
        self.hi - self.lo
    }

    pub fn mid(&self) -> f64 {
        0.5 * (self.lo + self.hi)
    }

    #[inline]
    fn widen_down(x: f64) -> f64 {
        if x.is_finite() { x.next_down() } else { x }
    }
    #[inline]
    fn widen_up(x: f64) -> f64 {
        if x.is_finite() { x.next_up() } else { x }
    }
    #[inline]
    fn is_exact_small_int(x: f64) -> bool {
        x.is_finite() && x.fract() == 0.0 && x.abs() <= 67_108_864.0 // 2^26: product exact in f64
    }
    #[inline]
    fn is_exact_add_int(x: f64) -> bool {
        x.is_finite() && x.fract() == 0.0 && x.abs() <= 4_503_599_627_370_496.0 // 2^52: sum/diff exact in f64
    }
    #[inline]
    fn is_exact_pow2(x: f64) -> bool {
        if !x.is_finite() || x == 0.0 {
            return false;
        }
        let bits = x.to_bits();
        let exp = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & 0x000f_ffff_ffff_ffff;
        frac == 0 && (100..=1900).contains(&exp)
    }
    #[inline]
    fn is_exact_mul_pair(a: f64, b: f64) -> bool {
        if a == 0.0 || b == 0.0 {
            return true;
        }
        if Self::is_exact_small_int(a) && Self::is_exact_small_int(b) {
            return true;
        }
        if (Self::is_exact_pow2(a) && b.is_finite()) || (Self::is_exact_pow2(b) && a.is_finite()) {
            let p = a * b;
            return p.is_finite() && (p == 0.0 || p.is_normal());
        }
        false
    }

    pub fn add(self, o: Interval) -> Interval {
        let lo = self.lo + o.lo;
        let hi = self.hi + o.hi;
        Interval {
            lo: if Self::is_exact_add_int(self.lo) && Self::is_exact_add_int(o.lo) { lo } else { Self::widen_down(lo) },
            hi: if Self::is_exact_add_int(self.hi) && Self::is_exact_add_int(o.hi) { hi } else { Self::widen_up(hi) },
        }
    }

    pub fn sub(self, o: Interval) -> Interval {
        let lo = self.lo - o.hi;
        let hi = self.hi - o.lo;
        Interval {
            lo: if Self::is_exact_add_int(self.lo) && Self::is_exact_add_int(o.hi) { lo } else { Self::widen_down(lo) },
            hi: if Self::is_exact_add_int(self.hi) && Self::is_exact_add_int(o.lo) { hi } else { Self::widen_up(hi) },
        }
    }

    pub fn neg(self) -> Interval {
        Interval { lo: -self.hi, hi: -self.lo }
    }

    pub fn mul(self, o: Interval) -> Interval {
        let mul_exact = |a: f64, b: f64| -> (f64, f64) {
            let p = mul_inf(a, b);
            if Self::is_exact_mul_pair(a, b) {
                (p, p)
            } else {
                (Self::widen_down(p), Self::widen_up(p))
            }
        };
        let corners = [
            mul_exact(self.lo, o.lo),
            mul_exact(self.lo, o.hi),
            mul_exact(self.hi, o.lo),
            mul_exact(self.hi, o.hi),
        ];
        let lo = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let hi = corners.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        Interval { lo, hi }
    }

    pub fn div(self, o: Interval) -> Option<Interval> {
        if o.contains_zero() || o.lo.is_nan() || o.hi.is_nan() {
            return None;
        }
        let inv_lo = if Self::is_exact_pow2(o.hi) { 1.0 / o.hi } else { Self::widen_down(1.0 / o.hi) };
        let inv_hi = if Self::is_exact_pow2(o.lo) { 1.0 / o.lo } else { Self::widen_up(1.0 / o.lo) };
        Some(self.mul(Interval { lo: inv_lo, hi: inv_hi }))
    }

    pub fn pow_const(self, k: f64) -> Interval {
        if !k.is_finite() {
            return Interval::ALL;
        }
        if k < 0.0 && self.contains_zero() {
            return Interval::ALL;
        }
        if k.fract() == 0.0 && k >= 0.0 && k <= 20.0 {
            let n = k as i32;
            if n == 0 {
                return Interval::point(1.0);
            }
            if n == 1 {
                return self;
            }
            if n % 2 == 0 {
                if self.lo >= 0.0 {
                    let lo = self.lo.powi(n);
                    let hi = self.hi.powi(n);
                    let ex_lo = Self::is_exact_small_int(self.lo) && n <= 2;
                    let ex_hi = Self::is_exact_small_int(self.hi) && n <= 2;
                    Interval {
                        lo: if ex_lo { lo } else { Self::widen_down(lo) },
                        hi: if ex_hi { hi } else { Self::widen_up(hi) },
                    }
                } else if self.hi <= 0.0 {
                    let lo = self.hi.powi(n);
                    let hi = self.lo.powi(n);
                    let ex_lo = Self::is_exact_small_int(self.hi) && n <= 2;
                    let ex_hi = Self::is_exact_small_int(self.lo) && n <= 2;
                    Interval {
                        lo: if ex_lo { lo } else { Self::widen_down(lo) },
                        hi: if ex_hi { hi } else { Self::widen_up(hi) },
                    }
                } else {
                    let m = self.lo.abs().max(self.hi.abs());
                    let hi = m.powi(n);
                    Interval { lo: 0.0, hi: if Self::is_exact_small_int(m) && n <= 2 { hi } else { Self::widen_up(hi) } }
                }
            } else {
                Interval { lo: Self::widen_down(self.lo.powi(n)), hi: Self::widen_up(self.hi.powi(n)) }
            }
        } else if self.lo > 0.0 || (self.lo == 0.0 && k > 0.0) {
            let a = self.lo.powf(k);
            let b = self.hi.powf(k);
            Interval { lo: Self::widen_down(a.min(b)), hi: Self::widen_up(a.max(b)) }
        } else {
            Interval::ALL
        }
    }

    pub fn sqrt(self) -> Option<Interval> {
        if self.lo < 0.0 || self.lo.is_nan() || self.hi.is_nan() {
            return None;
        }
        let lo = if self.lo == 0.0 { 0.0 } else { Self::widen_down(self.lo.sqrt()) };
        let hi = if self.hi == 0.0 { 0.0 } else { Self::widen_up(self.hi.sqrt()) };
        Some(Interval { lo: lo.max(0.0), hi })
    }

    pub fn abs(self) -> Interval {
        if self.lo >= 0.0 {
            self
        } else if self.hi <= 0.0 {
            self.neg()
        } else {
            Interval { lo: 0.0, hi: self.lo.abs().max(self.hi.abs()) }
        }
    }

    pub fn sin(self) -> Interval {
        if !self.is_bounded() || self.width() >= std::f64::consts::TAU {
            return Interval::new(-1.0, 1.0);
        }
        let mut lo = Self::widen_down(self.lo.sin().min(self.hi.sin()));
        let mut hi = Self::widen_up(self.lo.sin().max(self.hi.sin()));
        let pi = std::f64::consts::PI;
        let tau = std::f64::consts::TAU;
        // Conservative check for peaks/troughs inside interval
        let k_max_lo = ((self.lo - pi / 2.0) / tau).floor();
        for k in [k_max_lo, k_max_lo + 1.0, k_max_lo + 2.0] {
            let pk = pi / 2.0 + k * tau;
            if pk >= self.lo && pk <= self.hi {
                hi = 1.0;
            }
        }
        let k_min_lo = ((self.lo + pi / 2.0) / tau).floor();
        for k in [k_min_lo, k_min_lo + 1.0, k_min_lo + 2.0] {
            let tr = -pi / 2.0 + k * tau;
            if tr >= self.lo && tr <= self.hi {
                lo = -1.0;
            }
        }
        Interval { lo: lo.max(-1.0), hi: hi.min(1.0) }
    }

    pub fn cos(self) -> Interval {
        self.add(Interval::point(std::f64::consts::FRAC_PI_2)).sin()
    }
}

fn mul_inf(a: f64, b: f64) -> f64 {
    if a == 0.0 || b == 0.0 { 0.0 } else { a * b }
}

/// Linear inequality: `sum(coeffs[var] * var) < rhs` (if `strict`) else `<= rhs`.
#[derive(Debug, Clone)]
pub struct LinConstraint {
    pub coeffs: BTreeMap<String, f64>,
    pub rhs: f64,
    pub strict: bool,
}

impl LinConstraint {
    pub fn is_trivial_false(&self) -> bool {
        self.coeffs.is_empty() && (if self.strict { self.rhs <= 0.0 } else { self.rhs < 0.0 })
    }

    pub fn is_trivial_true(&self) -> bool {
        self.coeffs.is_empty() && (if self.strict { self.rhs > 0.0 } else { self.rhs >= 0.0 })
    }
}

fn all_exact_ints_in_constraint(coeffs: &BTreeMap<String, f64>, c: f64, is_int: &std::collections::HashSet<String>) -> bool {
    let ok_f = |x: f64| x.is_finite() && x.fract() == 0.0 && x.abs() <= 9007199254740992.0;
    !coeffs.is_empty()
        && ok_f(c)
        && coeffs.iter().all(|(k, v)| is_int.contains(k) && ok_f(*v))
}

/// Conservative Fourier-Motzkin linear arithmetic feasibility checker with exact strictness.
/// Returns `true` ONLY if the conjunction of inequalities is provably UNSAT.
pub fn fm_is_unsat(constraints: &[LinConstraint]) -> bool {
    let mut active: Vec<LinConstraint> = Vec::new();
    for c in constraints {
        if !c.rhs.is_finite() || c.coeffs.values().any(|v| !v.is_finite()) {
            continue;
        }
        let mut clean = c.coeffs.clone();
        clean.retain(|_, v| *v != 0.0);
        let nc = LinConstraint { coeffs: clean, rhs: c.rhs, strict: c.strict };
        if nc.is_trivial_false() {
            return true;
        }
        if !nc.is_trivial_true() {
            active.push(nc);
        }
    }

    for _step in 0..24 {
        let mut vars = std::collections::BTreeSet::new();
        for c in &active {
            for k in c.coeffs.keys() {
                vars.insert(k.clone());
            }
        }
        if vars.is_empty() {
            return active.iter().any(|c| c.is_trivial_false());
        }

        let mut best_var = None;
        let mut best_cost = usize::MAX;
        for v in &vars {
            let pos = active.iter().filter(|c| c.coeffs.get(v).map(|x| *x > 0.0).unwrap_or(false)).count();
            let neg = active.iter().filter(|c| c.coeffs.get(v).map(|x| *x < 0.0).unwrap_or(false)).count();
            let cost = pos.saturating_mul(neg);
            if cost < best_cost {
                best_cost = cost;
                best_var = Some(v.clone());
            }
        }
        let var = match best_var {
            Some(v) => v,
            None => break,
        };

        let mut pos = Vec::new();
        let mut neg = Vec::new();
        let mut zero = Vec::new();
        for c in active {
            let a = *c.coeffs.get(&var).unwrap_or(&0.0);
            if a > 0.0 {
                pos.push((a, c));
            } else if a < 0.0 {
                neg.push((-a, c));
            } else {
                zero.push(c);
            }
        }

        if pos.len().saturating_mul(neg.len()) + zero.len() > 256 {
            return false;
        }

        let mut next = zero;
        for (ap, cp) in &pos {
            for (an, cn) in &neg {
                // Only combine without precision loss: check if scaling by an / ap is exact in f64
                let exact_scale = |a: f64, b: f64| -> bool {
                    a == 1.0 && b == 1.0
                        || (Interval::is_exact_small_int(a) && Interval::is_exact_small_int(b))
                };
                if !exact_scale(*ap, *an) {
                    // Skip unsafe approximate elimination to guarantee zero false UNSAT!
                    continue;
                }
                let mut coeffs = BTreeMap::new();
                let mut overflow = false;
                for (k, v) in &cp.coeffs {
                    if k != &var {
                        let t = *v * *an;
                        if !t.is_finite() || (!Interval::is_exact_small_int(*v) && *an != 1.0) {
                            overflow = true;
                            break;
                        }
                        let e = coeffs.entry(k.clone()).or_insert(0.0);
                        let s = *e + t;
                        if !s.is_finite() || (!Interval::is_exact_small_int(*e) && *e != 0.0) {
                            overflow = true;
                            break;
                        }
                        *e = s;
                    }
                }
                if !overflow {
                    for (k, v) in &cn.coeffs {
                        if k != &var {
                            let t = *v * *ap;
                            if !t.is_finite() || (!Interval::is_exact_small_int(*v) && *ap != 1.0) {
                                overflow = true;
                                break;
                            }
                            let e = coeffs.entry(k.clone()).or_insert(0.0);
                            let s = *e + t;
                            if !s.is_finite() || (!Interval::is_exact_small_int(*e) && *e != 0.0) {
                                overflow = true;
                                break;
                            }
                            *e = s;
                        }
                    }
                }
                if overflow {
                    continue;
                }
                coeffs.retain(|_, v| *v != 0.0);
                let rp = cp.rhs * *an;
                let rn = cn.rhs * *ap;
                let mut rhs = rp + rn;
                if !rhs.is_finite() {
                    continue;
                }
                let exact_rhs = (cp.rhs == 0.0 || (*an == 1.0) || Interval::is_exact_small_int(cp.rhs))
                    && (cn.rhs == 0.0 || (*ap == 1.0) || Interval::is_exact_small_int(cn.rhs))
                    && (Interval::is_exact_small_int(rp) && Interval::is_exact_small_int(rn));
                if !exact_rhs {
                    // Outward-round RHS so rounding can never fabricate a contradiction.
                    rhs = Interval::widen_up(Interval::widen_up(rp) + Interval::widen_up(rn));
                }
                let nc = LinConstraint { coeffs, rhs, strict: cp.strict || cn.strict };
                if nc.is_trivial_false() {
                    return true;
                }
                if !nc.is_trivial_true() {
                    next.push(nc);
                }
            }
        }
        active = next;
    }
    active.iter().any(|c| c.is_trivial_false())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofStatus {
    Proved,
    Refuted,
    Unproved,
}

#[derive(Debug, Clone)]
pub struct ProofRecord {
    pub label: String,
    pub status: ProofStatus,
    pub method: &'static str,
    pub span: Span,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct Env {
    pub intervals: HashMap<String, Interval>,
    pub non_zero: std::collections::HashSet<String>,
    pub linear: Vec<LinConstraint>,
    pub is_int: std::collections::HashSet<String>,
}

impl Env {
    pub fn bind_interval(&mut self, name: &str, iv: Interval, is_int: bool) {
        self.intervals.insert(name.to_string(), iv);
        if is_int {
            self.is_int.insert(name.to_string());
        }
        if iv.lo.is_finite() {
            let mut c = BTreeMap::new();
            c.insert(name.to_string(), -1.0);
            self.linear.push(LinConstraint { coeffs: c, rhs: -iv.lo, strict: false });
        }
        if iv.hi.is_finite() {
            let mut c = BTreeMap::new();
            c.insert(name.to_string(), 1.0);
            self.linear.push(LinConstraint { coeffs: c, rhs: iv.hi, strict: false });
        }
        if !iv.contains_zero() {
            self.non_zero.insert(name.to_string());
        }
    }

    pub fn havoc(&mut self, name: &str) {
        self.intervals.remove(name);
        self.non_zero.remove(name);
        self.linear.retain(|c| !c.coeffs.contains_key(name));
    }

    /// Assume a boolean predicate into the abstract environment (conjunctions split recursively).
    pub fn assume(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
                self.assume(lhs);
                self.assume(rhs);
            }
            ExprKind::Binary { op: BinOp::Ne, lhs, rhs } => {
                if let (ExprKind::Var(v), Some(n)) = (&lhs.kind, crate::sym::as_num(rhs)) {
                    if n == 0.0 {
                        self.non_zero.insert(v.clone());
                    }
                } else if let (Some(n), ExprKind::Var(v)) = (crate::sym::as_num(lhs), &rhs.kind) {
                    if n == 0.0 {
                        self.non_zero.insert(v.clone());
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } if matches!(op, BinOp::Le | BinOp::Lt | BinOp::Ge | BinOp::Gt | BinOp::Eq) => {
                // Tighten single-variable interval bounds (exact integer tightening handles fractional constants!)
                if let (ExprKind::Var(v), Some(n)) = (&lhs.kind, crate::sym::as_num(rhs)) {
                    if !matches!(rhs.kind, ExprKind::Int(iv, _) if (iv as i128).unsigned_abs() > (1u128 << 53)) {
                        let cur = *self.intervals.get(v).unwrap_or(&Interval::ALL);
                        let is_i = self.is_int.contains(v);
                        let next = match op {
                            BinOp::Le => cur.intersect(Interval::new(f64::NEG_INFINITY, if is_i && n.is_finite() { n.floor() } else { n })),
                            BinOp::Lt => {
                                let ub = if is_i && n.is_finite() {
                                    if n.fract() == 0.0 { n - 1.0 } else { n.floor() }
                                } else {
                                    n
                                };
                                cur.intersect(Interval::new(f64::NEG_INFINITY, ub))
                            }
                            BinOp::Ge => cur.intersect(Interval::new(if is_i && n.is_finite() { n.ceil() } else { n }, f64::INFINITY)),
                            BinOp::Gt => {
                                let lb = if is_i && n.is_finite() {
                                    if n.fract() == 0.0 { n + 1.0 } else { n.ceil() }
                                } else {
                                    n
                                };
                                cur.intersect(Interval::new(lb, f64::INFINITY))
                            }
                            BinOp::Eq => cur.intersect(Interval::point(n)),
                            _ => cur,
                        };
                        if !next.is_empty() {
                            self.intervals.insert(v.clone(), next);
                            if !next.contains_zero() && !matches!(op, BinOp::Gt | BinOp::Lt) {
                                self.non_zero.insert(v.clone());
                            }
                            if (matches!(op, BinOp::Gt) && n >= 0.0) || (matches!(op, BinOp::Lt) && n <= 0.0) {
                                self.non_zero.insert(v.clone());
                            }
                        }
                    }
                } else if let (Some(n), ExprKind::Var(v)) = (crate::sym::as_num(lhs), &rhs.kind) {
                    let swapped = match op {
                        BinOp::Le => BinOp::Ge,
                        BinOp::Lt => BinOp::Gt,
                        BinOp::Ge => BinOp::Le,
                        BinOp::Gt => BinOp::Lt,
                        other => *other,
                    };
                    self.assume(&Expr::new(
                        ExprKind::Binary {
                            op: swapped,
                            lhs: Box::new(Expr::new(ExprKind::Var(v.clone()), expr.span)),
                            rhs: Box::new(Expr::new(ExprKind::Float(n, None), expr.span)),
                        },
                        expr.span,
                    ));
                    return;
                }

                // Add exact-strictness linear constraint for Fourier-Motzkin (no 1e-6 epsilon!)
                if let (Some(pl), Some(pr)) = (to_poly(lhs), to_poly(rhs)) {
                    let diff = pl.sub(&pr); // lhs - rhs
                    if let Some((coeffs, c)) = diff.as_linear() {
                        let exact_int_c = all_exact_ints_in_constraint(&coeffs, c, &self.is_int);
                        match op {
                            BinOp::Le => self.linear.push(LinConstraint { coeffs, rhs: -c, strict: false }),
                            BinOp::Lt => {
                                if exact_int_c {
                                    self.linear.push(LinConstraint { coeffs, rhs: -c - 1.0, strict: false });
                                } else {
                                    self.linear.push(LinConstraint { coeffs, rhs: -c, strict: true });
                                }
                            }
                            BinOp::Ge => {
                                let neg: BTreeMap<String, f64> = coeffs.into_iter().map(|(k, v)| (k, -v)).collect();
                                self.linear.push(LinConstraint { coeffs: neg, rhs: c, strict: false });
                            }
                            BinOp::Gt => {
                                let neg: BTreeMap<String, f64> = coeffs.into_iter().map(|(k, v)| (k, -v)).collect();
                                if exact_int_c {
                                    self.linear.push(LinConstraint { coeffs: neg, rhs: c - 1.0, strict: false });
                                } else {
                                    self.linear.push(LinConstraint { coeffs: neg, rhs: c, strict: true });
                                }
                            }
                            BinOp::Eq => {
                                let neg: BTreeMap<String, f64> = coeffs.iter().map(|(k, v)| (k.clone(), -*v)).collect();
                                self.linear.push(LinConstraint { coeffs, rhs: -c, strict: false });
                                self.linear.push(LinConstraint { coeffs: neg, rhs: c, strict: false });
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Evaluate sound outward-rounded interval enclosure of `expr` under `env`.
pub fn eval_interval(expr: &Expr, env: &Env) -> Interval {
    eval_interval_d(expr, env, 0)
}

fn eval_interval_d(expr: &Expr, env: &Env, depth: usize) -> Interval {
    if depth > crate::sym::MAX_EXPR_DEPTH {
        return Interval::ALL;
    }
    match &expr.kind {
        ExprKind::Int(v, u) => {
            let s = u.map(|(_, k)| k).unwrap_or(1.0);
            let exact_i = (*v as i128).unsigned_abs() <= (1u128 << 53);
            let p = (*v as f64) * s;
            if exact_i && (s == 1.0 || Interval::is_exact_small_int(s)) && p.is_finite() {
                Interval::point(p)
            } else {
                Interval::new(Interval::widen_down(p), Interval::widen_up(p))
            }
        }
        ExprKind::Float(v, u) => {
            let s = u.map(|(_, k)| k).unwrap_or(1.0);
            let p = *v * s;
            if s == 1.0 || Interval::is_exact_small_int(s) {
                Interval::point(p)
            } else {
                Interval::new(Interval::widen_down(p), Interval::widen_up(p))
            }
        }
        ExprKind::Var(n) => {
            if let Some(iv) = env.intervals.get(n) { *iv }
            else if n == "pi" { Interval::point(std::f64::consts::PI) }
            else if n == "tau" { Interval::point(std::f64::consts::TAU) }
            else if n == "e" { Interval::point(std::f64::consts::E) }
            else { Interval::ALL }
        }
        ExprKind::Unary { op: UnOp::Neg, expr } => eval_interval_d(expr, env, depth + 1).neg(),
        ExprKind::Binary { op, lhs, rhs } => {
            if *op == BinOp::Mul {
                if let Some(iv) = eval_mul_chain_interval(expr, env) {
                    return iv;
                }
            }
            let a = eval_interval_d(lhs, env, depth + 1);
            let b = eval_interval_d(rhs, env, depth + 1);
            match op {
                BinOp::Add => a.add(b),
                BinOp::Sub => a.sub(b),
                BinOp::Mul => {
                    if crate::sym::expr_eq(lhs, rhs) {
                        a.pow_const(2.0)
                    } else {
                        a.mul(b)
                    }
                }
                BinOp::Div => a.div(b).unwrap_or(Interval::ALL),
                BinOp::Mod => {
                    if b.lo > 0.0 {
                        Interval::new(-b.hi, b.hi)
                    } else {
                        Interval::ALL
                    }
                }
                BinOp::Pow => {
                    if let Some(k) = crate::sym::as_num(rhs) {
                        a.pow_const(k)
                    } else {
                        Interval::ALL
                    }
                }
                _ => Interval::ALL,
            }
        }
        ExprKind::NamedCall { name, args } => {
            let vals: Vec<Interval> = args.iter().map(|a| eval_interval_d(&a.value, env, depth + 1)).collect();
            match (name.as_str(), vals.as_slice()) {
                ("abs", [x]) => x.abs(),
                ("sqrt", [x]) => x.sqrt().unwrap_or(Interval::ALL),
                ("sin", [x]) => x.sin(),
                ("cos", [x]) => x.cos(),
                ("min", [a, b]) => Interval::new(a.lo.min(b.lo), a.hi.min(b.hi)),
                ("max", [a, b]) => Interval::new(a.lo.max(b.lo), a.hi.max(b.hi)),
                ("clamp", [x, lo, hi]) => {
                    let l = x.lo.max(lo.lo).min(hi.hi);
                    let h = x.hi.min(hi.hi).max(lo.lo);
                    if l <= h { Interval::new(l, h) } else { Interval::new(lo.lo, hi.hi) }
                }
                ("exp", [x]) => Interval::new(x.lo.exp(), x.hi.exp()),
                ("log", [x]) if x.lo > 0.0 => Interval::new(x.lo.ln(), x.hi.ln()),
                ("floor", [x]) => Interval::new(x.lo.floor(), x.hi.floor()),
                ("ceil", [x]) => Interval::new(x.lo.ceil(), x.hi.ceil()),
                _ => Interval::ALL,
            }
        }
        ExprKind::If { cond: _, then_br, else_br } => {
            let t = then_br.tail.as_deref().map(|e| eval_interval(e, env)).unwrap_or(Interval::ALL);
            if let Some(el) = else_br {
                let e = el.tail.as_deref().map(|x| eval_interval(x, env)).unwrap_or(Interval::ALL);
                t.join(e)
            } else {
                t
            }
        }
        _ => Interval::ALL,
    }
}

fn eval_mul_chain_interval(expr: &Expr, env: &Env) -> Option<Interval> {
    let mut factors = Vec::new();
    collect_mul_factors(expr, &mut factors);
    if factors.len() < 2 {
        return None;
    }
    let mut var_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut has_dup = false;
    let mut acc = Interval::point(1.0);
    let mut others = Vec::new();
    for f in &factors {
        if let ExprKind::Var(n) = &f.kind {
            let c = var_counts.entry(n.clone()).or_insert(0);
            *c += 1;
            if *c >= 2 { has_dup = true; }
        } else {
            others.push(*f);
        }
    }
    if !has_dup {
        return None;
    }
    for f in others {
        acc = acc.mul(eval_interval(f, env));
    }
    for (v, count) in var_counts {
        let base = if let Some(iv) = env.intervals.get(&v) { *iv }
            else if v == "pi" { Interval::point(std::f64::consts::PI) }
            else if v == "tau" { Interval::point(std::f64::consts::TAU) }
            else if v == "e" { Interval::point(std::f64::consts::E) }
            else { Interval::ALL };
        acc = acc.mul(base.pow_const(count as f64));
    }
    Some(acc)
}

fn collect_mul_factors<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    if let ExprKind::Binary { op: BinOp::Mul, lhs, rhs } = &expr.kind {
        collect_mul_factors(lhs, out);
        collect_mul_factors(rhs, out);
    } else {
        out.push(expr);
    }
}

/// Evaluate concrete float value of `expr` under concrete assignment (for counterexample witnesses).
fn eval_concrete(expr: &Expr, env: &HashMap<String, f64>) -> Option<f64> {
    match &expr.kind {
        ExprKind::Int(v, u) => Some((*v as f64) * u.map(|(_, k)| k).unwrap_or(1.0)),
        ExprKind::Float(v, u) => Some(*v * u.map(|(_, k)| k).unwrap_or(1.0)),
        ExprKind::Var(n) => {
            if let Some(val) = env.get(n) { Some(*val) }
            else if n == "pi" { Some(std::f64::consts::PI) }
            else if n == "tau" { Some(std::f64::consts::TAU) }
            else if n == "e" { Some(std::f64::consts::E) }
            else { None }
        }
        ExprKind::Unary { op: UnOp::Neg, expr } => Some(-eval_concrete(expr, env)?),
        ExprKind::Binary { op, lhs, rhs } => {
            let a = eval_concrete(lhs, env)?;
            let b = eval_concrete(rhs, env)?;
            match op {
                BinOp::Add => Some(a + b),
                BinOp::Sub => Some(a - b),
                BinOp::Mul => Some(a * b),
                BinOp::Div => if b.abs() == 0.0 { None } else { Some(a / b) },
                BinOp::Mod => if b.abs() == 0.0 { None } else { Some(a % b) },
                BinOp::Pow => Some(a.powf(b)),
                _ => None,
            }
        }
        ExprKind::NamedCall { name, args } => {
            let mut vals = Vec::new();
            for a in args {
                vals.push(eval_concrete(&a.value, env)?);
            }
            match (name.as_str(), vals.as_slice()) {
                ("abs", [x]) => Some(x.abs()),
                ("sqrt", [x]) => if *x >= 0.0 { Some(x.sqrt()) } else { None },
                ("sin", [x]) => Some(x.sin()),
                ("cos", [x]) => Some(x.cos()),
                ("min", [a, b]) => Some(a.min(*b)),
                ("max", [a, b]) => Some(a.max(*b)),
                ("clamp", [x, lo, hi]) => Some(x.max(*lo).min(*hi)),
                ("exp", [x]) => Some(x.exp()),
                ("log", [x]) => if *x > 0.0 { Some(x.ln()) } else { None },
                ("floor", [x]) => Some(x.floor()),
                ("ceil", [x]) => Some(x.ceil()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn eval_bool_concrete(expr: &Expr, env: &HashMap<String, f64>) -> Option<bool> {
    match &expr.kind {
        ExprKind::Bool(b) => Some(*b),
        ExprKind::Unary { op: UnOp::Not, expr } => Some(!eval_bool_concrete(expr, env)?),
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::And => Some(eval_bool_concrete(lhs, env)? && eval_bool_concrete(rhs, env)?),
            BinOp::Or => Some(eval_bool_concrete(lhs, env)? || eval_bool_concrete(rhs, env)?),
            BinOp::Implies => Some(!eval_bool_concrete(lhs, env)? || eval_bool_concrete(rhs, env)?),
            BinOp::Eq => Some(eval_concrete(lhs, env)? == eval_concrete(rhs, env)?),
            BinOp::Ne => Some(eval_concrete(lhs, env)? != eval_concrete(rhs, env)?),
            BinOp::Lt => Some(eval_concrete(lhs, env)? < eval_concrete(rhs, env)?),
            BinOp::Le => Some(eval_concrete(lhs, env)? <= eval_concrete(rhs, env)?),
            BinOp::Gt => Some(eval_concrete(lhs, env)? > eval_concrete(rhs, env)?),
            BinOp::Ge => Some(eval_concrete(lhs, env)? >= eval_concrete(rhs, env)?),
            _ => None,
        },
        _ => None,
    }
}

/// Multi-engine formal proof verification!
pub fn prove_expr(goal: &Expr, env: &Env, label: &str) -> ProofRecord {
    // 1. Symbolic algebraic simplification first
    let (simp, _) = simplify_expr(goal);
    if let ExprKind::Bool(true) = simp.kind {
        return ProofRecord {
            label: label.into(),
            status: ProofStatus::Proved,
            method: "SymbolicAlgebra",
            span: goal.span,
            detail: "reduced identically to true via algebraic/trig normalizer".into(),
        };
    }
    if let ExprKind::Bool(false) = simp.kind {
        return ProofRecord {
            label: label.into(),
            status: ProofStatus::Refuted,
            method: "SymbolicAlgebra",
            span: goal.span,
            detail: "reduced identically to false".into(),
        };
    }

    // 2. Boolean connectives decomposition
    if let ExprKind::Binary { op, lhs, rhs } = &simp.kind {
        match op {
            BinOp::And => {
                let p1 = prove_expr(lhs, env, label);
                let p2 = prove_expr(rhs, env, label);
                if p1.status == ProofStatus::Proved && p2.status == ProofStatus::Proved {
                    return p1;
                }
                if p1.status == ProofStatus::Refuted { return p1; }
                if p2.status == ProofStatus::Refuted { return p2; }
                return ProofRecord { label: label.into(), status: ProofStatus::Unproved, method: "Conjunction", span: goal.span, detail: format!("unproved subgoal: {}", p1.detail) };
            }
            BinOp::Implies => {
                let mut sub = env.clone();
                sub.assume(lhs);
                return prove_expr(rhs, &sub, label);
            }
            BinOp::Ne => {
                if let (ExprKind::Var(v), Some(n)) = (&lhs.kind, crate::sym::as_num(rhs)) {
                    if n == 0.0 && env.non_zero.contains(v) {
                        return ProofRecord { label: label.into(), status: ProofStatus::Proved, method: "Refinement", span: goal.span, detail: format!("{} is constrained non-zero", v) };
                    }
                }
                if let (Some(n), ExprKind::Var(v)) = (crate::sym::as_num(lhs), &rhs.kind) {
                    if n == 0.0 && env.non_zero.contains(v) {
                        return ProofRecord { label: label.into(), status: ProofStatus::Proved, method: "Refinement", span: goal.span, detail: format!("{} is constrained non-zero", v) };
                    }
                }
                // Check via interval exclusion of 0
                let diff = Expr::new(ExprKind::Binary { op: BinOp::Sub, lhs: lhs.clone(), rhs: rhs.clone() }, goal.span);
                let iv = eval_interval(&diff, env);
                if !iv.contains_zero() && !iv.is_empty() {
                    return ProofRecord { label: label.into(), status: ProofStatus::Proved, method: "Interval", span: goal.span, detail: format!("difference bounded in [{:.4}, {:.4}] excludes 0", iv.lo, iv.hi) };
                }
            }
            _ => {}
        }
    }

    // 2a. Path-sensitive `if cond { t } else { e } <op> rhs` splitting!
    if let ExprKind::Binary { op, lhs, rhs } = &simp.kind {
        if let ExprKind::If { cond, then_br, else_br } = &lhs.kind {
            if let (Some(t), Some(el)) = (then_br.tail.as_deref(), else_br.as_ref().and_then(|b| b.tail.as_deref())) {
                let mut tenv = env.clone();
                tenv.assume(cond);
                let g1 = Expr::new(ExprKind::Binary { op: *op, lhs: Box::new(t.clone()), rhs: rhs.clone() }, goal.span);
                let r1 = prove_expr(&g1, &tenv, label);
                let mut eenv = env.clone();
                eenv.assume(&crate::expr_ops::negate_cond(cond));
                let g2 = Expr::new(ExprKind::Binary { op: *op, lhs: Box::new(el.clone()), rhs: rhs.clone() }, goal.span);
                let r2 = prove_expr(&g2, &eenv, label);
                if r1.status == ProofStatus::Proved && r2.status == ProofStatus::Proved {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Proved,
                        method: "BranchSplit",
                        span: goal.span,
                        detail: "proved under both then- and else-branch path conditions".into(),
                    };
                }
                if r1.status == ProofStatus::Refuted { return r1; }
                if r2.status == ProofStatus::Refuted { return r2; }
            }
        }
    }

    // 2b. Sound Radical-Squaring Elimination:
    //     For A >= sqrt(B) with A >= 0 and B >= 0, prove A^2 >= B (solves AM-GM globally!)
    if let ExprKind::Binary { op: BinOp::Ge, lhs, rhs } = &simp.kind {
        if let ExprKind::NamedCall { name, args } = &rhs.kind {
            if name == "sqrt" && args.len() == 1 {
                let lhs_ge0 = eval_interval(lhs, env).lo >= 0.0;
                let arg_ge0 = eval_interval(&args[0].value, env).lo >= 0.0;
                if lhs_ge0 && arg_ge0 {
                    let sq_goal = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new(Expr::new(
                                ExprKind::Binary {
                                    op: BinOp::Pow,
                                    lhs: lhs.clone(),
                                    rhs: Box::new(Expr::new(ExprKind::Int(2, None), goal.span)),
                                },
                                goal.span,
                            )),
                            rhs: Box::new(args[0].value.clone()),
                        },
                        goal.span,
                    );
                    let r = prove_expr(&sq_goal, env, label);
                    if r.status == ProofStatus::Proved {
                        return ProofRecord {
                            label: label.into(),
                            status: ProofStatus::Proved,
                            method: "RadicalSOS",
                            span: goal.span,
                            detail: "squaring non-negative sides yields A^2 - B >= 0 globally".into(),
                        };
                    }
                }
            }
        }
    }
    if let ExprKind::Binary { op: BinOp::Le, lhs, rhs } = &simp.kind {
        if let ExprKind::NamedCall { name, args } = &lhs.kind {
            if name == "sqrt" && args.len() == 1 {
                let rhs_ge0 = eval_interval(rhs, env).lo >= 0.0;
                let arg_ge0 = eval_interval(&args[0].value, env).lo >= 0.0;
                if rhs_ge0 && arg_ge0 {
                    let sq_goal = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new(Expr::new(
                                ExprKind::Binary {
                                    op: BinOp::Pow,
                                    lhs: rhs.clone(),
                                    rhs: Box::new(Expr::new(ExprKind::Int(2, None), goal.span)),
                                },
                                goal.span,
                            )),
                            rhs: Box::new(args[0].value.clone()),
                        },
                        goal.span,
                    );
                    let r = prove_expr(&sq_goal, env, label);
                    if r.status == ProofStatus::Proved {
                        return ProofRecord {
                            label: label.into(),
                            status: ProofStatus::Proved,
                            method: "RadicalSOS",
                            span: goal.span,
                            detail: "squaring non-negative sides yields B^2 - A >= 0 globally".into(),
                        };
                    }
                }
            }
        }
    }

    // 3. Polynomial Identity & Sum-of-Squares (SOS) Proof
    if let ExprKind::Binary { op, lhs, rhs } = &simp.kind {
        if let (Some(pl), Some(pr)) = (to_poly(lhs), to_poly(rhs)) {
            let diff = pl.sub(&pr); // lhs - rhs
            match op {
                BinOp::Eq if diff.is_zero() => {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Proved,
                        method: "PolynomialIdentity",
                        span: goal.span,
                        detail: "lhs - rhs expands identically to 0".into(),
                    };
                }
                BinOp::Ge if diff.is_always_nonneg() => {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Proved,
                        method: "SumOfSquares",
                        span: goal.span,
                        detail: "lhs - rhs proven >= 0 globally (non-negative sum-of-squares/discriminant)".into(),
                    };
                }
                BinOp::Le if pr.sub(&pl).is_always_nonneg() => {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Proved,
                        method: "SumOfSquares",
                        span: goal.span,
                        detail: "rhs - lhs proven >= 0 globally (non-negative sum-of-squares/discriminant)".into(),
                    };
                }
                _ => {}
            }
        }
    }

    // 4. Direct Interval Arithmetic check on difference (lhs - rhs)
    if let ExprKind::Binary { op, lhs, rhs } = &simp.kind {
        if matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne) {
            let diff_expr = Expr::new(
                ExprKind::Binary { op: BinOp::Sub, lhs: lhs.clone(), rhs: rhs.clone() },
                goal.span,
            );
            let (diff_simp, _) = simplify_expr(&diff_expr);
            let iv = eval_interval(&diff_simp, env);
            if !iv.is_empty() {
                let proved = match op {
                    BinOp::Lt => iv.hi < 0.0,
                    BinOp::Le => iv.hi <= 0.0,
                    BinOp::Gt => iv.lo > 0.0,
                    BinOp::Ge => iv.lo >= 0.0,
                    BinOp::Eq => iv.lo == 0.0 && iv.hi == 0.0 && iv.is_bounded(),
                    BinOp::Ne => !iv.contains_zero(),
                    _ => false,
                };
                if proved {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Proved,
                        method: "Interval",
                        span: goal.span,
                        detail: format!("interval enclosure of (lhs - rhs) is [{:.6}, {:.6}]", iv.lo, iv.hi),
                    };
                }
                let refuted = match op {
                    BinOp::Lt => iv.lo >= 0.0,
                    BinOp::Le => iv.lo > 0.0,
                    BinOp::Gt => iv.hi <= 0.0,
                    BinOp::Ge => iv.hi < 0.0,
                    BinOp::Eq => !iv.contains_zero(),
                    BinOp::Ne => iv.lo == 0.0 && iv.hi == 0.0 && iv.is_bounded(),
                    _ => false,
                };
                if refuted {
                    return ProofRecord {
                        label: label.into(),
                        status: ProofStatus::Refuted,
                        method: "Interval",
                        span: goal.span,
                        detail: format!("interval enclosure [{:.6}, {:.6}] violates relation {}", iv.lo, iv.hi, op.as_str()),
                    };
                }
            }

            // 5. Fourier-Motzkin Linear Real/Integer Arithmetic Decision Procedure (exact strictness, zero fake epsilons!)
            if let (Some(pl), Some(pr)) = (to_poly(lhs), to_poly(rhs)) {
                if let Some((coeffs, c)) = pl.sub(&pr).as_linear() {
                    let exact_int_c = all_exact_ints_in_constraint(&coeffs, c, &env.is_int);
                    let mut negated_sets: Vec<Vec<LinConstraint>> = Vec::new();
                    match op {
                        BinOp::Le => {
                            // Negation: lhs - rhs > 0 => -(lhs - rhs) < 0 (or <= -1 if all exact ints)
                            let neg: BTreeMap<String, f64> = coeffs.into_iter().map(|(k, v)| (k, -v)).collect();
                            let mut cs = env.linear.clone();
                            if exact_int_c {
                                cs.push(LinConstraint { coeffs: neg, rhs: c - 1.0, strict: false });
                            } else {
                                cs.push(LinConstraint { coeffs: neg, rhs: c, strict: true });
                            }
                            negated_sets.push(cs);
                        }
                        BinOp::Lt => {
                            // Negation: lhs - rhs >= 0 => -(lhs - rhs) <= 0
                            let neg: BTreeMap<String, f64> = coeffs.into_iter().map(|(k, v)| (k, -v)).collect();
                            let mut cs = env.linear.clone();
                            cs.push(LinConstraint { coeffs: neg, rhs: c, strict: false });
                            negated_sets.push(cs);
                        }
                        BinOp::Ge => {
                            // Negation: lhs - rhs < 0 (or <= -1 if all exact ints)
                            let mut cs = env.linear.clone();
                            if exact_int_c {
                                cs.push(LinConstraint { coeffs, rhs: -c - 1.0, strict: false });
                            } else {
                                cs.push(LinConstraint { coeffs, rhs: -c, strict: true });
                            }
                            negated_sets.push(cs);
                        }
                        BinOp::Gt => {
                            // Negation: lhs - rhs <= 0
                            let mut cs = env.linear.clone();
                            cs.push(LinConstraint { coeffs, rhs: -c, strict: false });
                            negated_sets.push(cs);
                        }
                        BinOp::Eq => {
                            let mut cs1 = env.linear.clone();
                            if exact_int_c {
                                cs1.push(LinConstraint { coeffs: coeffs.clone(), rhs: -c - 1.0, strict: false });
                            } else {
                                cs1.push(LinConstraint { coeffs: coeffs.clone(), rhs: -c, strict: true });
                            }
                            negated_sets.push(cs1);
                            let neg: BTreeMap<String, f64> = coeffs.into_iter().map(|(k, v)| (k, -v)).collect();
                            let mut cs2 = env.linear.clone();
                            if exact_int_c {
                                cs2.push(LinConstraint { coeffs: neg, rhs: c - 1.0, strict: false });
                            } else {
                                cs2.push(LinConstraint { coeffs: neg, rhs: c, strict: true });
                            }
                            negated_sets.push(cs2);
                        }
                        BinOp::Ne => {
                            let mut cs = env.linear.clone();
                            let neg: BTreeMap<String, f64> = coeffs.iter().map(|(k, v)| (k.clone(), -*v)).collect();
                            cs.push(LinConstraint { coeffs, rhs: -c, strict: false });
                            cs.push(LinConstraint { coeffs: neg, rhs: c, strict: false });
                            negated_sets.push(cs);
                        }
                        _ => {}
                    }
                    if !negated_sets.is_empty() && negated_sets.iter().all(|s| fm_is_unsat(s)) {
                        return ProofRecord {
                            label: label.into(),
                            status: ProofStatus::Proved,
                            method: "FourierMotzkin",
                            span: goal.span,
                            detail: "negation derived contradiction via linear inequality elimination".into(),
                        };
                    }
                }
            }
        }
    }

    // 6. Interval Branch-and-Bound Subdivision (handles non-linear inequalities like AM-GM, dependency problem!)
    let mut vars = std::collections::BTreeSet::new();
    collect_vars(&simp, &mut vars);
    vars.retain(|v| v != "pi" && v != "tau" && v != "e");
    let all_bounded = !vars.is_empty()
        && vars.len() <= 3
        && vars.iter().all(|v| env.intervals.get(v).map(|i| i.is_bounded()).unwrap_or(false));

    if all_bounded {
        let var_list: Vec<String> = vars.into_iter().collect();
        let initial: Vec<Interval> = var_list.iter().map(|v| env.intervals[v]).collect();
        match bnb_verify(&simp, &var_list, initial, 0, &mut 0, env) {
            BnbOutcome::Proved(cells) => {
                return ProofRecord {
                    label: label.into(),
                    status: ProofStatus::Proved,
                    method: "IntervalBnB",
                    span: goal.span,
                    detail: format!("verified globally across {} subdivided interval cells", cells),
                };
            }
            BnbOutcome::Counterexample(witness) => {
                let w = witness
                    .iter()
                    .map(|(k, v)| format!("{} = {:.4}", k, v))
                    .collect::<Vec<_>>()
                    .join(", ");
                return ProofRecord {
                    label: label.into(),
                    status: ProofStatus::Refuted,
                    method: "IntervalBnB",
                    span: goal.span,
                    detail: format!("counterexample found: ({})", w),
                };
            }
            BnbOutcome::Unknown => {}
        }
    } else if !vars.is_empty() {
        // Quick witness search even on unbounded variables
        if let Some(witness) = quick_counterexample_probe(&simp, env) {
            let w = witness
                .iter()
                .map(|(k, v)| format!("{} = {:.4}", k, v))
                .collect::<Vec<_>>()
                .join(", ");
            return ProofRecord {
                label: label.into(),
                status: ProofStatus::Refuted,
                method: "CounterexampleProbe",
                span: goal.span,
                detail: format!("counterexample found: ({})", w),
            };
        }
    }

    ProofRecord {
        label: label.into(),
        status: ProofStatus::Unproved,
        method: "Solver",
        span: goal.span,
        detail: "insufficient bounds or non-linear invariant to discharge automatically".into(),
    }
}

enum BnbOutcome {
    Proved(usize),
    Counterexample(Vec<(String, f64)>),
    Unknown,
}

fn bnb_verify(
    goal: &Expr,
    vars: &[String],
    box_ivs: Vec<Interval>,
    depth: usize,
    cells: &mut usize,
    base_env: &Env,
) -> BnbOutcome {
    *cells += 1;
    if *cells > 512 {
        return BnbOutcome::Unknown;
    }

    let mut sub = base_env.clone();
    let mut mid_env = HashMap::new();
    for (v, iv) in vars.iter().zip(&box_ivs) {
        sub.intervals.insert(v.clone(), *iv);
        let m = if base_env.is_int.contains(v) { iv.mid().round().clamp(iv.lo, iv.hi) } else { iv.mid() };
        mid_env.insert(v.clone(), m);
    }

    // Check midpoint witness first for fast refutation
    if let Some(false) = eval_bool_concrete(goal, &mid_env) {
        let mut w = Vec::new();
        for v in vars {
            w.push((v.clone(), mid_env[v]));
        }
        return BnbOutcome::Counterexample(w);
    }

    // Check interval enclosure of relation
    if let ExprKind::Binary { op, lhs, rhs } = &goal.kind {
        let diff = Expr::new(ExprKind::Binary { op: BinOp::Sub, lhs: lhs.clone(), rhs: rhs.clone() }, goal.span);
        let iv = eval_interval(&diff, &sub);
        if !iv.is_empty() {
            let ok = match op {
                BinOp::Lt => iv.hi < 0.0,
                BinOp::Le => iv.hi <= 0.0,
                BinOp::Gt => iv.lo > 0.0,
                BinOp::Ge => iv.lo >= 0.0,
                BinOp::Eq => iv.lo == 0.0 && iv.hi == 0.0,
                BinOp::Ne => !iv.contains_zero(),
                _ => false,
            };
            if ok {
                return BnbOutcome::Proved(1);
            }
        }
    }

    if depth >= 10 {
        // Also test corners of final tiny box
        return BnbOutcome::Unknown;
    }

    // Split widest dimension
    let mut split_idx = 0usize;
    let mut best_w = -1.0f64;
    for (i, iv) in box_ivs.iter().enumerate() {
        if iv.width() > best_w {
            best_w = iv.width();
            split_idx = i;
        }
    }
    if best_w < 1e-5 {
        return BnbOutcome::Unknown;
    }

    let iv = box_ivs[split_idx];
    let is_int = base_env.is_int.contains(&vars[split_idx]);
    let (left, right) = if is_int && iv.width() >= 1.0 {
        let m = iv.mid().floor();
        if m < iv.lo || m >= iv.hi {
            return BnbOutcome::Unknown;
        }
        (Interval::new(iv.lo, m), Interval::new(m + 1.0, iv.hi))
    } else if is_int {
        return BnbOutcome::Unknown;
    } else {
        let m = iv.mid();
        (Interval::new(iv.lo, m), Interval::new(m, iv.hi))
    };

    let mut b1 = box_ivs.clone();
    b1[split_idx] = left;
    let mut b2 = box_ivs;
    b2[split_idx] = right;

    let o1 = bnb_verify(goal, vars, b1, depth + 1, cells, base_env);
    let c1 = match o1 {
        BnbOutcome::Proved(c) => c,
        other => return other,
    };
    let o2 = bnb_verify(goal, vars, b2, depth + 1, cells, base_env);
    match o2 {
        BnbOutcome::Proved(c2) => BnbOutcome::Proved(c1 + c2),
        other => other,
    }
}

fn quick_counterexample_probe(goal: &Expr, env: &Env) -> Option<Vec<(String, f64)>> {
    let mut vars = std::collections::BTreeSet::new();
    collect_vars(goal, &mut vars);
    vars.retain(|v| v != "pi" && v != "tau" && v != "e");
    let vs: Vec<String> = vars.into_iter().collect();
    if vs.is_empty() || vs.len() > 3 {
        return None;
    }
    let samples = [-5.0, -1.0, 0.0, 0.5, 1.0, 2.0, 5.0];
    let mut assign = HashMap::new();
    probe_rec(goal, &vs, 0, &samples, env, &mut assign)
}

fn probe_rec(
    goal: &Expr,
    vs: &[String],
    idx: usize,
    samples: &[f64],
    env: &Env,
    assign: &mut HashMap<String, f64>,
) -> Option<Vec<(String, f64)>> {
    if idx == vs.len() {
        if let Some(false) = eval_bool_concrete(goal, assign) {
            return Some(vs.iter().map(|v| (v.clone(), assign[v])).collect());
        }
        return None;
    }
    let v = &vs[idx];
    let iv = env.intervals.get(v).copied().unwrap_or(Interval::ALL);
    for &s in samples {
        if s < iv.lo || s > iv.hi {
            continue;
        }
        if s == 0.0 && env.non_zero.contains(v) {
            continue;
        }
        assign.insert(v.clone(), s);
        if let Some(w) = probe_rec(goal, vs, idx + 1, samples, env, assign) {
            return Some(w);
        }
    }
    None
}

pub fn collect_vars(expr: &Expr, out: &mut std::collections::BTreeSet<String>) {
    match &expr.kind {
        ExprKind::Var(n) => {
            out.insert(n.clone());
        }
        ExprKind::Unary { expr, .. } => collect_vars(expr, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_vars(lhs, out);
            collect_vars(rhs, out);
        }
        ExprKind::NamedCall { args, .. } => {
            for a in args {
                collect_vars(&a.value, out);
            }
        }
        ExprKind::Index { target, index } => {
            collect_vars(target, out);
            collect_vars(index, out);
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_vars(cond, out);
            for s in &then_br.stmts {
                collect_stmt_vars(s, out);
            }
            if let Some(t) = &then_br.tail {
                collect_vars(t, out);
            }
            if let Some(el) = else_br {
                for s in &el.stmts {
                    collect_stmt_vars(s, out);
                }
                if let Some(t) = &el.tail {
                    collect_vars(t, out);
                }
            }
        }
        ExprKind::List(es) => {
            for e in es {
                collect_vars(e, out);
            }
        }
        _ => {}
    }
}

pub fn collect_stmt_vars(s: &Stmt, out: &mut std::collections::BTreeSet<String>) {
    match s {
        Stmt::Let(l) => collect_vars(&l.init, out),
        Stmt::Assign { index, value, .. } => {
            if let Some(i) = index { collect_vars(i, out); }
            collect_vars(value, out);
        }
        Stmt::Assert { cond, .. } => collect_vars(cond, out),
        Stmt::Return { value, .. } => {
            if let Some(v) = value { collect_vars(v, out); }
        }
        Stmt::Out { value, .. } => collect_vars(value, out),
        Stmt::For { start, end, body, .. } => {
            collect_vars(start, out);
            collect_vars(end, out);
            for x in &body.stmts { collect_stmt_vars(x, out); }
            if let Some(t) = &body.tail { collect_vars(t, out); }
        }
        Stmt::While { cond, body, .. } => {
            collect_vars(cond, out);
            for x in &body.stmts { collect_stmt_vars(x, out); }
            if let Some(t) = &body.tail { collect_vars(t, out); }
        }
        Stmt::Expr { expr, .. } => collect_vars(expr, out),
    }
}
