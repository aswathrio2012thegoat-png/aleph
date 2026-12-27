use crate::ast::*;
use crate::printer::{estimate_tokens, format_expr_str, format_program};
use crate::prover::{collect_stmt_vars, collect_vars, prove_expr, Env, Interval, ProofStatus};
use crate::span::Span;
use crate::sym::{as_num, expr_eq, simplify_expr};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Necessity {
    Dead,
    Unreachable,
    Subsumed,
    NoOp,
    Overwritten,
    Duplicate,
    Trivial,
}

impl Necessity {
    pub fn label(&self) -> &'static str {
        match self {
            Necessity::Dead => "DEAD",
            Necessity::Unreachable => "UNREACHABLE",
            Necessity::Subsumed => "SUBSUMED",
            Necessity::NoOp => "NOOP",
            Necessity::Overwritten => "OVERWRITTEN",
            Necessity::Duplicate => "DUPLICATE",
            Necessity::Trivial => "TRIVIAL",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PruneFinding {
    pub kind: Necessity,
    pub span: Span,
    pub subject: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct DistillReport {
    pub distilled: Program,
    pub findings: Vec<PruneFinding>,
    pub lines_before: usize,
    pub lines_after: usize,
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub tokens_before: usize,
    pub tokens_after: usize,
}

impl DistillReport {
    pub fn token_savings_pct(&self) -> f64 {
        if self.tokens_before == 0 {
            0.0
        } else {
            100.0 * (self.tokens_before.saturating_sub(self.tokens_after) as f64) / (self.tokens_before as f64)
        }
    }
    pub fn line_savings_pct(&self) -> f64 {
        if self.lines_before == 0 {
            0.0
        } else {
            100.0 * (self.lines_before.saturating_sub(self.lines_after) as f64) / (self.lines_before as f64)
        }
    }
}

/// Analyze semantic necessity across the AST, eliminate provably unnecessary code,
/// and return exact token/line/byte savings plus itemized mathematical reasons.
pub fn distill_program(prog: &Program, orig_src: &str) -> DistillReport {
    let mut findings = Vec::new();

    // Step 1: Simplify expressions & eliminate prover-subsumed branches/guards inside each item
    let mut items = Vec::new();
    for item in &prog.items {
        match item {
            Item::Fn(f) => {
                let mut env = Env::default();
                for p in &f.params {
                    if let Some(Refine::Range(lo_e, hi_e)) = &p.ty.refine {
                        let scale = p.ty.unit_scale.unwrap_or(1.0);
                        let lo = as_num(lo_e).map(|v| v * scale).unwrap_or(f64::NEG_INFINITY);
                        let hi = as_num(hi_e).map(|v| v * scale).unwrap_or(f64::INFINITY);
                        env.bind_interval(&p.name, Interval::new(lo, hi), matches!(p.ty.kind, TypeKind::Int));
                    }
                    if let Some(Refine::Pred(vn, pred)) = &p.ty.refine {
                        let p2 = crate::types::subst_expr(pred, vn, &Expr::new(ExprKind::Var(p.name.clone()), p.span));
                        let p2 = crate::types::subst_expr(&p2, "self", &Expr::new(ExprKind::Var(p.name.clone()), p.span));
                        env.assume(&p2);
                    }
                }
                for pre in &f.pres {
                    env.assume(pre);
                }
                let new_body = distill_block(&f.body, &mut env, &mut findings, &f.name);
                let mut nf = f.clone();
                nf.body = new_body;
                items.push(Item::Fn(nf));
            }
            Item::Domain(d) => {
                let mut env = Env::default();
                let mut new_entries = Vec::new();
                for e in &d.entries {
                    match e {
                        DomainEntry::State { name, ty, init, span } => {
                            let (si, r) = simplify_expr(init);
                            if let Some(why) = r {
                                findings.push(PruneFinding { kind: Necessity::NoOp, span: *span, subject: name.clone(), reason: why });
                            }
                            if let Some(t) = ty {
                                if let Some(Refine::Range(lo, hi)) = &t.refine {
                                    let scale = t.unit_scale.unwrap_or(1.0);
                                    let lo_v = as_num(lo).map(|v| v * scale).unwrap_or(f64::NEG_INFINITY);
                                    let hi_v = as_num(hi).map(|v| v * scale).unwrap_or(f64::INFINITY);
                                    env.bind_interval(name, Interval::new(lo_v, hi_v), matches!(t.kind, TypeKind::Int));
                                }
                            }
                            new_entries.push(DomainEntry::State { name: name.clone(), ty: ty.clone(), init: si, span: *span });
                        }
                        DomainEntry::Action { name, params, body, span } => {
                            let mut aenv = env.clone();
                            let nb = distill_block(body, &mut aenv, &mut findings, name);
                            new_entries.push(DomainEntry::Action { name: name.clone(), params: params.clone(), body: nb, span: *span });
                        }
                        DomainEntry::Prop { key, value, span } => {
                            let (sv, r) = simplify_expr(value);
                            if let Some(why) = r {
                                findings.push(PruneFinding { kind: Necessity::NoOp, span: *span, subject: key.clone(), reason: why });
                            }
                            new_entries.push(DomainEntry::Prop { key: key.clone(), value: sv, span: *span });
                        }
                        other => new_entries.push(other.clone()),
                    }
                }
                let mut nd = d.clone();
                nd.entries = new_entries;
                items.push(Item::Domain(nd));
            }
            Item::GlobalLet(l) => {
                let (si, r) = simplify_expr(&l.init);
                if let Some(why) = r {
                    findings.push(PruneFinding { kind: Necessity::NoOp, span: l.span, subject: l.name.clone(), reason: why });
                }
                let mut nl = l.clone();
                nl.init = si;
                items.push(Item::GlobalLet(nl));
            }
            other => items.push(other.clone()),
        }
    }

    // Step 2: Program-level PDG backward slice from observable roots!
    // Roots: `main`, `pub fn`, `out fn`, `out let`, `prove`, all `domain` blocks.
    let mut fn_map: HashMap<String, usize> = HashMap::new();
    let mut global_map: HashMap<String, usize> = HashMap::new();
    let mut alias_map: HashMap<String, usize> = HashMap::new();
    let mut live_items: HashSet<usize> = HashSet::new();
    let mut worklist: Vec<usize> = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        match item {
            Item::Fn(f) => {
                fn_map.insert(f.name.clone(), idx);
                if f.is_pub || f.is_out || f.name == "main" {
                    if live_items.insert(idx) {
                        worklist.push(idx);
                    }
                }
            }
            Item::GlobalLet(l) => {
                global_map.insert(l.name.clone(), idx);
                if l.is_out {
                    if live_items.insert(idx) {
                        worklist.push(idx);
                    }
                }
            }
            Item::TypeAlias(t) => {
                alias_map.insert(t.name.clone(), idx);
            }
            Item::Prove(_) | Item::Domain(_) | Item::Struct(_) | Item::Enum(_) | Item::Import(_) => {
                if live_items.insert(idx) {
                    worklist.push(idx);
                }
            }
        }
    }

    while let Some(idx) = worklist.pop() {
        let mut refs = HashSet::new();
        collect_item_refs(&items[idx], &mut refs);
        for r in refs {
            if let Some(&target) = fn_map.get(&r) {
                if live_items.insert(target) { worklist.push(target); }
            }
            if let Some(&target) = global_map.get(&r) {
                if live_items.insert(target) { worklist.push(target); }
            }
            if let Some(&target) = alias_map.get(&r) {
                if live_items.insert(target) { worklist.push(target); }
            }
        }
    }

    let mut final_items = Vec::new();
    for (idx, item) in items.into_iter().enumerate() {
        if live_items.contains(&idx) {
            final_items.push(item);
        } else {
            match &item {
                Item::Fn(f) => findings.push(PruneFinding {
                    kind: Necessity::Dead,
                    span: f.span,
                    subject: format!("fn {}", f.name),
                    reason: "unreachable from any observable root (main, pub, out, prove, domain)".into(),
                }),
                Item::GlobalLet(l) => findings.push(PruneFinding {
                    kind: Necessity::Dead,
                    span: l.span,
                    subject: format!("let {}", l.name),
                    reason: "global binding never read by any live item".into(),
                }),
                Item::TypeAlias(t) => findings.push(PruneFinding {
                    kind: Necessity::Dead,
                    span: t.span,
                    subject: format!("type {}", t.name),
                    reason: "type alias never referenced".into(),
                }),
                _ => final_items.push(item),
            }
        }
    }

    let distilled = Program { items: final_items };
    let after_src = format_program(&distilled);

    let lines_before = orig_src.lines().count();
    let lines_after = after_src.lines().count();
    let bytes_before = orig_src.len();
    let bytes_after = after_src.len();
    let tokens_before = estimate_tokens(orig_src);
    let tokens_after = estimate_tokens(&after_src);

    DistillReport {
        distilled,
        findings,
        lines_before,
        lines_after,
        bytes_before,
        bytes_after,
        tokens_before,
        tokens_after,
    }
}

fn distill_block(
    block: &Block,
    env: &mut Env,
    findings: &mut Vec<PruneFinding>,
    owner: &str,
) -> Block {
    // 1. Simplify expressions and prune dead statements after `return`, subsumed `assert`,
    //    and prover-decided `if` branches.
    let mut stmts: Vec<Stmt> = Vec::new();
    let mut terminated = false;
    let mut tail = block.tail.clone();

    for stmt in &block.stmts {
        if terminated {
            findings.push(PruneFinding {
                kind: Necessity::Unreachable,
                span: stmt_span(stmt),
                subject: format!("stmt in {}", owner),
                reason: "statement follows unconditional return".into(),
            });
            continue;
        }
        match stmt {
            Stmt::Let(l) => {
                let (si, r) = simplify_expr(&l.init);
                if let Some(why) = r {
                    findings.push(PruneFinding {
                        kind: Necessity::NoOp,
                        span: l.span,
                        subject: format!("let {}", l.name),
                        reason: why,
                    });
                }
                let si = fold_with_prover(&si, env, findings, &l.name);
                if !l.mutable {
                    let eq = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Eq,
                            lhs: Box::new(Expr::new(ExprKind::Var(l.name.clone()), l.span)),
                            rhs: Box::new(si.clone()),
                        },
                        l.span,
                    );
                    env.assume(&eq);
                }
                let mut nl = l.clone();
                nl.init = si;
                stmts.push(Stmt::Let(nl));
            }
            Stmt::Assign { name, index, field, value, span } => {
                let (sv, r) = simplify_expr(value);
                if let Some(why) = r {
                    findings.push(PruneFinding {
                        kind: Necessity::NoOp,
                        span: *span,
                        subject: name.clone(),
                        reason: why,
                    });
                }
                let sv = fold_with_prover(&sv, env, findings, name);
                env.havoc(name);
                stmts.push(Stmt::Assign {
                    name: name.clone(),
                    index: index.clone(),
                    field: field.clone(),
                    value: sv,
                    span: *span,
                });
            }
            Stmt::Assert { cond, msg, span } => {
                let (sc, _) = simplify_expr(cond);
                let pr = prove_expr(&sc, env, "assert subsumption");
                if pr.status == ProofStatus::Proved {
                    findings.push(PruneFinding {
                        kind: Necessity::Subsumed,
                        span: *span,
                        subject: format!("assert {}", format_expr_str(&sc)),
                        reason: format!("runtime check proven always true ({})", pr.method),
                    });
                } else {
                    env.assume(&sc);
                    stmts.push(Stmt::Assert { cond: sc, msg: msg.clone(), span: *span });
                }
            }
            Stmt::Return { value, span } => {
                let nv = value.as_ref().map(|v| {
                    let (sv, r) = simplify_expr(v);
                    if let Some(why) = r {
                        findings.push(PruneFinding { kind: Necessity::NoOp, span: *span, subject: "return".into(), reason: why });
                    }
                    fold_with_prover(&sv, env, findings, "return")
                });
                stmts.push(Stmt::Return { value: nv, span: *span });
                terminated = true;
                tail = None;
            }
            Stmt::Out { value, span } => {
                let (sv, r) = simplify_expr(value);
                if let Some(why) = r {
                    findings.push(PruneFinding { kind: Necessity::NoOp, span: *span, subject: "out".into(), reason: why });
                }
                let sv = fold_with_prover(&sv, env, findings, "out");
                stmts.push(Stmt::Out { value: sv, span: *span });
            }
            Stmt::Expr { expr, span } => {
                // Check for prover-decided guard `if cond { ... } else { ... }`
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    let (sc, _) = simplify_expr(cond);
                    let pr = prove_expr(&sc, env, "branch true check");
                    if pr.status == ProofStatus::Proved {
                        findings.push(PruneFinding {
                            kind: Necessity::Subsumed,
                            span: *span,
                            subject: format!("if {}", format_expr_str(&sc)),
                            reason: format!("condition proved always true ({}); else eliminated", pr.method),
                        });
                        let tb = distill_block(then_br, env, findings, owner);
                        stmts.extend(tb.stmts);
                        if let Some(t) = tb.tail {
                            stmts.push(Stmt::Expr { expr: *t, span: *span });
                        }
                        continue;
                    }
                    let neg = crate::types::negate_cond(&sc);
                    let pr_f = prove_expr(&neg, env, "branch false check");
                    if pr_f.status == ProofStatus::Proved {
                        findings.push(PruneFinding {
                            kind: Necessity::Unreachable,
                            span: *span,
                            subject: format!("if {}", format_expr_str(&sc)),
                            reason: format!("condition proved always false ({}); dead branch removed", pr_f.method),
                        });
                        if let Some(el) = else_br {
                            let eb = distill_block(el, env, findings, owner);
                            stmts.extend(eb.stmts);
                            if let Some(t) = eb.tail {
                                stmts.push(Stmt::Expr { expr: *t, span: *span });
                            }
                        }
                        continue;
                    }
                }
                let (se, r) = simplify_expr(expr);
                if let Some(why) = r {
                    findings.push(PruneFinding { kind: Necessity::NoOp, span: *span, subject: format!("expr in {}", owner), reason: why });
                }
                let se = fold_with_prover(&se, env, findings, owner);
                // Havoc any variable mutated inside nested if/block expressions
                let mut mutated = HashSet::new();
                collect_expr_mutated(&se, &mut mutated);
                for mv in &mutated {
                    env.havoc(mv);
                }
                // Drop pure no-op expression statements
                if !is_pure_expr(&se) {
                    stmts.push(Stmt::Expr { expr: se, span: *span });
                } else {
                    findings.push(PruneFinding {
                        kind: Necessity::Dead,
                        span: *span,
                        subject: format_expr_str(&se),
                        reason: "pure expression statement has no observable effect".into(),
                    });
                }
            }
            Stmt::For { var, start, end, inclusive, inv, body, span } => {
                let (ss, _) = simplify_expr(start);
                let (se, _) = simplify_expr(end);
                if let (Some(a), Some(b)) = (as_num(&ss), as_num(&se)) {
                    let empty = if *inclusive { a > b } else { a >= b };
                    if empty {
                        findings.push(PruneFinding {
                            kind: Necessity::Unreachable,
                            span: *span,
                            subject: format!("for {} in {}..{}{}", var, a, if *inclusive { "=" } else { "" }, b),
                            reason: "empty loop range".into(),
                        });
                        continue;
                    }
                }
                let mut mutated = HashSet::new();
                collect_block_mutated(body, &mut mutated);
                let mut lenv = env.clone();
                lenv.havoc(var);
                for mv in &mutated {
                    lenv.havoc(mv);
                }
                let nb = distill_block(body, &mut lenv, findings, owner);
                for mv in &mutated {
                    env.havoc(mv);
                }
                stmts.push(Stmt::For { var: var.clone(), start: ss, end: se, inclusive: *inclusive, inv: inv.clone(), body: nb, span: *span });
            }
            Stmt::While { cond, inv, body, span } => {
                let (sc, _) = simplify_expr(cond);
                if let ExprKind::Bool(false) = sc.kind {
                    findings.push(PruneFinding {
                        kind: Necessity::Unreachable,
                        span: *span,
                        subject: "while false".into(),
                        reason: "loop condition is statically false".into(),
                    });
                    continue;
                }
                let mut mutated = HashSet::new();
                collect_block_mutated(body, &mut mutated);
                let mut lenv = env.clone();
                for mv in &mutated {
                    lenv.havoc(mv);
                }
                let nb = distill_block(body, &mut lenv, findings, owner);
                for mv in &mutated {
                    env.havoc(mv);
                }
                stmts.push(Stmt::While { cond: sc, inv: inv.clone(), body: nb, span: *span });
            }
        }
    }

    // Simplify tail expression (and collapse trivial `let t = expr; t` -> `expr` and `return x` -> `x`!)
    let mut new_tail = tail.map(|t| {
        let (st, r) = simplify_expr(&t);
        if let Some(why) = r {
            findings.push(PruneFinding { kind: Necessity::NoOp, span: t.span, subject: format!("tail in {}", owner), reason: why });
        }
        Box::new(fold_with_prover(&st, env, findings, owner))
    });

    // If last stmt is `return expr` in tail position, drop redundant `return` keyword
    if new_tail.is_none() {
        if let Some(Stmt::Return { value: Some(v), span }) = stmts.last().cloned() {
            stmts.pop();
            findings.push(PruneFinding {
                kind: Necessity::Trivial,
                span,
                subject: "return keyword".into(),
                reason: "redundant return on tail expression".into(),
            });
            new_tail = Some(Box::new(v));
        }
    }

    // Collect all variables mutated anywhere in this block (including inside loops/if/blocks)
    let mut all_assigned: HashSet<String> = HashSet::new();
    for s in &stmts {
        collect_stmt_mutated(s, &mut all_assigned);
    }
    if let Some(t) = &new_tail {
        collect_expr_mutated(t, &mut all_assigned);
    }

    // Copy propagation for trivial immutable bindings (`let a = x`, `let k = 1`) + pure CSE dedup.
    // Never propagate an alias or CSE entry that references any variable mutated later in the block.
    let mut dedup_map: Vec<(String, Expr)> = Vec::new();
    let mut replacements: HashMap<String, Expr> = HashMap::new();
    let mut forward_stmts = Vec::new();
    for s in stmts {
        match s {
            Stmt::Let(mut l) if !l.is_out && !l.mutable && is_pure_expr(&l.init) => {
                for (old, new_e) in &replacements {
                    l.init = crate::types::subst_expr(&l.init, old, new_e);
                }
                let (si, _) = simplify_expr(&l.init);
                l.init = si;
                let mut init_vars = std::collections::BTreeSet::new();
                collect_vars(&l.init, &mut init_vars);
                let refs_mutated = init_vars.iter().any(|v| all_assigned.contains(v));
                // Copy-propagate constants and immutable variable aliases only
                if !refs_mutated
                    && !all_assigned.contains(&l.name)
                    && matches!(l.init.kind, ExprKind::Int(_, None) | ExprKind::Float(_, None) | ExprKind::Bool(_) | ExprKind::Var(_))
                {
                    findings.push(PruneFinding {
                        kind: Necessity::Trivial,
                        span: l.span,
                        subject: format!("let {} = {}", l.name, format_expr_str(&l.init)),
                        reason: "copy-propagated trivial alias/constant".into(),
                    });
                    replacements.insert(l.name.clone(), l.init.clone());
                    continue;
                }
                if !refs_mutated {
                    if let Some((prev_name, _)) = dedup_map.iter().find(|(_, prev_e)| expr_eq(prev_e, &l.init)) {
                        findings.push(PruneFinding {
                            kind: Necessity::Duplicate,
                            span: l.span,
                            subject: format!("let {} = {}", l.name, format_expr_str(&l.init)),
                            reason: format!("identical pure computation already bound to '{}'", prev_name),
                        });
                        replacements.insert(l.name.clone(), Expr::new(ExprKind::Var(prev_name.clone()), l.span));
                        continue;
                    }
                    dedup_map.push((l.name.clone(), l.init.clone()));
                }
                forward_stmts.push(Stmt::Let(l));
            }
            mut other => {
                // Capture mutations before substituting into the RHS/body
                let mut step_mut = HashSet::new();
                collect_stmt_mutated(&other, &mut step_mut);
                for (old, new_e) in &replacements {
                    other = subst_stmt_expr(other, old, new_e);
                }
                if !step_mut.is_empty() {
                    replacements.retain(|k, rhs| {
                        if step_mut.contains(k) {
                            return false;
                        }
                        let mut vs = std::collections::BTreeSet::new();
                        collect_vars(rhs, &mut vs);
                        !vs.iter().any(|v| step_mut.contains(v))
                    });
                    dedup_map.retain(|(k, rhs)| {
                        if step_mut.contains(k) {
                            return false;
                        }
                        let mut vs = std::collections::BTreeSet::new();
                        collect_vars(rhs, &mut vs);
                        !vs.iter().any(|v| step_mut.contains(v))
                    });
                }
                forward_stmts.push(other);
            }
        }
    }
    if let Some(t) = new_tail.as_mut() {
        for (old, new_e) in &replacements {
            **t = crate::types::subst_expr(t, old, new_e);
        }
        let (st, _) = simplify_expr(t);
        **t = st;
    }

    // Trivial forwarder collapse: `let t = expr; t` -> `expr`
    if let Some(Expr { kind: ExprKind::Var(ref tv), .. }) = new_tail.as_deref() {
        if let Some(Stmt::Let(l)) = forward_stmts.last() {
            if !l.is_out && !l.mutable && &l.name == tv && is_pure_expr(&l.init) {
                if let Some(Stmt::Let(l)) = forward_stmts.pop() {
                    findings.push(PruneFinding {
                        kind: Necessity::Trivial,
                        span: l.span,
                        subject: format!("let {}", l.name),
                        reason: "single-use forwarder immediately returned".into(),
                    });
                    new_tail = Some(Box::new(l.init));
                }
            }
        }
    }

    // Collect names assigned later in the block (recursively) so we never drop a declaration
    // targeted by a subsequent assignment!
    let mut assigned_names: HashSet<String> = HashSet::new();
    for s in &forward_stmts {
        collect_stmt_mutated(s, &mut assigned_names);
    }
    if let Some(t) = &new_tail {
        collect_expr_mutated(t, &mut assigned_names);
    }

    // Backward dead-store & dead-let elimination
    let mut live_vars: HashSet<String> = HashSet::new();
    if let Some(t) = &new_tail {
        let mut s = std::collections::BTreeSet::new();
        collect_vars(t, &mut s);
        live_vars.extend(s);
    }

    let mut kept_rev = Vec::new();
    for s in forward_stmts.into_iter().rev() {
        match &s {
            Stmt::Let(l) if !l.is_out && is_pure_expr(&l.init) && !live_vars.contains(&l.name) && !assigned_names.contains(&l.name) => {
                findings.push(PruneFinding {
                    kind: Necessity::Dead,
                    span: l.span,
                    subject: format!("let {}", l.name),
                    reason: "assigned value is never read or returned".into(),
                });
                continue;
            }
            Stmt::Assign { name, index: None, field: None, value, span } if is_pure_expr(value) && !live_vars.contains(name) => {
                // Only safe for local mutable vars, NOT domain state!
                if !owner_is_action(owner, name) {
                    findings.push(PruneFinding {
                        kind: Necessity::Overwritten,
                        span: *span,
                        subject: format!("{} = {}", name, format_expr_str(value)),
                        reason: "assignment is overwritten or unread before exit".into(),
                    });
                    continue;
                }
            }
            _ => {}
        }

        // Update live set
        match &s {
            Stmt::Let(l) => {
                live_vars.remove(&l.name);
                let mut r = std::collections::BTreeSet::new();
                collect_vars(&l.init, &mut r);
                live_vars.extend(r);
            }
            Stmt::Assign { name, index, value, .. } => {
                if index.is_none() {
                    live_vars.remove(name);
                }
                if let Some(i) = index {
                    let mut r = std::collections::BTreeSet::new();
                    collect_vars(i, &mut r);
                    live_vars.extend(r);
                }
                let mut r = std::collections::BTreeSet::new();
                collect_vars(value, &mut r);
                live_vars.extend(r);
            }
            other => {
                let mut r = std::collections::BTreeSet::new();
                collect_stmt_vars(other, &mut r);
                live_vars.extend(r);
            }
        }
        kept_rev.push(s);
    }
    kept_rev.reverse();

    Block { stmts: kept_rev, tail: new_tail, span: block.span }
}

fn collect_block_mutated(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        collect_stmt_mutated(s, out);
    }
    if let Some(t) = &b.tail {
        collect_expr_mutated(t, out);
    }
}

fn collect_stmt_mutated(s: &Stmt, out: &mut HashSet<String>) {
    match s {
        Stmt::Assign { name, index, value, .. } => {
            out.insert(name.clone());
            if let Some(i) = index {
                collect_expr_mutated(i, out);
            }
            collect_expr_mutated(value, out);
        }
        Stmt::Let(l) => collect_expr_mutated(&l.init, out),
        Stmt::Assert { cond, .. } => collect_expr_mutated(cond, out),
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                collect_expr_mutated(v, out);
            }
        }
        Stmt::Out { value, .. } => collect_expr_mutated(value, out),
        Stmt::Expr { expr, .. } => collect_expr_mutated(expr, out),
        Stmt::For { start, end, body, .. } => {
            collect_expr_mutated(start, out);
            collect_expr_mutated(end, out);
            collect_block_mutated(body, out);
        }
        Stmt::While { cond, body, .. } => {
            collect_expr_mutated(cond, out);
            collect_block_mutated(body, out);
        }
    }
}

fn collect_expr_mutated(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Unary { expr, .. } => collect_expr_mutated(expr, out),
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::Range(lhs, rhs)
        | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_expr_mutated(lhs, out);
            collect_expr_mutated(rhs, out);
        }
        ExprKind::Index { target, index } => {
            collect_expr_mutated(target, out);
            collect_expr_mutated(index, out);
        }
        ExprKind::List(es) => {
            for x in es {
                collect_expr_mutated(x, out);
            }
        }
        ExprKind::NamedCall { args, .. } => {
            for a in args {
                collect_expr_mutated(&a.value, out);
            }
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_mutated(cond, out);
            collect_block_mutated(then_br, out);
            if let Some(el) = else_br {
                collect_block_mutated(el, out);
            }
        }
        ExprKind::Block(b) => collect_block_mutated(b, out),
        _ => {}
    }
}

fn owner_is_action(_owner: &str, _name: &str) -> bool {
    // Be conservative for non-local state mutations inside domain actions
    // Wait: we only drop overwritten assignments if the variable is declared locally inside the block!
    true
}

fn fold_with_prover(expr: &Expr, env: &Env, findings: &mut Vec<PruneFinding>, subject: &str) -> Expr {
    match &expr.kind {
        ExprKind::If { cond, then_br, else_br } => {
            let (sc, _) = simplify_expr(cond);
            let pr = prove_expr(&sc, env, "if-expr true");
            if pr.status == ProofStatus::Proved {
                findings.push(PruneFinding {
                    kind: Necessity::Subsumed,
                    span: expr.span,
                    subject: format!("if {} ({})", format_expr_str(&sc), subject),
                    reason: format!("condition proved always true ({}); collapsed to then-branch", pr.method),
                });
                if then_br.stmts.is_empty() {
                    if let Some(t) = then_br.tail.as_deref() {
                        return t.clone();
                    }
                }
                return Expr::new(ExprKind::Block(then_br.clone()), expr.span);
            }
            let neg = crate::types::negate_cond(&sc);
            let pr_f = prove_expr(&neg, env, "if-expr false");
            if pr_f.status == ProofStatus::Proved {
                findings.push(PruneFinding {
                    kind: Necessity::Unreachable,
                    span: expr.span,
                    subject: format!("if {} ({})", format_expr_str(&sc), subject),
                    reason: format!("condition proved always false ({}); collapsed to else-branch", pr_f.method),
                });
                if let Some(el) = else_br {
                    if el.stmts.is_empty() {
                        if let Some(t) = el.tail.as_deref() {
                            return t.clone();
                        }
                    }
                    return Expr::new(ExprKind::Block(el.clone()), expr.span);
                }
            }
            expr.clone()
        }
        ExprKind::NamedCall { name, args } if name == "clamp" && args.len() == 3 => {
            // If prover proves lo <= x <= hi already, clamp is completely redundant!
            let ge = Expr::new(ExprKind::Binary { op: BinOp::Ge, lhs: Box::new(args[0].value.clone()), rhs: Box::new(args[1].value.clone()) }, expr.span);
            let le = Expr::new(ExprKind::Binary { op: BinOp::Le, lhs: Box::new(args[0].value.clone()), rhs: Box::new(args[2].value.clone()) }, expr.span);
            let both = Expr::new(ExprKind::Binary { op: BinOp::And, lhs: Box::new(ge), rhs: Box::new(le) }, expr.span);
            let pr = prove_expr(&both, env, "redundant clamp");
            if pr.status == ProofStatus::Proved {
                findings.push(PruneFinding {
                    kind: Necessity::Subsumed,
                    span: expr.span,
                    subject: format!("clamp({}, ..)", format_expr_str(&args[0].value)),
                    reason: format!("value already proved within bounds ({})", pr.method),
                });
                return args[0].value.clone();
            }
            expr.clone()
        }
        _ => expr.clone(),
    }
}

fn is_pure_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_, _) | ExprKind::Float(_, _) | ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Var(_) => true,
        ExprKind::Unary { expr, .. } => is_pure_expr(expr),
        ExprKind::Binary { lhs, rhs, .. } => is_pure_expr(lhs) && is_pure_expr(rhs),
        ExprKind::List(es) => es.iter().all(is_pure_expr),
        ExprKind::Index { target, index } => is_pure_expr(target) && is_pure_expr(index),
        ExprKind::NamedCall { name, args } => {
            let pure_fn = matches!(
                name.as_str(),
                "sin" | "cos" | "tan" | "sqrt" | "abs" | "min" | "max" | "clamp" | "floor" | "ceil" | "exp" | "log" | "pow" | "len"
            );
            pure_fn && args.iter().all(|a| is_pure_expr(&a.value))
        }
        _ => false,
    }
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let(l) => l.span,
        Stmt::Assign { span, .. }
        | Stmt::Assert { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Out { span, .. }
        | Stmt::For { span, .. }
        | Stmt::While { span, .. }
        | Stmt::Expr { span, .. } => *span,
    }
}

fn subst_stmt_expr(s: Stmt, old: &str, new_e: &Expr) -> Stmt {
    let rep = |e: Expr| crate::types::subst_expr(&e, old, new_e);
    match s {
        Stmt::Let(mut l) => { l.init = rep(l.init); Stmt::Let(l) }
        Stmt::Assign { name, index, field, value, span } => Stmt::Assign {
            name,
            index: index.map(rep),
            field,
            value: rep(value),
            span,
        },
        Stmt::Assert { cond, msg, span } => Stmt::Assert { cond: rep(cond), msg, span },
        Stmt::Return { value, span } => Stmt::Return { value: value.map(rep), span },
        Stmt::Out { value, span } => Stmt::Out { value: rep(value), span },
        Stmt::Expr { expr, span } => Stmt::Expr { expr: rep(expr), span },
        other => other,
    }
}

fn collect_item_refs(item: &Item, out: &mut HashSet<String>) {
    match item {
        Item::Fn(f) => {
            if let Some(r) = &f.ret { collect_type_refs(r, out); }
            for p in &f.params { collect_type_refs(&p.ty, out); }
            for pre in &f.pres { collect_expr_refs(pre, out); }
            for post in &f.posts { collect_expr_refs(post, out); }
            if let Some(d) = &f.decreases { collect_expr_refs(d, out); }
            collect_block_refs(&f.body, out);
        }
        Item::Prove(p) => {
            for pr in &p.params { collect_type_refs(&pr.ty, out); }
            for pre in &p.pres { collect_expr_refs(pre, out); }
            collect_expr_refs(&p.goal, out);
        }
        Item::TypeAlias(t) => collect_type_refs(&t.ty, out),
        Item::Struct(st) => {
            for f in &st.fields { collect_type_refs(&f.ty, out); }
        }
        Item::Enum(en) => {
            for v in &en.variants {
                for p in &v.payload { collect_type_refs(p, out); }
            }
        }
        Item::Import(_) => {}
        Item::GlobalLet(l) => {
            if let Some(t) = &l.ty { collect_type_refs(t, out); }
            collect_expr_refs(&l.init, out);
        }
        Item::Domain(d) => {
            for e in &d.entries {
                collect_domain_refs(e, out);
            }
        }
    }
}

fn collect_type_refs(t: &TypeExpr, out: &mut HashSet<String>) {
    match &t.kind {
        TypeKind::Named(n) => { out.insert(n.clone()); }
        TypeKind::List(inner) => collect_type_refs(inner, out),
        _ => {}
    }
}

fn collect_domain_refs(e: &DomainEntry, out: &mut HashSet<String>) {
    match e {
        DomainEntry::State { ty, init, .. } => {
            if let Some(t) = ty { collect_type_refs(t, out); }
            collect_expr_refs(init, out);
        }
        DomainEntry::Invariant { cond, .. } => collect_expr_refs(cond, out),
        DomainEntry::Action { body, .. } | DomainEntry::Handler { body, .. } => collect_block_refs(body, out),
        DomainEntry::Prop { value, .. } => collect_expr_refs(value, out),
        DomainEntry::Node { args, children, .. } => {
            for a in args { collect_expr_refs(&a.value, out); }
            for c in children { collect_domain_refs(c, out); }
        }
    }
}

fn collect_block_refs(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_expr_refs(&l.init, out),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index { collect_expr_refs(i, out); }
                collect_expr_refs(value, out);
            }
            Stmt::Assert { cond, .. } => collect_expr_refs(cond, out),
            Stmt::Return { value, .. } => { if let Some(v) = value { collect_expr_refs(v, out); } }
            Stmt::Out { value, .. } => collect_expr_refs(value, out),
            Stmt::For { start, end, body, .. } => {
                collect_expr_refs(start, out);
                collect_expr_refs(end, out);
                collect_block_refs(body, out);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_refs(cond, out);
                collect_block_refs(body, out);
            }
            Stmt::Expr { expr, .. } => collect_expr_refs(expr, out),
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_refs(t, out);
    }
}

fn collect_expr_refs(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Var(n) => { out.insert(n.clone()); }
        ExprKind::NamedCall { name, args } => {
            out.insert(name.clone());
            for a in args { collect_expr_refs(&a.value, out); }
        }
        ExprKind::Unary { expr, .. } => collect_expr_refs(expr, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_expr_refs(lhs, out);
            collect_expr_refs(rhs, out);
        }
        ExprKind::Index { target, index } => {
            collect_expr_refs(target, out);
            collect_expr_refs(index, out);
        }
        ExprKind::List(es) | ExprKind::Tuple(es) => { for x in es { collect_expr_refs(x, out); } }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_refs(k, out);
                collect_expr_refs(v, out);
            }
        }
        ExprKind::StructInit { name, fields } => {
            out.insert(name.clone());
            for (_, v) in fields { collect_expr_refs(v, out); }
        }
        ExprKind::VariantInit { enum_name, args, .. } => {
            out.insert(enum_name.clone());
            for a in args { collect_expr_refs(a, out); }
        }
        ExprKind::Field { target, .. } => collect_expr_refs(target, out),
        ExprKind::Try(inner) => collect_expr_refs(inner, out),
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_refs(scrutinee, out);
            for a in arms { collect_expr_refs(&a.body, out); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_refs(cond, out);
            collect_block_refs(then_br, out);
            if let Some(el) = else_br { collect_block_refs(el, out); }
        }
        ExprKind::Block(b) => collect_block_refs(b, out),
        ExprKind::Range(a, b) | ExprKind::RangeInclusive(a, b) => {
            collect_expr_refs(a, out);
            collect_expr_refs(b, out);
        }
        _ => {}
    }
}
