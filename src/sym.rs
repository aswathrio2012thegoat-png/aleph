use crate::ast::*;
use std::collections::BTreeMap;

/// Canonical multivariate polynomial representation: monomial -> coefficient.
/// Monomial is sorted Vec<(var_name, exponent)>.
#[derive(Debug, Clone, PartialEq)]
pub struct Poly {
    pub terms: BTreeMap<Vec<(String, u32)>, f64>,
}

impl Poly {
    pub fn zero() -> Self {
        Self { terms: BTreeMap::new() }
    }

    pub fn constant(c: f64) -> Self {
        let mut p = Self::zero();
        if c != 0.0 && c.is_finite() {
            p.terms.insert(Vec::new(), c);
        }
        p
    }

    pub fn var(name: &str) -> Self {
        let mut p = Self::zero();
        p.terms.insert(vec![(name.to_string(), 1)], 1.0);
        p
    }

    pub fn add(&self, rhs: &Poly) -> Poly {
        let mut out = self.terms.clone();
        for (m, c) in &rhs.terms {
            let entry = out.entry(m.clone()).or_insert(0.0);
            *entry += *c;
            if *entry == 0.0 {
                out.remove(m);
            }
        }
        Poly { terms: out }
    }

    pub fn sub(&self, rhs: &Poly) -> Poly {
        let mut out = self.terms.clone();
        for (m, c) in &rhs.terms {
            let entry = out.entry(m.clone()).or_insert(0.0);
            *entry -= *c;
            if *entry == 0.0 {
                out.remove(m);
            }
        }
        Poly { terms: out }
    }

    pub fn mul(&self, rhs: &Poly) -> Poly {
        let mut out: BTreeMap<Vec<(String, u32)>, f64> = BTreeMap::new();
        for (m1, c1) in &self.terms {
            for (m2, c2) in &rhs.terms {
                let mut merged: BTreeMap<String, u32> = BTreeMap::new();
                for (v, e) in m1 {
                    *merged.entry(v.clone()).or_insert(0) += e;
                }
                for (v, e) in m2 {
                    *merged.entry(v.clone()).or_insert(0) += e;
                }
                let key: Vec<(String, u32)> = merged.into_iter().filter(|(_, e)| *e > 0).collect();
                let entry = out.entry(key.clone()).or_insert(0.0);
                *entry += c1 * c2;
                if *entry == 0.0 {
                    out.remove(&key);
                }
            }
        }
        out.retain(|_, v| *v != 0.0);
        Poly { terms: out }
    }

    pub fn scale(&self, s: f64) -> Poly {
        if s == 0.0 {
            return Poly::zero();
        }
        let mut out = BTreeMap::new();
        for (m, c) in &self.terms {
            let v = c * s;
            if v != 0.0 {
                out.insert(m.clone(), v);
            }
        }
        Poly { terms: out }
    }

    pub fn pow_u32(&self, mut exp: u32) -> Option<Poly> {
        if exp > 8 {
            return None;
        }
        let mut res = Poly::constant(1.0);
        let mut base = self.clone();
        while exp > 0 {
            if exp & 1 == 1 {
                res = res.mul(&base);
                if res.terms.len() > 64 {
                    return None;
                }
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(&base);
                if base.terms.len() > 64 {
                    return None;
                }
            }
        }
        Some(res)
    }

    pub fn is_zero(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn as_constant(&self) -> Option<f64> {
        if self.terms.is_empty() {
            return Some(0.0);
        }
        if self.terms.len() == 1 {
            if let Some(c) = self.terms.get(&Vec::new()) {
                return Some(*c);
            }
        }
        None
    }

    /// True if polynomial is degree <= 1 (linear affine form).
    pub fn as_linear(&self) -> Option<(BTreeMap<String, f64>, f64)> {
        let mut coeffs = BTreeMap::new();
        let mut c = 0.0;
        for (m, v) in &self.terms {
            if m.is_empty() {
                c += *v;
            } else if m.len() == 1 && m[0].1 == 1 {
                *coeffs.entry(m[0].0.clone()).or_insert(0.0) += *v;
            } else {
                return None;
            }
        }
        Some((coeffs, c))
    }

    /// Detects trivially non-negative sum-of-even-powers polynomials AND perfect squares (ax + b)^2 + c.
    pub fn is_always_nonneg(&self) -> bool {
        if self.is_zero() {
            return true;
        }
        if let Some(c) = self.as_constant() {
            return c >= 0.0;
        }
        // Check pure sum of even-degree monomials with positive coefficients
        let all_even_pos = self.terms.iter().all(|(m, c)| {
            *c >= 0.0 && m.iter().all(|(_, e)| e % 2 == 0)
        });
        if all_even_pos {
            return true;
        }
        // Check univariate quadratic a*x^2 + b*x + c >= 0 iff a > 0 and b^2 - 4ac <= 0
        let mut vars = std::collections::BTreeSet::new();
        let mut max_deg = 0u32;
        for m in self.terms.keys() {
            let deg: u32 = m.iter().map(|(_, e)| *e).sum();
            max_deg = max_deg.max(deg);
            for (v, _) in m {
                vars.insert(v.clone());
            }
        }
        if vars.len() == 1 && max_deg == 2 {
            let v = vars.into_iter().next().unwrap();
            let a = *self.terms.get(&vec![(v.clone(), 2)]).unwrap_or(&0.0);
            let b = *self.terms.get(&vec![(v, 1)]).unwrap_or(&0.0);
            let c = *self.terms.get(&Vec::new()).unwrap_or(&0.0);
            if a > 0.0 && c >= 0.0 && disc_nonpos_sound(a, b, c) {
                return true;
            }
        }
        // Check bivariate homogeneous quadratic a*x^2 + b*x*y + c*y^2 >= 0 iff a >= 0, c >= 0, b^2 - 4ac <= 0
        if vars_of(self).len() == 2 && max_deg == 2 {
            let vs: Vec<String> = vars_of(self).into_iter().collect();
            let (x, y) = (&vs[0], &vs[1]);
            let has_linear = self.terms.keys().any(|m| {
                let d: u32 = m.iter().map(|(_, e)| *e).sum();
                d == 1
            });
            if !has_linear {
                let a = *self.terms.get(&vec![(x.clone(), 2)]).unwrap_or(&0.0);
                let c = *self.terms.get(&vec![(y.clone(), 2)]).unwrap_or(&0.0);
                let mut xy = vec![(x.clone(), 1), (y.clone(), 1)];
                xy.sort();
                let b = *self.terms.get(&xy).unwrap_or(&0.0);
                let k = *self.terms.get(&Vec::new()).unwrap_or(&0.0);
                if a >= 0.0 && c >= 0.0 && k >= 0.0 && disc_nonpos_sound(a, b, c) {
                    return true;
                }
            }
        }
        false
    }
}

fn disc_nonpos_sound(a: f64, b: f64, c: f64) -> bool {
    if !a.is_finite() || !b.is_finite() || !c.is_finite() || a < 0.0 || c < 0.0 {
        return false;
    }
    // Exact fast path for integers and dyadic rationals (e.g. 0.25*a^2 - 0.5*a*b + 0.25*b^2)
    // scaled by 2^k into exact i128 integers so b^2 - 4*a*c <= 0 is mathematically exact.
    for k in 0..=20 {
        let s = (1u64 << k) as f64;
        let (sa, sb, sc) = (a * s, b * s, c * s);
        if sa.is_finite() && sb.is_finite() && sc.is_finite()
            && sa.fract() == 0.0 && sb.fract() == 0.0 && sc.fract() == 0.0
            && sa.abs() <= 1e12 && sb.abs() <= 1e12 && sc.abs() <= 1e12
        {
            let ia = sa as i128;
            let ib = sb as i128;
            let ic = sc as i128;
            return ib * ib <= 4 * ia * ic;
        }
    }
    let lhs = (b * b).next_up();
    let rhs = (4.0 * a).next_down() * c;
    lhs <= rhs.next_down()
}

fn vars_of(p: &Poly) -> std::collections::BTreeSet<String> {
    let mut s = std::collections::BTreeSet::new();
    for m in p.terms.keys() {
        for (v, _) in m {
            s.insert(v.clone());
        }
    }
    s
}

pub const MAX_EXPR_DEPTH: usize = 200;

/// Convert a pure arithmetic expression into a canonical multivariate polynomial if possible.
pub fn to_poly(e: &Expr) -> Option<Poly> {
    to_poly_d(e, 0)
}

fn to_poly_d(e: &Expr, depth: usize) -> Option<Poly> {
    if depth > MAX_EXPR_DEPTH {
        return None;
    }
    match &e.kind {
        ExprKind::Int(v, u) => {
            if (*v as i128).unsigned_abs() > (1u128 << 53) {
                return None;
            }
            let s = u.map(|(_, k)| k).unwrap_or(1.0);
            let scaled = (*v as f64) * s;
            if !scaled.is_finite() {
                return None;
            }
            Some(Poly::constant(scaled))
        }
        ExprKind::Float(v, u) => {
            let s = u.map(|(_, k)| k).unwrap_or(1.0);
            let scaled = *v * s;
            if !scaled.is_finite() { return None; }
            Some(Poly::constant(scaled))
        }
        ExprKind::Var(name) => {
            if name == "pi" {
                Some(Poly::constant(std::f64::consts::PI))
            } else if name == "tau" {
                Some(Poly::constant(std::f64::consts::TAU))
            } else if name == "e" {
                Some(Poly::constant(std::f64::consts::E))
            } else {
                Some(Poly::var(name))
            }
        }
        ExprKind::Unary { op: UnOp::Neg, expr } => Some(to_poly_d(expr, depth + 1)?.scale(-1.0)),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = to_poly_d(lhs, depth + 1)?;
            let r = to_poly_d(rhs, depth + 1)?;
            match op {
                BinOp::Add => Some(l.add(&r)),
                BinOp::Sub => Some(l.sub(&r)),
                BinOp::Mul => Some(l.mul(&r)),
                BinOp::Div => {
                    let c = r.as_constant()?;
                    if c == 0.0 || !c.is_finite() { None } else { Some(l.scale(1.0 / c)) }
                }
                BinOp::Pow => {
                    let k = r.as_constant()?;
                    if k >= 0.0 && k.fract() == 0.0 && k <= 8.0 {
                        l.pow_u32(k as u32)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Structural AST equality ignoring spans (exact, zero epsilon tolerance).
pub fn expr_eq(a: &Expr, b: &Expr) -> bool {
    expr_eq_d(a, b, 0)
}

fn expr_eq_d(a: &Expr, b: &Expr, depth: usize) -> bool {
    if depth > MAX_EXPR_DEPTH {
        return false;
    }
    match (&a.kind, &b.kind) {
        (ExprKind::Int(x, ux), ExprKind::Int(y, uy)) => x == y && ux == uy,
        (ExprKind::Float(x, ux), ExprKind::Float(y, uy)) => x == y && ux == uy,
        (ExprKind::Bool(x), ExprKind::Bool(y)) => x == y,
        (ExprKind::Str(x), ExprKind::Str(y)) => x == y,
        (ExprKind::Var(x), ExprKind::Var(y)) => x == y,
        (ExprKind::Unary { op: o1, expr: e1 }, ExprKind::Unary { op: o2, expr: e2 }) => {
            o1 == o2 && expr_eq_d(e1, e2, depth + 1)
        }
        (
            ExprKind::Binary { op: o1, lhs: l1, rhs: r1 },
            ExprKind::Binary { op: o2, lhs: l2, rhs: r2 },
        ) => o1 == o2 && expr_eq_d(l1, l2, depth + 1) && expr_eq_d(r1, r2, depth + 1),
        (ExprKind::NamedCall { name: n1, args: a1 }, ExprKind::NamedCall { name: n2, args: a2 }) => {
            n1 == n2
                && a1.len() == a2.len()
                && a1.iter().zip(a2).all(|(x, y)| x.key == y.key && expr_eq_d(&x.value, &y.value, depth + 1))
        }
        _ => false,
    }
}

/// Extract exact dimensionless i128 integer value if expression is a pure integer literal/negation.
pub fn as_exact_i128(e: &Expr) -> Option<i128> {
    match &e.kind {
        ExprKind::Int(v, None) => Some(*v as i128),
        ExprKind::Int(v, Some((_, s))) if *s >= 1.0 && s.fract() == 0.0 && *s <= 1e12 => {
            (*v as i128).checked_mul(*s as i128)
        }
        ExprKind::Unary { op: UnOp::Neg, expr } => as_exact_i128(expr)?.checked_neg(),
        _ => None,
    }
}

/// Extract numeric literal value if expression is a pure dimensionless constant.
pub fn as_num(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Int(v, u) => Some((*v as f64) * u.map(|(_, s)| s).unwrap_or(1.0)),
        ExprKind::Float(v, u) => Some(*v * u.map(|(_, s)| s).unwrap_or(1.0)),
        ExprKind::Unary { op: UnOp::Neg, expr } => Some(-as_num(expr)?),
        ExprKind::Var(s) if s == "pi" => Some(std::f64::consts::PI),
        ExprKind::Var(s) if s == "tau" => Some(std::f64::consts::TAU),
        ExprKind::Var(s) if s == "e" => Some(std::f64::consts::E),
        _ => None,
    }
}

/// Rewrite/simplify an expression using algebraic, boolean, and trigonometric identities.
/// Returns (simplified_expr, optional_reason_if_changed).
pub fn simplify_expr(e: &Expr) -> (Expr, Option<String>) {
    simplify_expr_d(e, 0)
}

fn simplify_expr_d(e: &Expr, depth: usize) -> (Expr, Option<String>) {
    if depth > MAX_EXPR_DEPTH {
        return (e.clone(), None);
    }
    let sp = e.span;
    match &e.kind {
        ExprKind::Unary { op, expr } => {
            let (inner, r1) = simplify_expr_d(expr, depth + 1);
            let mut reason = r1;
            let res = match op {
                UnOp::Neg => {
                    if let ExprKind::Int(v, u) = inner.kind {
                        if let Some(nv) = v.checked_neg() {
                            reason = Some("constant fold (-c)".into());
                            Expr::new(ExprKind::Int(nv, u), sp)
                        } else {
                            Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(inner) }, sp)
                        }
                    } else if let Some(v) = as_num(&inner) {
                        if !matches!(inner.kind, ExprKind::Int(_, _)) {
                            reason = Some("constant fold (-c)".into());
                            Expr::new(ExprKind::Float(-v, None), sp)
                        } else {
                            Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(inner) }, sp)
                        }
                    } else if let ExprKind::Unary { op: UnOp::Neg, expr: x } = &inner.kind {
                        reason = Some("double negation (--x -> x)".into());
                        (**x).clone()
                    } else {
                        Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(inner) }, sp)
                    }
                }
                UnOp::Not => {
                    if let ExprKind::Bool(b) = inner.kind {
                        reason = Some("constant fold (!b)".into());
                        Expr::new(ExprKind::Bool(!b), sp)
                    } else if let ExprKind::Unary { op: UnOp::Not, expr: x } = &inner.kind {
                        reason = Some("double negation (!!b -> b)".into());
                        (**x).clone()
                    } else {
                        Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(inner) }, sp)
                    }
                }
            };
            (res, reason)
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let (l, r1) = simplify_expr_d(lhs, depth + 1);
            let (r, r2) = simplify_expr_d(rhs, depth + 1);
            let mut reason = r1.or(r2);

            // 1. Exact integer constant folding (never rounds through f64!)
            if let (Some(a), Some(b)) = (as_exact_i128(&l), as_exact_i128(&r)) {
                let int_fold = match op {
                    BinOp::Add => a.checked_add(b).and_then(|v| i64::try_from(v).ok()).map(|v| ExprKind::Int(v, None)),
                    BinOp::Sub => a.checked_sub(b).and_then(|v| i64::try_from(v).ok()).map(|v| ExprKind::Int(v, None)),
                    BinOp::Mul => a.checked_mul(b).and_then(|v| i64::try_from(v).ok()).map(|v| ExprKind::Int(v, None)),
                    BinOp::Div if b != 0 && a % b == 0 => i64::try_from(a / b).ok().map(|v| ExprKind::Int(v, None)),
                    BinOp::Mod if b != 0 => i64::try_from(a % b).ok().map(|v| ExprKind::Int(v, None)),
                    BinOp::Pow if b >= 0 && b <= 63 => a.checked_pow(b as u32).and_then(|v| i64::try_from(v).ok()).map(|v| ExprKind::Int(v, None)),
                    BinOp::Eq => Some(ExprKind::Bool(a == b)),
                    BinOp::Ne => Some(ExprKind::Bool(a != b)),
                    BinOp::Lt => Some(ExprKind::Bool(a < b)),
                    BinOp::Le => Some(ExprKind::Bool(a <= b)),
                    BinOp::Gt => Some(ExprKind::Bool(a > b)),
                    BinOp::Ge => Some(ExprKind::Bool(a >= b)),
                    _ => None,
                };
                if let Some(k) = int_fold {
                    return (Expr::new(k, sp), Some(format!("exact int fold ({})", op.as_str())));
                }
            }

            // 2. Float constant folding (exact comparisons, no >2^53 Int coercion, no fake epsilons!)
            let l_is_big_int = matches!(l.kind, ExprKind::Int(v, _) if (v as i128).unsigned_abs() > (1u128 << 53));
            let r_is_big_int = matches!(r.kind, ExprKind::Int(v, _) if (v as i128).unsigned_abs() > (1u128 << 53));
            if !l_is_big_int && !r_is_big_int {
                if let (Some(a), Some(b)) = (as_num(&l), as_num(&r)) {
                    let folded = match op {
                        BinOp::Add => Some(Expr::new(num_kind(a + b), sp)),
                        BinOp::Sub => Some(Expr::new(num_kind(a - b), sp)),
                        BinOp::Mul => Some(Expr::new(num_kind(a * b), sp)),
                        BinOp::Div if b != 0.0 => Some(Expr::new(num_kind(a / b), sp)),
                        BinOp::Mod if b != 0.0 => Some(Expr::new(num_kind(a % b), sp)),
                        BinOp::Pow => {
                            if a == 0.0 && b < 0.0 {
                                None
                            } else {
                                let v = a.powf(b);
                                if v.is_finite() { Some(Expr::new(num_kind(v), sp)) } else { None }
                            }
                        }
                        BinOp::Eq if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a == b), sp))
                        }
                        BinOp::Ne if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a != b), sp))
                        }
                        BinOp::Lt if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a < b), sp))
                        }
                        BinOp::Le if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a <= b), sp))
                        }
                        BinOp::Gt if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a > b), sp))
                        }
                        BinOp::Ge if !matches!(l.kind, ExprKind::Var(_)) && !matches!(r.kind, ExprKind::Var(_)) => {
                            Some(Expr::new(ExprKind::Bool(a >= b), sp))
                        }
                        _ => None,
                    };
                    if let Some(f) = folded {
                        return (f, Some(format!("constant fold ({})", op.as_str())));
                    }
                }
            }

            if let (ExprKind::Bool(a), ExprKind::Bool(b)) = (&l.kind, &r.kind) {
                let f = match op {
                    BinOp::And => Some(*a && *b),
                    BinOp::Or => Some(*a || *b),
                    BinOp::Implies => Some(!*a || *b),
                    BinOp::Eq => Some(a == b),
                    BinOp::Ne => Some(a != b),
                    _ => None,
                };
                if let Some(bv) = f {
                    return (Expr::new(ExprKind::Bool(bv), sp), Some("boolean constant fold".into()));
                }
            }

            // Algebraic & Pythagorean identities (exact zero/one only!)
            match op {
                BinOp::Add => {
                    if is_zero(&l) {
                        return (r, Some("identity (0 + x -> x)".into()));
                    }
                    if is_zero(&r) {
                        return (l, Some("identity (x + 0 -> x)".into()));
                    }
                    if is_pythagorean_pair(&l, &r) {
                        return (Expr::new(ExprKind::Int(1, None), sp), Some("trig identity (sin^2(u) + cos^2(u) -> 1)".into()));
                    }
                }
                BinOp::Sub => {
                    if is_zero(&r) {
                        return (l, Some("identity (x - 0 -> x)".into()));
                    }
                    if expr_eq(&l, &r) {
                        return (Expr::new(ExprKind::Int(0, None), sp), Some("cancellation (x - x -> 0)".into()));
                    }
                    if is_zero(&l) {
                        return (Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(r) }, sp), Some("identity (0 - x -> -x)".into()));
                    }
                }
                BinOp::Mul => {
                    if is_zero(&l) || is_zero(&r) {
                        return (Expr::new(ExprKind::Int(0, None), sp), Some("annihilation (x * 0 -> 0)".into()));
                    }
                    if is_one(&l) {
                        return (r, Some("identity (1 * x -> x)".into()));
                    }
                    if is_one(&r) {
                        return (l, Some("identity (x * 1 -> x)".into()));
                    }
                }
                BinOp::Div => {
                    if is_one(&r) {
                        return (l, Some("identity (x / 1 -> x)".into()));
                    }
                }
                BinOp::Pow => {
                    if is_zero(&r) {
                        return (Expr::new(ExprKind::Int(1, None), sp), Some("identity (x^0 -> 1)".into()));
                    }
                    if is_one(&r) {
                        return (l, Some("identity (x^1 -> x)".into()));
                    }
                }
                BinOp::And => {
                    if matches!(l.kind, ExprKind::Bool(true)) {
                        return (r, Some("identity (true && b -> b)".into()));
                    }
                    if matches!(r.kind, ExprKind::Bool(true)) {
                        return (l, Some("identity (b && true -> b)".into()));
                    }
                    if matches!(l.kind, ExprKind::Bool(false)) || matches!(r.kind, ExprKind::Bool(false)) {
                        return (Expr::new(ExprKind::Bool(false), sp), Some("annihilation (b && false -> false)".into()));
                    }
                    if expr_eq(&l, &r) {
                        return (l, Some("idempotence (b && b -> b)".into()));
                    }
                }
                BinOp::Or => {
                    if matches!(l.kind, ExprKind::Bool(false)) {
                        return (r, Some("identity (false || b -> b)".into()));
                    }
                    if matches!(r.kind, ExprKind::Bool(false)) {
                        return (l, Some("identity (b || false -> b)".into()));
                    }
                    if matches!(l.kind, ExprKind::Bool(true)) || matches!(r.kind, ExprKind::Bool(true)) {
                        return (Expr::new(ExprKind::Bool(true), sp), Some("annihilation (b || true -> true)".into()));
                    }
                    if expr_eq(&l, &r) {
                        return (l, Some("idempotence (b || b -> b)".into()));
                    }
                }
                BinOp::Eq if expr_eq(&l, &r) => {
                    return (Expr::new(ExprKind::Bool(true), sp), Some("reflexivity (x == x -> true)".into()));
                }
                _ => {}
            }

            if reason.is_none() {
                if let Some(p) = to_poly(&Expr::new(ExprKind::Binary { op: *op, lhs: Box::new(l.clone()), rhs: Box::new(r.clone()) }, sp)) {
                    if let Some(c) = p.as_constant() {
                        if matches!(op, BinOp::Sub | BinOp::Add | BinOp::Mul) && c == 0.0 {
                            reason = Some("polynomial cancellation to 0".into());
                            return (Expr::new(ExprKind::Int(0, None), sp), reason);
                        }
                    }
                }
            }

            (Expr::new(ExprKind::Binary { op: *op, lhs: Box::new(l), rhs: Box::new(r) }, sp), reason)
        }
        ExprKind::NamedCall { name, args } => {
            let mut new_args = Vec::new();
            let mut reason = None;
            for a in args {
                let (sv, sr) = simplify_expr_d(&a.value, depth + 1);
                if reason.is_none() {
                    reason = sr;
                }
                new_args.push(NodeArg { key: a.key.clone(), value: sv, span: a.span });
            }
            // Algebraic function rules
            if name == "abs" && new_args.len() == 1 {
                if let ExprKind::NamedCall { name: inner, args: iargs } = &new_args[0].value.kind {
                    if inner == "abs" && iargs.len() == 1 {
                        return (new_args[0].value.clone(), Some("idempotence (abs(abs(x)) -> abs(x))".into()));
                    }
                }
                if let Some(v) = as_num(&new_args[0].value) {
                    return (Expr::new(num_kind(v.abs()), sp), Some("constant fold abs".into()));
                }
            }
            if name == "sqrt" && new_args.len() == 1 {
                if let Some(v) = as_num(&new_args[0].value) {
                    if v >= 0.0 {
                        return (Expr::new(num_kind(v.sqrt()), sp), Some("constant fold sqrt".into()));
                    }
                }
            }
            if (name == "translate" || name == "rotate") && new_args.len() == 4 {
                if is_zero(&new_args[1].value) && is_zero(&new_args[2].value) && is_zero(&new_args[3].value) {
                    return (new_args[0].value.clone(), Some(format!("no-op {} transform (0,0,0)", name)));
                }
            }
            if name == "scale" && new_args.len() == 2 && is_one(&new_args[1].value) {
                return (new_args[0].value.clone(), Some("no-op scale transform (1)".into()));
            }
            (Expr::new(ExprKind::NamedCall { name: name.clone(), args: new_args }, sp), reason)
        }
        ExprKind::If { cond, then_br, else_br } => {
            let (sc, sr) = simplify_expr_d(cond, depth + 1);
            if let ExprKind::Bool(b) = sc.kind {
                if b {
                    let chosen = then_br.tail.clone().map(|t| *t).unwrap_or_else(|| Expr::new(ExprKind::Block(then_br.clone()), sp));
                    return (chosen, Some("branch always true (dead else)".into()));
                } else if let Some(el) = else_br {
                    let chosen = el.tail.clone().map(|t| *t).unwrap_or_else(|| Expr::new(ExprKind::Block(el.clone()), sp));
                    return (chosen, Some("branch always false (dead then)".into()));
                }
            }
            (Expr::new(ExprKind::If { cond: Box::new(sc), then_br: then_br.clone(), else_br: else_br.clone() }, sp), sr)
        }
        _ => (e.clone(), None),
    }
}

fn num_kind(v: f64) -> ExprKind {
    if v.is_finite() && v.fract() == 0.0 && v.abs() <= 9007199254740992.0 {
        ExprKind::Int(v as i64, None)
    } else {
        ExprKind::Float(v, None)
    }
}

fn is_zero(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(0, None) => true,
        ExprKind::Float(v, None) => *v == 0.0,
        _ => false,
    }
}

fn is_one(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(1, None) => true,
        ExprKind::Float(v, None) => *v == 1.0,
        _ => false,
    }
}

fn trig_sq_arg(e: &Expr, fname: &str) -> Option<Expr> {
    match &e.kind {
        ExprKind::Binary { op: BinOp::Pow, lhs, rhs } if as_num(rhs) == Some(2.0) => {
            if let ExprKind::NamedCall { name, args } = &lhs.kind {
                if name == fname && args.len() == 1 {
                    return Some(args[0].value.clone());
                }
            }
            None
        }
        ExprKind::Binary { op: BinOp::Mul, lhs, rhs } => {
            if let (ExprKind::NamedCall { name: n1, args: a1 }, ExprKind::NamedCall { name: n2, args: a2 }) = (&lhs.kind, &rhs.kind) {
                if n1 == fname && n2 == fname && a1.len() == 1 && a2.len() == 1 && expr_eq(&a1[0].value, &a2[0].value) {
                    return Some(a1[0].value.clone());
                }
            }
            None
        }
        _ => None,
    }
}

fn is_pythagorean_pair(a: &Expr, b: &Expr) -> bool {
    if let (Some(u), Some(v)) = (trig_sq_arg(a, "sin"), trig_sq_arg(b, "cos")) {
        return expr_eq(&u, &v);
    }
    if let (Some(u), Some(v)) = (trig_sq_arg(a, "cos"), trig_sq_arg(b, "sin")) {
        return expr_eq(&u, &v);
    }
    false
}
