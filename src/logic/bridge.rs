//! Math <-> Logic Bridge (DPLL(T)-lite):
//! Connects `crate::logic::propositional` directly with `crate::prover` and `crate::math`,
//! allowing unified consistency checking and quantified domain constraint verification.

use crate::ast::{BinOp, Expr, ExprKind};
use crate::logic::propositional::{enumerate_models, Prop};
use crate::prover::{prove_expr, Env, Interval, ProofStatus};
use crate::types::negate_cond;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub enum UnifiedCheck {
    Consistent {
        bool_model: BTreeMap<String, bool>,
        proof_notes: Vec<String>,
    },
    Contradiction {
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

/// Verify `∀ var ∈ [lo..hi]: pred` by invoking the ALEPH hyper-math prover first,
/// with optional exact finite integer fallback if `is_int` and span <= 10_000.
pub fn verify_bounded_forall(
    var: &str,
    lo: f64,
    hi: f64,
    is_int: bool,
    pred: &Expr,
) -> (ProofStatus, String) {
    let mut env = Env::default();
    env.bind_interval(var, Interval::new(lo, hi), is_int);
    let rec = prove_expr(pred, &env, "forall_domain");
    if rec.status == ProofStatus::Proved || rec.status == ProofStatus::Refuted {
        return (rec.status, format!("{}: {}", rec.method, rec.detail));
    }
    if is_int && lo.is_finite() && hi.is_finite() {
        let a = lo.ceil() as i64;
        let b = hi.floor() as i64;
        if b >= a && (b - a) <= 10_000 {
            for k in a..=b {
                let mut e2 = Env::default();
                e2.bind_interval(var, Interval::point(k as f64), true);
                let r = prove_expr(pred, &e2, "forall_enum");
                if r.status == ProofStatus::Refuted {
                    return (ProofStatus::Refuted, format!("counterexample {} = {}", var, k));
                }
                if r.status == ProofStatus::Unproved {
                    return (ProofStatus::Unproved, format!("undecided at {} = {}", var, k));
                }
            }
            return (ProofStatus::Proved, format!("exact finite enumeration over [{}..={}]", a, b));
        }
    }
    (ProofStatus::Unproved, rec.detail)
}

/// DPLL(T)-lite solver: given a propositional skeleton `formula`, a map from boolean atom names
/// to arithmetic predicates (`Expr`), and base domain bounds `base_env`, search for a truth
/// assignment whose implied arithmetic theory literals are jointly consistent with `base_env`.
pub fn check_math_logic_consistency(
    formula: &Prop,
    atoms: &BTreeMap<String, Expr>,
    base_env: &Env,
    max_models: usize,
) -> UnifiedCheck {
    let models = enumerate_models(formula, max_models.max(1));
    if models.is_empty() {
        return UnifiedCheck::Contradiction {
            reason: "propositional skeleton is UNSAT".into(),
        };
    }
    let mut fallback: Option<UnifiedCheck> = None;
    for model in models {
        let mut env = base_env.clone();
        let mut notes = Vec::new();
        let mut conflict: Option<String> = None;
        let mut active_preds: Vec<(String, Expr)> = Vec::new();

        for (var, &val) in &model {
            if let Some(expr) = atoms.get(var) {
                let lit_expr = if val { expr.clone() } else { negate_cond(expr) };
                env.assume(&lit_expr);
                active_preds.push((format!("{}={}", var, val), lit_expr));
            }
        }
        // 1. Check interval emptiness (bound contradiction)
        for (v, iv) in &env.intervals {
            if iv.is_empty() {
                conflict = Some(format!("empty domain for '{}' ([{}, {}])", v, iv.lo, iv.hi));
                break;
            }
        }
        // 2. Check Fourier-Motzkin linear feasibility
        if conflict.is_none() && crate::prover::fm_is_unsat(&env.linear) {
            conflict = Some("linear constraints infeasible (Fourier-Motzkin)".into());
        }
        // 3. Cross-check each active theory literal against the accumulated environment
        if conflict.is_none() {
            for (tag, lit) in &active_preds {
                let rec = prove_expr(lit, &env, tag);
                if rec.status == ProofStatus::Refuted {
                    conflict = Some(format!("atom {} refuted ({})", tag, rec.detail));
                    break;
                }
                notes.push(format!("{}:{:?}", tag, rec.status));
            }
        }
        if conflict.is_none() {
            let any_unproved = notes.iter().any(|n| n.ends_with("Unproved"));
            if !any_unproved {
                return UnifiedCheck::Consistent { bool_model: model, proof_notes: notes };
            }
            if fallback.is_none() {
                fallback = Some(UnifiedCheck::Consistent { bool_model: model, proof_notes: notes });
            }
        }
    }
    if let Some(fb) = fallback {
        fb
    } else {
        UnifiedCheck::Contradiction {
            reason: "all propositional models refuted by arithmetic theory solver".into(),
        }
    }
}

/// Evaluate a pure ground arithmetic predicate `lhs op rhs` into a bool (useful for quick checks).
pub fn eval_ground_relation(lhs: f64, op: BinOp, rhs: f64) -> Option<bool> {
    Some(match op {
        BinOp::Eq => (lhs - rhs).abs() < 1e-12,
        BinOp::Ne => (lhs - rhs).abs() >= 1e-12,
        BinOp::Lt => lhs < rhs,
        BinOp::Le => lhs <= rhs,
        BinOp::Gt => lhs > rhs,
        BinOp::Ge => lhs >= rhs,
        _ => return None,
    })
}

/// Helper to build a binary arithmetic comparison expression quickly.
pub fn cmp_expr(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::new(ExprKind::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs) }, crate::span::Span::default())
}
