//! ALEPH v0.7.0 Prover Extensions:
//! - Automatic contract & inductive loop-invariant inference
//! - Bounded integer quantifiers (`forall` / `exists` over finite ranges)
//! - Deterministic parallel verification (`std::thread::scope`)
//! - Actionable structured counterexamples for LLM repair loops
//! - Tamper-evident `@ALEPH-CERT-1` proof certificates & independent verifier

use crate::ast::*;
use crate::json::{parse_json, Json};
use crate::math::applied::sha256_hex;
use crate::printer::format_expr_str;
use crate::prover::{prove_expr, Env, Interval, ProofRecord, ProofStatus};
use crate::span::Span;
use crate::sym::as_num;
use crate::types::{negate_cond, subst_expr, verify_program, VerificationReport};

#[derive(Debug, Clone)]
pub struct InferredContract {
    pub target: String,
    pub kind: &'static str, // "post" or "loop_inv"
    pub formula: String,
    pub method: &'static str,
    pub span: Span,
}

fn prove_tail_rel(tail: &Expr, op: BinOp, rhs: &Expr, env: &Env, span: Span, depth: u8) -> Option<&'static str> {
    if depth > 0 {
        if let ExprKind::If { cond, then_br, else_br: Some(el) } = &tail.kind {
            if then_br.stmts.is_empty() && el.stmts.is_empty() {
                if let (Some(tt), Some(et)) = (then_br.tail.as_deref(), el.tail.as_deref()) {
                    let mut env_t = env.clone();
                    env_t.assume(cond);
                    let _m_t = prove_tail_rel(tt, op, rhs, &env_t, span, depth - 1)?;
                    let mut env_e = env.clone();
                    env_e.assume(&negate_cond(cond));
                    let _m_e = prove_tail_rel(et, op, rhs, &env_e, span, depth - 1)?;
                    return Some("BranchSplit");
                }
            }
        }
    }
    let g = Expr::new(
        ExprKind::Binary {
            op,
            lhs: Box::new(tail.clone()),
            rhs: Box::new(rhs.clone()),
        },
        span,
    );
    let rec = prove_expr(&g, env, "infer post");
    if rec.status == ProofStatus::Proved {
        Some(rec.method)
    } else {
        None
    }
}

/// Automatically infer and soundly verify missing postconditions & loop invariants.
pub fn infer_contracts(prog: &Program) -> Vec<InferredContract> {
    let mut found = Vec::new();
    for item in &prog.items {
        if let Item::Fn(f) = item {
            let mut env = Env::default();
            for p in &f.params {
                if let Some(Refine::Range(lo_e, hi_e)) = &p.ty.refine {
                    let s = p.ty.unit_scale.unwrap_or(1.0);
                    let lo = as_num(lo_e).map(|x| if x.is_finite() { x * s } else { x }).unwrap_or(f64::NEG_INFINITY);
                    let hi = as_num(hi_e).map(|x| if x.is_finite() { x * s } else { x }).unwrap_or(f64::INFINITY);
                    env.bind_interval(&p.name, Interval::new(lo, hi), matches!(p.ty.kind, TypeKind::Int));
                } else if matches!(p.ty.kind, TypeKind::Int) {
                    env.is_int.insert(p.name.clone());
                }
                if let Some(Refine::Pred(vn, pred)) = &p.ty.refine {
                    let p2 = subst_expr(&subst_expr(pred, vn, &Expr::new(ExprKind::Var(p.name.clone()), p.span)), "self", &Expr::new(ExprKind::Var(p.name.clone()), p.span));
                    env.assume(&p2);
                }
            }
            for pre in &f.pres {
                env.assume(pre);
            }

            // Infer missing postconditions on pure tail functions (supports branch-split `if`/`else`)
            if f.posts.is_empty() && !has_early_return(&f.body) {
                if let Some(tail) = &f.body.tail {
                    let zero = Expr::new(ExprKind::Int(0, None), f.span);
                    // 1. Tightest sign bound relative to 0
                    for (op, label) in [
                        (BinOp::Gt, "result > 0"),
                        (BinOp::Lt, "result < 0"),
                        (BinOp::Ge, "result >= 0"),
                        (BinOp::Le, "result <= 0"),
                    ] {
                        if let Some(method) = prove_tail_rel(tail, op, &zero, &env, f.span, 6) {
                            found.push(InferredContract {
                                target: f.name.clone(),
                                kind: "post",
                                formula: label.into(),
                                method,
                                span: f.span,
                            });
                            break;
                        }
                    }

                    // 2. Relational / affine bounds relative to numeric parameters (e.g. `result >= lo`, `result <= hi`, `result > x`, `result == x`)
                    for p in &f.params {
                        if !matches!(p.ty.kind, TypeKind::Int | TypeKind::Float) {
                            continue;
                        }
                        let pv = Expr::new(ExprKind::Var(p.name.clone()), f.span);
                        if let Some(method) = prove_tail_rel(tail, BinOp::Eq, &pv, &env, f.span, 6) {
                            found.push(InferredContract {
                                target: f.name.clone(),
                                kind: "post",
                                formula: format!("result == {}", p.name),
                                method,
                                span: f.span,
                            });
                            continue;
                        }
                        for (strict_op, weak_op, strict_sym, weak_sym) in [
                            (BinOp::Gt, BinOp::Ge, ">", ">="),
                            (BinOp::Lt, BinOp::Le, "<", "<="),
                        ] {
                            if let Some(method) = prove_tail_rel(tail, strict_op, &pv, &env, f.span, 6) {
                                found.push(InferredContract {
                                    target: f.name.clone(),
                                    kind: "post",
                                    formula: format!("result {} {}", strict_sym, p.name),
                                    method,
                                    span: f.span,
                                });
                            } else if let Some(method) = prove_tail_rel(tail, weak_op, &pv, &env, f.span, 6) {
                                found.push(InferredContract {
                                    target: f.name.clone(),
                                    kind: "post",
                                    formula: format!("result {} {}", weak_sym, p.name),
                                    method,
                                    span: f.span,
                                });
                            }
                        }
                    }
                }
            }

            // Infer missing loop invariants for `for` and `while` loops
            infer_block_invs(&f.name, &f.body, &mut env, &mut found);
        }
    }
    found
}

fn has_early_return(b: &Block) -> bool {
    b.stmts.iter().any(|s| match s {
        Stmt::Return { .. } => true,
        Stmt::For { body, .. } | Stmt::While { body, .. } => has_early_return(body),
        Stmt::Expr { expr, .. } => match &expr.kind {
            ExprKind::If { then_br, else_br, .. } => has_early_return(then_br) || else_br.as_ref().map(has_early_return).unwrap_or(false),
            ExprKind::Block(inner) => has_early_return(inner),
            _ => false,
        },
        _ => false,
    })
}

fn infer_block_invs(fn_name: &str, b: &Block, env: &mut Env, out: &mut Vec<InferredContract>) {
    let mut tracked_vars: Vec<(String, Expr, bool, bool)> = Vec::new(); // (name, init_expr, is_nonneg, is_int)
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                let ge0 = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Ge,
                        lhs: Box::new(l.init.clone()),
                        rhs: Box::new(Expr::new(ExprKind::Int(0, None), l.span)),
                    },
                    l.span,
                );
                let is_nonneg = prove_expr(&ge0, env, "init>=0").status == ProofStatus::Proved;
                let is_int = matches!(l.ty.as_ref().map(|t| &t.kind), Some(TypeKind::Int))
                    || matches!(l.init.kind, ExprKind::Int(_, _));
                if l.mutable {
                    tracked_vars.push((l.name.clone(), l.init.clone(), is_nonneg, is_int));
                }
                let eq = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Eq,
                        lhs: Box::new(Expr::new(ExprKind::Var(l.name.clone()), l.span)),
                        rhs: Box::new(l.init.clone()),
                    },
                    l.span,
                );
                if !l.mutable {
                    env.assume(&eq);
                } else if let Some(v) = as_num(&l.init) {
                    env.bind_interval(&l.name, Interval::point(v), is_int);
                }
            }
            Stmt::For { var, start, end, inclusive, inv: None, body, span } => {
                let cmp_op = if *inclusive { BinOp::Le } else { BinOp::Lt };
                let cmp_sym = if *inclusive { "<=" } else { "<" };
                let mut lenv = env.clone();
                if let (Some(a), Some(z)) = (as_num(start), as_num(end)) {
                    let ok = if *inclusive { a <= z } else { a < z };
                    if ok {
                        out.push(InferredContract {
                            target: format!("{}::for({})", fn_name, var),
                            kind: "loop_inv",
                            formula: format!("{} >= {} && {} {} {}", var, a as i64, var, cmp_sym, z as i64),
                            method: "LoopBoundInference",
                            span: *span,
                        });
                        let hi = if *inclusive { z } else { z - 1.0 };
                        if a <= hi {
                            lenv.bind_interval(var, Interval::new(a, hi), true);
                        }
                    }
                } else {
                    let nonempty = Expr::new(
                        ExprKind::Binary { op: cmp_op, lhs: Box::new(start.clone()), rhs: Box::new(end.clone()) },
                        *span,
                    );
                    if prove_expr(&nonempty, env, "for range").status == ProofStatus::Proved {
                        let s_str = format_expr_str(start);
                        let e_str = format_expr_str(end);
                        out.push(InferredContract {
                            target: format!("{}::for({})", fn_name, var),
                            kind: "loop_inv",
                            formula: format!("{} >= {} && {} {} {}", var, s_str, var, cmp_sym, e_str),
                            method: "SymbolicLoopBound",
                            span: *span,
                        });
                        lenv.is_int.insert(var.clone());
                        lenv.assume(&Expr::new(
                            ExprKind::Binary {
                                op: BinOp::Ge,
                                lhs: Box::new(Expr::new(ExprKind::Var(var.clone()), *span)),
                                rhs: Box::new(start.clone()),
                            },
                            *span,
                        ));
                        lenv.assume(&Expr::new(
                            ExprKind::Binary {
                                op: cmp_op,
                                lhs: Box::new(Expr::new(ExprKind::Var(var.clone()), *span)),
                                rhs: Box::new(end.clone()),
                            },
                            *span,
                        ));
                    }
                }
                emit_monotone_invs(&format!("{}::for({})", fn_name, var), body, &tracked_vars, &lenv, *span, out);
                // Havoc mutated vars after the loop so later loops stay sound.
                for (name, _, _, _) in &mut tracked_vars {
                    if block_mutates(body, name) {
                        env.intervals.remove(name);
                    }
                }
            }
            Stmt::While { cond, inv: None, body, span } => {
                let mut lenv = env.clone();
                lenv.assume(cond);
                emit_monotone_invs(&format!("{}::while", fn_name), body, &tracked_vars, &lenv, *span, out);
                for (name, _, _, _) in &mut tracked_vars {
                    if block_mutates(body, name) {
                        env.intervals.remove(name);
                    }
                }
            }
            _ => {}
        }
    }
}

fn emit_monotone_invs(
    target: &str,
    body: &Block,
    tracked_vars: &[(String, Expr, bool, bool)],
    lenv: &Env,
    span: Span,
    out: &mut Vec<InferredContract>,
) {
    for (acc, init_expr, is_nonneg, is_int) in tracked_vars {
        match classify_monotone_update(body, acc, lenv) {
            Some(MonotoneDir::Inc) => {
                let init_s = format_expr_str(init_expr);
                if *is_nonneg && init_s == "0" {
                    out.push(InferredContract {
                        target: target.into(),
                        kind: "loop_inv",
                        formula: format!("{} >= 0", acc),
                        method: "InductiveAccumulator",
                        span,
                    });
                } else {
                    out.push(InferredContract {
                        target: target.into(),
                        kind: "loop_inv",
                        formula: format!("{} >= {}", acc, init_s),
                        method: "InductiveMonotoneInc",
                        span,
                    });
                }
            }
            Some(MonotoneDir::Dec(unit_step)) => {
                let init_s = format_expr_str(init_expr);
                out.push(InferredContract {
                    target: target.into(),
                    kind: "loop_inv",
                    formula: format!("{} <= {}", acc, init_s),
                    method: "InductiveMonotoneDec",
                    span,
                });
                if *is_nonneg && *is_int && unit_step {
                    let stays_nonneg = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new(Expr::new(
                                ExprKind::Binary {
                                    op: BinOp::Sub,
                                    lhs: Box::new(Expr::new(ExprKind::Var(acc.clone()), span)),
                                    rhs: Box::new(Expr::new(ExprKind::Int(1, None), span)),
                                },
                                span,
                            )),
                            rhs: Box::new(Expr::new(ExprKind::Int(0, None), span)),
                        },
                        span,
                    );
                    if prove_expr(&stays_nonneg, lenv, "dec>=0").status == ProofStatus::Proved {
                        out.push(InferredContract {
                            target: target.into(),
                            kind: "loop_inv",
                            formula: format!("{} >= 0", acc),
                            method: "InductiveCountdown",
                            span,
                        });
                    }
                }
            }
            None => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MonotoneDir {
    Inc,
    Dec(bool), // true if every decrement is by exact integer 1
}

fn block_mutates(body: &Block, var: &str) -> bool {
    body.stmts.iter().any(|s| match s {
        Stmt::Assign { name, .. } => name == var,
        Stmt::For { body, .. } | Stmt::While { body, .. } => block_mutates(body, var),
        Stmt::Expr { expr, .. } => match &expr.kind {
            ExprKind::If { then_br, else_br, .. } => block_mutates(then_br, var) || else_br.as_ref().map(|e| block_mutates(e, var)).unwrap_or(false),
            ExprKind::Block(inner) => block_mutates(inner, var),
            _ => false,
        },
        _ => false,
    })
}

fn classify_monotone_update(body: &Block, var: &str, env: &Env) -> Option<MonotoneDir> {
    let mut dir: Option<MonotoneDir> = None;
    fn walk(b: &Block, var: &str, env: &Env, dir: &mut Option<MonotoneDir>) -> bool {
        for s in &b.stmts {
            match s {
                Stmt::Assign { name, index, field, value, span } if name == var => {
                    if index.is_some() || field.is_some() {
                        return false;
                    }
                    let (step_dir, delta) = match &value.kind {
                        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
                            let inc = match (&lhs.kind, &rhs.kind) {
                                (ExprKind::Var(lv), _) if lv == var => rhs.as_ref(),
                                (_, ExprKind::Var(rv)) if rv == var => lhs.as_ref(),
                                _ => return false,
                            };
                            (MonotoneDir::Inc, inc)
                        }
                        ExprKind::Binary { op: BinOp::Sub, lhs, rhs } => {
                            if !matches!(&lhs.kind, ExprKind::Var(lv) if lv == var) {
                                return false;
                            }
                            let is_one = matches!(rhs.kind, ExprKind::Int(1, None));
                            (MonotoneDir::Dec(is_one), rhs.as_ref())
                        }
                        _ => return false,
                    };
                    let ge0 = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new(delta.clone()),
                            rhs: Box::new(Expr::new(ExprKind::Int(0, None), *span)),
                        },
                        *span,
                    );
                    if prove_expr(&ge0, env, "delta>=0").status != ProofStatus::Proved {
                        return false;
                    }
                    *dir = match (*dir, step_dir) {
                        (None, d) => Some(d),
                        (Some(MonotoneDir::Inc), MonotoneDir::Inc) => Some(MonotoneDir::Inc),
                        (Some(MonotoneDir::Dec(a)), MonotoneDir::Dec(b)) => Some(MonotoneDir::Dec(a && b)),
                        _ => return false,
                    };
                }
                Stmt::For { body, .. } | Stmt::While { body, .. } => {
                    if !walk(body, var, env, dir) { return false; }
                }
                Stmt::Expr { expr, .. } => match &expr.kind {
                    ExprKind::If { then_br, else_br, .. } => {
                        if !walk(then_br, var, env, dir) { return false; }
                        if let Some(el) = else_br {
                            if !walk(el, var, env, dir) { return false; }
                        }
                    }
                    ExprKind::Block(inner) => {
                        if !walk(inner, var, env, dir) { return false; }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        true
    }
    if walk(body, var, env, &mut dir) { dir } else { None }
}

/// Decidable bounded integer quantifier check (`forall` / `exists` over `[lo, hi]`).
pub fn check_bounded_quantifier(
    var: &str,
    lo: i64,
    hi: i64,
    inclusive: bool,
    is_exists: bool,
    body: &Expr,
    base_env: &Env,
) -> ProofRecord {
    let end = if inclusive { hi } else { hi.saturating_sub(1) };
    let count = (end as i128) - (lo as i128) + 1;
    if count <= 0 {
        return ProofRecord {
            label: format!("{} {} in {}..{}", if is_exists { "exists" } else { "forall" }, var, lo, hi),
            status: if is_exists { ProofStatus::Refuted } else { ProofStatus::Proved },
            method: "BoundedQuantifier",
            span: body.span,
            detail: "empty domain".into(),
        };
    }
    if count > 10_000 {
        return ProofRecord {
            label: format!("{} {} in {}..{}", if is_exists { "exists" } else { "forall" }, var, lo, hi),
            status: ProofStatus::Unproved,
            method: "BoundedQuantifier",
            span: body.span,
            detail: format!("domain size {} exceeds cap 10000", count),
        };
    }
    for k in lo..=end {
        let mut env = base_env.clone();
        env.bind_interval(var, Interval::point(k as f64), true);
        let subst = subst_expr(body, var, &Expr::new(ExprKind::Int(k, None), body.span));
        let rec = prove_expr(&subst, &env, "quantifier body");
        if is_exists && rec.status == ProofStatus::Proved {
            return ProofRecord {
                label: format!("exists {} in {}..={}", var, lo, end),
                status: ProofStatus::Proved,
                method: "BoundedQuantifier",
                span: body.span,
                detail: format!("witness {} = {}", var, k),
            };
        }
        if !is_exists && rec.status == ProofStatus::Refuted {
            return ProofRecord {
                label: format!("forall {} in {}..={}", var, lo, end),
                status: ProofStatus::Refuted,
                method: "BoundedQuantifier",
                span: body.span,
                detail: format!("counterexample {} = {}", var, k),
            };
        }
        if rec.status == ProofStatus::Unproved {
            return ProofRecord {
                label: format!("{} {} in {}..={}", if is_exists { "exists" } else { "forall" }, var, lo, end),
                status: ProofStatus::Unproved,
                method: "BoundedQuantifier",
                span: body.span,
                detail: format!("undecided at {} = {}", var, k),
            };
        }
    }
    ProofRecord {
        label: format!("{} {} in {}..={}", if is_exists { "exists" } else { "forall" }, var, lo, end),
        status: if is_exists { ProofStatus::Refuted } else { ProofStatus::Proved },
        method: "BoundedQuantifier",
        span: body.span,
        detail: if is_exists { "no witness in range".into() } else { format!("verified all {} integer instance(s)", count) },
    }
}

/// Verify independent `prove` theorems in parallel using `std::thread::scope`, preserving
/// exact deterministic output order matching `verify_program`.
pub fn verify_program_parallel(prog: &Program) -> VerificationReport {
    let proves: Vec<&ProveDecl> = prog.items.iter().filter_map(|i| match i { Item::Prove(p) => Some(p), _ => None }).collect();
    if proves.len() < 4 {
        return verify_program(prog);
    }
    // Check non-prove items normally on main thread, and check standalone `prove` items in parallel
    let non_prove = Program {
        items: prog.items.iter().filter(|i| !matches!(i, Item::Prove(_))).cloned().collect(),
    };
    let mut base_report = verify_program(&non_prove);
    let prove_results = crate::stdlib::par_map(&proves, 8, |p| {
        let mini = Program { items: vec![Item::Prove((*p).clone())] };
        verify_program(&mini)
    });
    for pr in prove_results {
        base_report.diagnostics.extend(pr.diagnostics);
        base_report.proofs.extend(pr.proofs);
    }
    base_report
}

/// Structure a `ProofRecord` counterexample into actionable JSON for LLM repair loops.
pub fn counterexample_json(p: &ProofRecord) -> Json {
    let hint = if p.label.contains("div-by-zero") {
        "Add precondition or refinement `b != 0` / `int[1..]`."
    } else if p.label.contains("sqrt domain") {
        "Constrain radicand with `x >= 0` or `float[0..]`."
    } else if p.label.contains("postcondition") || p.label.contains("return") {
        "Check every `return` branch and tail expression against the declared `post` or return range."
    } else if p.label.contains("invariant") {
        "Ensure loop invariant holds at entry AND is preserved by one arbitrary iteration."
    } else if p.label.contains("totality") {
        "Ensure recursion decreases a non-negative integer measure strictly and has no mutual cycle."
    } else {
        "Strengthen preconditions/bounds or fix the formula."
    };
    let status = match p.status {
        ProofStatus::Proved => "PROVED",
        ProofStatus::Refuted => "REFUTED",
        ProofStatus::Unproved => "UNPROVED",
    };
    Json::obj(vec![
        ("label", Json::s(&p.label)),
        ("status", Json::s(status)),
        ("method", Json::s(p.method)),
        ("line", Json::Num(p.span.line as f64)),
        ("col", Json::Num(p.span.col as f64)),
        ("detail", Json::s(&p.detail)),
        ("repair_hint", Json::s(hint)),
    ])
}

/// Emit tamper-evident `@ALEPH-CERT-1` SHA-256-chained proof certificate JSON.
pub fn emit_proof_certificate(src: &str, report: &VerificationReport) -> Json {
    let source_hash = sha256_hex(src.as_bytes());
    let mut entry_hashes = Vec::new();
    let mut entries = Vec::new();
    for (idx, p) in report.proofs.iter().enumerate() {
        let st = match p.status {
            ProofStatus::Proved => "PROVED",
            ProofStatus::Refuted => "REFUTED",
            ProofStatus::Unproved => "UNPROVED",
        };
        let payload = format!("{}|{}|{}|{}|{}|{}|{}", source_hash, idx, p.label, st, p.method, p.span, p.detail);
        let eh = sha256_hex(payload.as_bytes());
        entry_hashes.push(eh.clone());
        entries.push(Json::obj(vec![
            ("id", Json::Num(idx as f64)),
            ("label", Json::s(&p.label)),
            ("status", Json::s(st)),
            ("method", Json::s(p.method)),
            ("span", Json::s(p.span.to_string())),
            ("detail", Json::s(&p.detail)),
            ("entry_sha256", Json::s(eh)),
        ]));
    }
    let bundle_input = format!("@ALEPH-CERT-1|{}|{}|{}", source_hash, report.diagnostics.len(), entry_hashes.join(","));
    let bundle_sha256 = sha256_hex(bundle_input.as_bytes());
    Json::obj(vec![
        ("format", Json::s("@ALEPH-CERT-1")),
        ("source_sha256", Json::s(source_hash)),
        ("diagnostics_count", Json::Num(report.diagnostics.len() as f64)),
        ("proved", Json::Num(report.proved_count() as f64)),
        ("refuted", Json::Num(report.refuted_count() as f64)),
        ("unproved", Json::Num(report.unproved_count() as f64)),
        ("obligations", Json::Arr(entries)),
        ("bundle_sha256", Json::s(bundle_sha256)),
    ])
}

/// Independently verify an `@ALEPH-CERT-1` certificate JSON (and optional original source).
pub fn verify_proof_certificate(cert_json: &str, src_opt: Option<&str>) -> Result<String, String> {
    let doc = parse_json(cert_json).map_err(|e| format!("invalid certificate JSON: {}", e))?;
    if doc.get("format").and_then(|v| v.as_str()) != Some("@ALEPH-CERT-1") {
        return Err("missing or unsupported certificate format (expected @ALEPH-CERT-1)".into());
    }
    let source_hash = doc.get("source_sha256").and_then(|v| v.as_str()).ok_or("missing source_sha256")?;
    if let Some(src) = src_opt {
        let actual = sha256_hex(src.as_bytes());
        if actual != source_hash {
            return Err(format!("source hash mismatch: cert={}, actual={}", source_hash, actual));
        }
    }
    let diag_count = doc.get("diagnostics_count").and_then(|v| v.as_f64()).ok_or("missing diagnostics_count")? as usize;
    let obligations = doc.get("obligations").and_then(|v| v.as_arr()).ok_or("missing obligations array")?;
    let mut hashes = Vec::with_capacity(obligations.len());
    let (mut proved, mut refuted, mut unproved) = (0usize, 0usize, 0usize);
    for (idx, ob) in obligations.iter().enumerate() {
        let id = ob.get("id").and_then(|v| v.as_f64()).ok_or("missing id")? as usize;
        if id != idx { return Err(format!("obligation id sequence mismatch at {}", idx)); }
        let label = ob.get("label").and_then(|v| v.as_str()).ok_or("missing label")?;
        let status = ob.get("status").and_then(|v| v.as_str()).ok_or("missing status")?;
        let method = ob.get("method").and_then(|v| v.as_str()).ok_or("missing method")?;
        let span = ob.get("span").and_then(|v| v.as_str()).ok_or("missing span")?;
        let detail = ob.get("detail").and_then(|v| v.as_str()).ok_or("missing detail")?;
        let recorded = ob.get("entry_sha256").and_then(|v| v.as_str()).ok_or("missing entry_sha256")?;
        let payload = format!("{}|{}|{}|{}|{}|{}|{}", source_hash, idx, label, status, method, span, detail);
        let computed = sha256_hex(payload.as_bytes());
        if computed != recorded {
            return Err(format!("tampered entry #{} ('{}'): hash mismatch", idx, label));
        }
        match status {
            "PROVED" => proved += 1,
            "REFUTED" => refuted += 1,
            "UNPROVED" => unproved += 1,
            other => return Err(format!("invalid status '{}'", other)),
        }
        hashes.push(computed);
    }
    if let Some(p_rec) = doc.get("proved").and_then(|v| v.as_f64()) {
        if p_rec as usize != proved {
            return Err(format!("tampered certificate: proved count mismatch (recorded={}, actual={})", p_rec as usize, proved));
        }
    }
    if let Some(r_rec) = doc.get("refuted").and_then(|v| v.as_f64()) {
        if r_rec as usize != refuted {
            return Err(format!("tampered certificate: refuted count mismatch (recorded={}, actual={})", r_rec as usize, refuted));
        }
    }
    if let Some(u_rec) = doc.get("unproved").and_then(|v| v.as_f64()) {
        if u_rec as usize != unproved {
            return Err(format!("tampered certificate: unproved count mismatch (recorded={}, actual={})", u_rec as usize, unproved));
        }
    }
    let expected_bundle = doc.get("bundle_sha256").and_then(|v| v.as_str()).ok_or("missing bundle_sha256")?;
    let bundle_input = format!("@ALEPH-CERT-1|{}|{}|{}", source_hash, diag_count, hashes.join(","));
    let actual_bundle = sha256_hex(bundle_input.as_bytes());
    if actual_bundle != expected_bundle {
        return Err("tampered certificate: bundle_sha256 mismatch".into());
    }
    Ok(format!(
        "CERT_VALID @ALEPH-CERT-1 | proved={} refuted={} unproved={} diagnostics={} | bundle={}",
        proved, refuted, unproved, diag_count, &actual_bundle[..16]
    ))
}
