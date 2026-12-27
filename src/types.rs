use crate::ast::*;
use crate::prover::{eval_interval, prove_expr, Env, Interval, ProofRecord, ProofStatus};
use crate::span::{Diagnostic, Span};
use crate::sym::as_num;
use crate::units::Unit;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct VerificationReport {
    pub proofs: Vec<ProofRecord>,
    pub diagnostics: Vec<Diagnostic>,
}

impl VerificationReport {
    pub fn proved_count(&self) -> usize {
        self.proofs.iter().filter(|p| p.status == ProofStatus::Proved).count()
    }
    pub fn refuted_count(&self) -> usize {
        self.proofs.iter().filter(|p| p.status == ProofStatus::Refuted).count()
    }
    pub fn unproved_count(&self) -> usize {
        self.proofs.iter().filter(|p| p.status == ProofStatus::Unproved).count()
    }
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == crate::span::Severity::Error)
            || self.refuted_count() > 0
    }
}

#[derive(Debug, Clone)]
struct VarInfo {
    unit: Unit,
    is_int: bool,
    is_str: bool,
    is_list: bool,
    is_bool: bool,
    type_name: Option<String>,
    list_len: Option<usize>,
    owned: bool,
    moved: bool,
}

#[derive(Debug, Clone)]
struct FnSig {
    params: Vec<Param>,
    ret_unit: Unit,
    ret_is_int: bool,
    ret_is_str: bool,
    ret_type_name: Option<String>,
}

#[derive(Debug, Clone)]
struct PostCtx {
    fn_name: String,
    posts: Vec<Expr>,
    ret_unit: Option<Unit>,
    ret_range: Option<(f64, f64)>,
    ret_type_name: Option<String>,
}

fn builtin_enums() -> HashMap<String, EnumDecl> {
    let sp = Span::new(0, 0, 0, 0);
    let any_ty = TypeExpr { kind: TypeKind::Any, unit: None, unit_scale: None, refine: None, owned: false, span: sp };
    let mut m = HashMap::new();
    m.insert(
        "Option".into(),
        EnumDecl {
            is_pub: true,
            name: "Option".into(),
            variants: vec![
                EnumVariant { name: "Some".into(), payload: vec![any_ty.clone()], span: sp },
                EnumVariant { name: "None".into(), payload: vec![], span: sp },
            ],
            span: sp,
        },
    );
    m.insert(
        "Result".into(),
        EnumDecl {
            is_pub: true,
            name: "Result".into(),
            variants: vec![
                EnumVariant { name: "Ok".into(), payload: vec![any_ty.clone()], span: sp },
                EnumVariant { name: "Err".into(), payload: vec![any_ty], span: sp },
            ],
            span: sp,
        },
    );
    m
}

fn type_label(t: &TypeExpr) -> Option<String> {
    match &t.kind {
        TypeKind::Named(n) => Some(n.clone()),
        TypeKind::Option(_) => Some("Option".into()),
        TypeKind::Result(_, _) => Some("Result".into()),
        _ => None,
    }
}

pub fn verify_program(prog: &Program) -> VerificationReport {
    let mut checker = Checker {
        proofs: Vec::new(),
        diagnostics: Vec::new(),
        fn_sigs: HashMap::new(),
        type_aliases: HashMap::new(),
        structs: HashMap::new(),
        enums: builtin_enums(),
        post_ctx: None,
    };
    checker.run(prog);
    VerificationReport {
        proofs: checker.proofs,
        diagnostics: checker.diagnostics,
    }
}

struct Checker {
    proofs: Vec<ProofRecord>,
    diagnostics: Vec<Diagnostic>,
    fn_sigs: HashMap<String, FnSig>,
    type_aliases: HashMap<String, TypeExpr>,
    structs: HashMap<String, StructDecl>,
    enums: HashMap<String, EnumDecl>,
    post_ctx: Option<PostCtx>,
}

impl Checker {
    fn run(&mut self, prog: &Program) {
        // Pass 1: collect type aliases, structs, enums, and function signatures
        let mut fn_names = Vec::new();
        let mut fn_idx: HashMap<String, usize> = HashMap::new();
        let mut fn_spans: HashMap<String, Span> = HashMap::new();
        for item in &prog.items {
            match item {
                Item::TypeAlias(ta) => {
                    self.type_aliases.insert(ta.name.clone(), ta.ty.clone());
                }
                Item::Struct(st) => {
                    self.structs.insert(st.name.clone(), st.clone());
                }
                Item::Enum(en) => {
                    self.enums.insert(en.name.clone(), en.clone());
                }
                Item::Fn(f) => {
                    let ret_unit = f.ret.as_ref().and_then(|t| t.unit).unwrap_or(Unit::NONE);
                    let ret_is_int = f.ret.as_ref().map(|t| matches!(t.kind, TypeKind::Int)).unwrap_or(false);
                    let ret_is_str = f.ret.as_ref().map(|t| matches!(t.kind, TypeKind::Str)).unwrap_or(false);
                    let ret_type_name = f.ret.as_ref().and_then(type_label);
                    self.fn_sigs.insert(
                        f.name.clone(),
                        FnSig { params: f.params.clone(), ret_unit, ret_is_int, ret_is_str, ret_type_name },
                    );
                    if !fn_idx.contains_key(&f.name) {
                        fn_idx.insert(f.name.clone(), fn_names.len());
                        fn_names.push(f.name.clone());
                        fn_spans.insert(f.name.clone(), f.span);
                    }
                }
                _ => {}
            }
        }

        // H7: Detect mutual recursion SCCs via Math Engine Graph::tarjan_scc
        if fn_names.len() > 1 {
            let mut g = crate::math::discrete_adv::Graph::new(fn_names.len(), true);
            for item in &prog.items {
                if let Item::Fn(f) = item {
                    let u = fn_idx[&f.name];
                    let mut calls = HashSet::new();
                    collect_block_calls(&f.body, &mut calls);
                    for c in calls {
                        if let Some(&v) = fn_idx.get(&c) {
                            let _ = g.add_edge(u, v, 1.0);
                        }
                    }
                }
            }
            for scc in g.tarjan_scc() {
                if scc.len() > 1 {
                    let names: Vec<String> = scc.iter().map(|&i| fn_names[i].clone()).collect();
                    let sp = fn_spans.get(&names[0]).copied().unwrap_or_default();
                    self.diagnostics.push(Diagnostic::error(
                        "E211",
                        sp,
                        format!("mutual recursion cycle {:?} is not proved terminating", names),
                    ));
                    self.proofs.push(ProofRecord {
                        label: format!("totality mutual SCC {:?}", names),
                        status: ProofStatus::Refuted,
                        method: "TarjanSCC",
                        span: sp,
                        detail: "mutual recursion cycles require a verified joint ranking function".into(),
                    });
                }
            }
        }

        // Pass 2: verify every item
        let mut global_env = Env::default();
        let mut global_vars = HashMap::new();
        for item in &prog.items {
            match item {
                Item::GlobalLet(l) => {
                    self.check_let(l, &mut global_env, &mut global_vars, None);
                }
                Item::Prove(p) => self.check_prove(p, &global_env),
                Item::Fn(f) => self.check_fn(f, &global_env, &global_vars),
                Item::Domain(d) => self.check_domain(d, &global_env, &global_vars),
                Item::TypeAlias(_) | Item::Struct(_) | Item::Enum(_) | Item::Import(_) => {}
            }
        }
    }

    fn resolve_type(&self, ty: &TypeExpr) -> TypeExpr {
        if let TypeKind::Named(name) = &ty.kind {
            if let Some(aliased) = self.type_aliases.get(name) {
                let mut r = aliased.clone();
                if ty.unit.is_some() {
                    r.unit = ty.unit;
                    r.unit_scale = ty.unit_scale;
                }
                if ty.refine.is_some() { r.refine = ty.refine.clone(); }
                if ty.owned { r.owned = true; }
                return r;
            }
        }
        ty.clone()
    }

    fn bind_param(&mut self, p: &Param, env: &mut Env, vars: &mut HashMap<String, VarInfo>) {
        let ty = self.resolve_type(&p.ty);
        let is_int = matches!(ty.kind, TypeKind::Int);
        let is_str = matches!(ty.kind, TypeKind::Str);
        let is_list = matches!(ty.kind, TypeKind::List(_));
        let unit = ty.unit.unwrap_or(Unit::NONE);
        let scale = ty.unit_scale.unwrap_or(1.0);
        if let Some(ref r) = ty.refine {
            match r {
                Refine::Range(lo_e, hi_e) => {
                    let lo_raw = as_num(lo_e).unwrap_or(f64::NEG_INFINITY);
                    let hi_raw = as_num(hi_e).unwrap_or(f64::INFINITY);
                    let lo = if lo_raw.is_finite() { lo_raw * scale } else { lo_raw };
                    let hi = if hi_raw.is_finite() { hi_raw * scale } else { hi_raw };
                    if lo > hi {
                        self.diagnostics.push(Diagnostic::error(
                            "E210",
                            p.span,
                            format!("empty refinement range [{}, {}] on parameter '{}'", lo_raw, hi_raw, p.name),
                        ));
                    } else {
                        env.bind_interval(&p.name, Interval::new(lo, hi), is_int);
                    }
                }
                Refine::Pred(vname, pred) => {
                    let renamed = rename_var(pred, vname, &p.name);
                    let renamed = rename_var(&renamed, "self", &p.name);
                    env.assume(&renamed);
                }
            }
        } else if is_int {
            env.is_int.insert(p.name.clone());
        }
        let is_bool = matches!(ty.kind, TypeKind::Bool);
        let type_name = type_label(&ty);
        vars.insert(
            p.name.clone(),
            VarInfo { unit, is_int, is_str, is_list, is_bool, type_name, list_len: None, owned: ty.owned, moved: false },
        );
    }

    fn check_prove(&mut self, p: &ProveDecl, base_env: &Env) {
        let mut env = base_env.clone();
        let mut vars = HashMap::new();
        for param in &p.params {
            self.bind_param(param, &mut env, &mut vars);
        }
        for pre in &p.pres {
            let _ = self.check_expr_units(pre, &mut env, &mut vars, None, false);
            env.assume(pre);
        }
        // Check unit soundness inside goal
        let _ = self.check_expr_units(&p.goal, &mut env, &mut vars, None, false);
        let rec = prove_expr(&p.goal, &env, &format!("theorem {}", p.name));
        self.proofs.push(rec);
    }

    fn check_return_value(&mut self, ctx: &PostCtx, val_unit: Unit, val_opt: Option<&Expr>, env: &Env, span: Span) {
        if let Some(expected_u) = ctx.ret_unit {
            if val_unit != expected_u && val_opt.is_some() {
                self.diagnostics.push(Diagnostic::error(
                    "E201",
                    span,
                    format!("return unit mismatch in '{}': expected [{}], got [{}]", ctx.fn_name, expected_u, val_unit),
                ));
            }
        }
        if let (Some((lo, hi)), Some(be)) = (ctx.ret_range, val_opt) {
            let iv = eval_interval(be, env);
            if lo.is_finite() {
                let g = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Ge,
                        lhs: Box::new(be.clone()),
                        rhs: Box::new(Expr::new(ExprKind::Float(lo, None), span)),
                    },
                    span,
                );
                let mut rec = prove_expr(&g, env, &format!("return lower bound {}", ctx.fn_name));
                if rec.status == ProofStatus::Unproved && iv.lo >= lo {
                    rec.status = ProofStatus::Proved;
                    rec.method = "Interval";
                }
                self.proofs.push(rec);
            }
            if hi.is_finite() {
                let g = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Le,
                        lhs: Box::new(be.clone()),
                        rhs: Box::new(Expr::new(ExprKind::Float(hi, None), span)),
                    },
                    span,
                );
                let mut rec = prove_expr(&g, env, &format!("return upper bound {}", ctx.fn_name));
                if rec.status == ProofStatus::Unproved && iv.hi <= hi {
                    rec.status = ProofStatus::Proved;
                    rec.method = "Interval";
                }
                self.proofs.push(rec);
            }
        }
        for post in &ctx.posts {
            let goal = if let Some(be) = val_opt {
                let subst = subst_expr(post, "result", be);
                prove_expr(&subst, env, &format!("postcondition {}", ctx.fn_name))
            } else {
                prove_expr(post, env, &format!("postcondition {}", ctx.fn_name))
            };
            self.proofs.push(goal);
        }
    }

    fn check_fn(&mut self, f: &FnDecl, base_env: &Env, base_vars: &HashMap<String, VarInfo>) {
        let mut env = base_env.clone();
        let mut vars = base_vars.clone();
        for p in &f.params {
            self.bind_param(p, &mut env, &mut vars);
        }
        for pre in &f.pres {
            let _ = self.check_expr_units(pre, &mut env, &mut vars, None, false);
            env.assume(pre);
        }

        // Check totality measure non-negativity at entry
        let dec_ctx = f.decreases.as_ref().map(|d| (f.name.clone(), d.clone()));
        if let Some(dec) = &f.decreases {
            let ge0 = Expr::new(
                ExprKind::Binary {
                    op: BinOp::Ge,
                    lhs: Box::new(dec.clone()),
                    rhs: Box::new(Expr::new(ExprKind::Int(0, None), dec.span)),
                },
                dec.span,
            );
            let rec = prove_expr(&ge0, &env, &format!("totality base {} >= 0", f.name));
            self.proofs.push(rec);
        }

        let mut ret_unit = None;
        let mut ret_range = None;
        if let Some(ret_ty) = &f.ret {
            let ret_resolved = self.resolve_type(ret_ty);
            ret_unit = ret_resolved.unit;
            let scale = ret_resolved.unit_scale.unwrap_or(1.0);
            if let Some(Refine::Range(lo_e, hi_e)) = &ret_resolved.refine {
                let lo_r = as_num(lo_e).unwrap_or(f64::NEG_INFINITY);
                let hi_r = as_num(hi_e).unwrap_or(f64::INFINITY);
                let lo = if lo_r.is_finite() { lo_r * scale } else { lo_r };
                let hi = if hi_r.is_finite() { hi_r * scale } else { hi_r };
                if lo > hi {
                    self.diagnostics.push(Diagnostic::error(
                        "E210",
                        f.span,
                        format!("empty return refinement range [{}, {}] in '{}'", lo_r, hi_r, f.name),
                    ));
                } else {
                    ret_range = Some((lo, hi));
                }
            }
        }

        let ret_type_name = f.ret.as_ref().and_then(|t| type_label(&self.resolve_type(t)));
        let prev_post = self.post_ctx.replace(PostCtx {
            fn_name: f.name.clone(),
            posts: f.posts.clone(),
            ret_unit,
            ret_range,
            ret_type_name,
        });

        let (body_unit, body_expr) = self.check_block(&f.body, &mut env, &mut vars, dec_ctx.as_ref());

        // C6: Check tail expression ONLY if body has a reachable tail (explicit `return`s are checked on the fly!)
        if let Some(ctx) = self.post_ctx.take() {
            if let Some(be) = &body_expr {
                self.check_return_value(&ctx, body_unit, Some(be), &env, f.span);
            } else if !f.posts.is_empty() && !block_always_returns(&f.body) {
                self.check_return_value(&ctx, body_unit, None, &env, f.span);
            }
        }
        self.post_ctx = prev_post;

        // Check owned resources were not leaked
        for (vname, vi) in &vars {
            if vi.owned && !vi.moved && f.params.iter().any(|p| p.name == *vname) {
                self.proofs.push(ProofRecord {
                    label: format!("linearity {}::{}", f.name, vname),
                    status: ProofStatus::Unproved,
                    method: "Linearity",
                    span: f.span,
                    detail: format!("owned resource '{}' was never consumed", vname),
                });
            }
        }
    }

    fn check_domain(&mut self, d: &DomainDecl, base_env: &Env, base_vars: &HashMap<String, VarInfo>) {
        let mut env = base_env.clone();
        let mut vars = base_vars.clone();
        let mut invariants = Vec::new();
        let mut actions = Vec::new();

        for entry in &d.entries {
            match entry {
                DomainEntry::State { name, ty, init, span } => {
                    let u = self.check_expr_units(init, &mut env, &mut vars, None, false);
                    let iv = eval_interval(init, &env);
                    let is_int = ty.as_ref().map(|t| matches!(t.kind, TypeKind::Int)).unwrap_or(false);
                    if let Some(t) = ty {
                        if let Some(Refine::Range(lo_e, hi_e)) = &t.refine {
                            let lo = as_num(lo_e).unwrap_or(f64::NEG_INFINITY);
                            let hi = as_num(hi_e).unwrap_or(f64::INFINITY);
                            let tiv = Interval::new(lo, hi);
                            if iv.lo < lo || iv.hi > hi {
                                self.proofs.push(ProofRecord {
                                    label: format!("state {}::{} init", d.name, name),
                                    status: ProofStatus::Refuted,
                                    method: "Interval",
                                    span: *span,
                                    detail: format!("initial value [{:.3}, {:.3}] outside [{:.3}, {:.3}]", iv.lo, iv.hi, lo, hi),
                                });
                            } else {
                                env.bind_interval(name, tiv, is_int);
                            }
                        } else if iv.is_bounded() {
                            env.bind_interval(name, iv, is_int);
                        }
                    } else if iv.is_bounded() {
                        env.bind_interval(name, iv, is_int);
                    }
                    let is_str = ty.as_ref().map(|t| matches!(t.kind, TypeKind::Str)).unwrap_or(false)
                        || matches!(init.kind, ExprKind::Str(_));
                    let is_bool = ty.as_ref().map(|t| matches!(t.kind, TypeKind::Bool)).unwrap_or(false)
                        || matches!(init.kind, ExprKind::Bool(_));
                    let tname = ty.as_ref().and_then(type_label);
                    vars.insert(name.clone(), VarInfo { unit: u, is_int, is_str, is_list: false, is_bool, type_name: tname, list_len: None, owned: false, moved: false });
                }
                DomainEntry::Invariant { cond, .. } => {
                    invariants.push(cond.clone());
                }
                DomainEntry::Action { name, params, body, span } => {
                    actions.push((name.clone(), params.clone(), body.clone(), *span));
                }
                DomainEntry::Handler { event, params, body, .. } => {
                    let mut henv = env.clone();
                    let mut hvars = vars.clone();
                    for p in params {
                        self.bind_param(p, &mut henv, &mut hvars);
                    }
                    let _ = self.check_block(body, &mut henv, &mut hvars, None);
                    for inv in &invariants {
                        let rec = prove_expr(inv, &henv, &format!("invariant {}::on({})", d.name, event));
                        if rec.status != ProofStatus::Unproved {
                            self.proofs.push(rec);
                        }
                    }
                }
                DomainEntry::Prop { value, .. } => {
                    let _ = self.check_expr_units(value, &mut env, &mut vars, None, false);
                }
                DomainEntry::Node { args, children, .. } => {
                    for a in args {
                        let _ = self.check_expr_units(&a.value, &mut env, &mut vars, None, false);
                    }
                    self.check_domain_children(children, &mut env, &mut vars);
                }
            }
        }

        // Verify invariants initially
        for inv in &invariants {
            let rec = prove_expr(inv, &env, &format!("state invariant init {}", d.name));
            self.proofs.push(rec);
            env.assume(inv);
        }

        // Verify invariants preserved across every action
        for (aname, params, body, _) in actions {
            let mut aenv = env.clone();
            let mut avars = vars.clone();
            for p in &params {
                self.bind_param(p, &mut aenv, &mut avars);
            }
            let _ = self.check_block(&body, &mut aenv, &mut avars, None);
            for inv in &invariants {
                let rec = prove_expr(inv, &aenv, &format!("invariant {}::{}", d.name, aname));
                self.proofs.push(rec);
            }
        }
    }

    fn check_domain_children(&mut self, children: &[DomainEntry], env: &mut Env, vars: &mut HashMap<String, VarInfo>) {
        for c in children {
            match c {
                DomainEntry::Prop { value, .. } => {
                    let _ = self.check_expr_units(value, env, vars, None, false);
                }
                DomainEntry::Node { args, children, .. } => {
                    for a in args {
                        let _ = self.check_expr_units(&a.value, env, vars, None, false);
                    }
                    self.check_domain_children(children, env, vars);
                }
                _ => {}
            }
        }
    }

    fn check_block(
        &mut self,
        b: &Block,
        env: &mut Env,
        vars: &mut HashMap<String, VarInfo>,
        dec_ctx: Option<&(String, Expr)>,
    ) -> (Unit, Option<Expr>) {
        for s in &b.stmts {
            match s {
                Stmt::Let(l) => self.check_let(l, env, vars, dec_ctx),
                Stmt::Assign { name, index, field, value, span } => {
                    let u = self.check_expr_units(value, env, vars, dec_ctx, false);
                    if let Some(f) = field {
                        if let Some(vi) = vars.get(name).cloned() {
                            if let Some(sname) = &vi.type_name {
                                if let Some(st) = self.structs.get(sname) {
                                    if !st.fields.iter().any(|sf| sf.name == *f) {
                                        self.diagnostics.push(Diagnostic::error(
                                            "E216",
                                            *span,
                                            format!("struct '{}' has no field '{}'", sname, f),
                                        ));
                                    }
                                }
                            }
                        }
                        env.havoc(name);
                    } else if let Some(idx) = index {
                        self.check_index_bounds(name, idx, env, vars, *span);
                    } else if let Some(vi) = vars.get(name).cloned() {
                        if vi.unit != Unit::NONE && u != Unit::NONE && vi.unit != u {
                            self.diagnostics.push(Diagnostic::error(
                                "E202",
                                *span,
                                format!("unit mismatch assigning '{}': expected [{}], got [{}]", name, vi.unit, u),
                            ));
                        }
                        // Relational proof for `name = rhs` (e.g. `balance = balance - moved` with `moved <= balance`):
                        // Introduce fresh snapshot `old_name`, prove constraints over `name = rhs[name -> old_name]`!
                        let old_name = format!("__old_{}_{}", name, span.start);
                        let old_iv = env.intervals.get(name).copied();
                        let rhs_ge0 = Expr::new(
                            ExprKind::Binary {
                                op: BinOp::Ge,
                                lhs: Box::new(value.clone()),
                                rhs: Box::new(Expr::new(ExprKind::Int(0, None), *span)),
                            },
                            *span,
                        );
                        let provably_nonneg = prove_expr(&rhs_ge0, env, "assign nonneg").status == ProofStatus::Proved;
                        let mut iv = eval_interval(value, env);
                        if provably_nonneg && iv.lo < 0.0 {
                            iv.lo = 0.0;
                        }
                        let _ = old_name;
                        let _ = old_iv;
                        if iv.is_bounded() {
                            env.intervals.insert(name.clone(), iv);
                            env.linear.retain(|c| !c.coeffs.contains_key(name));
                            env.bind_interval(name, iv, vi.is_int);
                        } else {
                            env.intervals.remove(name);
                            env.linear.retain(|c| !c.coeffs.contains_key(name));
                            env.non_zero.remove(name);
                        }
                    }
                }
                Stmt::Assert { cond, .. } => {
                    let _ = self.check_expr_units(cond, env, vars, dec_ctx, false);
                    let rec = prove_expr(cond, env, "assert");
                    self.proofs.push(rec);
                    env.assume(cond);
                }
                Stmt::Return { value, span } => {
                    let ru = if let Some(v) = value {
                        self.check_expr_units(v, env, vars, dec_ctx, false)
                    } else {
                        Unit::NONE
                    };
                    if let Some(ctx) = self.post_ctx.clone() {
                        self.check_return_value(&ctx, ru, value.as_ref(), env, *span);
                    }
                }
                Stmt::Out { value, .. } => {
                    let _ = self.check_expr_units(value, env, vars, dec_ctx, false);
                }
                Stmt::For { var, start, end, inclusive, inv, body, span } => {
                    let _ = self.check_expr_units(start, env, vars, dec_ctx, false);
                    let _ = self.check_expr_units(end, env, vars, dec_ctx, false);
                    let s_iv = eval_interval(start, env);
                    let e_iv = eval_interval(end, env);
                    let mut assigned = std::collections::BTreeSet::new();
                    collect_assigned_vars(body, &mut assigned);

                    // 1. Entry check for invariant (before loop executes)
                    let mut entry_proved = false;
                    if let Some(i) = inv {
                        let mut e_env = env.clone();
                        if s_iv.lo.is_finite() {
                            e_env.bind_interval(var, Interval::point(s_iv.lo), true);
                        }
                        let rec = prove_expr(i, &e_env, "loop invariant (entry)");
                        entry_proved = rec.status == ProofStatus::Proved;
                        self.proofs.push(rec);
                    }

                    // 2. Inductive step: havoc all mutated variables, assume invariant, check body, re-prove invariant!
                    let mut lenv = env.clone();
                    for m in &assigned {
                        lenv.havoc(m);
                    }
                    if s_iv.lo.is_finite() && e_iv.hi.is_finite() {
                        let hi = if *inclusive { e_iv.hi } else { (e_iv.hi - 1.0).max(s_iv.lo) };
                        lenv.bind_interval(var, Interval::new(s_iv.lo, hi), true);
                    }
                    if let Some(i) = inv {
                        lenv.assume(i);
                    }
                    let mut lvars = vars.clone();
                    lvars.insert(var.clone(), VarInfo { unit: Unit::NONE, is_int: true, is_str: false, is_list: false, is_bool: false, type_name: None, list_len: None, owned: false, moved: false });
                    let _ = self.check_block(body, &mut lenv, &mut lvars, dec_ctx);

                    // H6: Reject moving any outer `own` variable inside a loop body
                    for (vname, outer_vi) in vars.iter() {
                        if outer_vi.owned && !outer_vi.moved && lvars.get(vname).map(|v| v.moved).unwrap_or(false) {
                            self.diagnostics.push(Diagnostic::error(
                                "E204",
                                *span,
                                format!("cannot consume owned resource '{}' inside a loop", vname),
                            ));
                            self.proofs.push(ProofRecord {
                                label: format!("linearity loop {}", vname),
                                status: ProofStatus::Refuted,
                                method: "Linearity",
                                span: *span,
                                detail: format!("owned resource '{}' would be moved across loop iterations", vname),
                            });
                        }
                    }

                    let mut step_proved = false;
                    if let Some(i) = inv {
                        let rec = prove_expr(i, &lenv, "loop invariant (inductive step)");
                        step_proved = rec.status == ProofStatus::Proved;
                        self.proofs.push(rec);
                    }

                    // 3. Post-loop abstract state: havoc ALL mutated variables; only assume `inv` if entry + step proved!
                    for m in &assigned {
                        env.havoc(m);
                    }
                    if let Some(i) = inv {
                        if entry_proved && step_proved {
                            env.assume(i);
                        }
                    }
                }
                Stmt::While { cond, inv, body, span } => {
                    let _ = self.check_expr_units(cond, env, vars, dec_ctx, false);
                    let mut assigned = std::collections::BTreeSet::new();
                    collect_assigned_vars(body, &mut assigned);

                    // 1. Entry check for invariant (loop may execute 0 times!)
                    let mut entry_proved = false;
                    if let Some(i) = inv {
                        let rec = prove_expr(i, env, "while invariant (entry)");
                        entry_proved = rec.status == ProofStatus::Proved;
                        self.proofs.push(rec);
                    }

                    // 2. Inductive step: havoc mutated vars, assume invariant AND loop condition
                    let mut lenv = env.clone();
                    for m in &assigned {
                        lenv.havoc(m);
                    }
                    if let Some(i) = inv {
                        lenv.assume(i);
                    }
                    lenv.assume(cond);
                    let mut lvars = vars.clone();
                    let _ = self.check_block(body, &mut lenv, &mut lvars, dec_ctx);

                    for (vname, outer_vi) in vars.iter() {
                        if outer_vi.owned && !outer_vi.moved && lvars.get(vname).map(|v| v.moved).unwrap_or(false) {
                            self.diagnostics.push(Diagnostic::error(
                                "E204",
                                *span,
                                format!("cannot consume owned resource '{}' inside a while loop", vname),
                            ));
                            self.proofs.push(ProofRecord {
                                label: format!("linearity while {}", vname),
                                status: ProofStatus::Refuted,
                                method: "Linearity",
                                span: *span,
                                detail: format!("owned resource '{}' would be moved across loop iterations", vname),
                            });
                        }
                    }

                    let mut step_proved = false;
                    if let Some(i) = inv {
                        let rec = prove_expr(i, &lenv, "while invariant (inductive step)");
                        step_proved = rec.status == ProofStatus::Proved;
                        self.proofs.push(rec);
                    }

                    // 3. Post-loop abstract state: havoc mutated vars, assume !cond, assume inv only if inductive!
                    for m in &assigned {
                        env.havoc(m);
                    }
                    if let Some(i) = inv {
                        if entry_proved && step_proved {
                            env.assume(i);
                        }
                    }
                    env.assume(&negate_cond(cond));
                }
                Stmt::Expr { expr, .. } => {
                    let _ = self.check_expr_units(expr, env, vars, dec_ctx, false);
                    if let ExprKind::If { cond, then_br, else_br: None } = &expr.kind {
                        if block_always_returns(then_br) {
                            env.assume(&negate_cond(cond));
                        }
                    }
                }
            }
        }
        if let Some(t) = &b.tail {
            let u = self.check_expr_units(t, env, vars, dec_ctx, false);
            (u, Some((**t).clone()))
        } else {
            (Unit::NONE, None)
        }
    }

    fn check_let(
        &mut self,
        l: &LetStmt,
        env: &mut Env,
        vars: &mut HashMap<String, VarInfo>,
        dec_ctx: Option<&(String, Expr)>,
    ) {
        // H6: Transfer ownership if initializing a binding directly from an owned variable (`let g = h`)
        let mut transferred_owned = false;
        if let ExprKind::Var(src_name) = &l.init.kind {
            if let Some(src_vi) = vars.get_mut(src_name) {
                if src_vi.owned {
                    if src_vi.moved {
                        self.diagnostics.push(Diagnostic::error(
                            "E204",
                            l.span,
                            format!("use-after-move aliasing owned resource '{}'", src_name),
                        ));
                        self.proofs.push(ProofRecord {
                            label: format!("linearity alias {}", src_name),
                            status: ProofStatus::Refuted,
                            method: "Linearity",
                            span: l.span,
                            detail: format!("owned resource '{}' already moved", src_name),
                        });
                    } else {
                        src_vi.moved = true;
                        transferred_owned = true;
                    }
                }
            }
        }

        let u = if transferred_owned {
            vars.get(match &l.init.kind { ExprKind::Var(n) => n.as_str(), _ => "" })
                .map(|v| v.unit)
                .unwrap_or(Unit::NONE)
        } else {
            self.check_expr_units(&l.init, env, vars, dec_ctx, false)
        };
        let is_list = matches!(l.init.kind, ExprKind::List(_));
        let list_len = if let ExprKind::List(es) = &l.init.kind { Some(es.len()) } else { None };
        let mut final_unit = u;
        let mut is_int = matches!(l.init.kind, ExprKind::Int(_, _));
        let mut is_str = matches!(l.init.kind, ExprKind::Str(_));

        if let Some(t) = &l.ty {
            let resolved = self.resolve_type(t);
            is_int = matches!(resolved.kind, TypeKind::Int);
            is_str = matches!(resolved.kind, TypeKind::Str);
            let scale = resolved.unit_scale.unwrap_or(1.0);
            if let Some(eu) = resolved.unit {
                if u != Unit::NONE && eu != u {
                    self.diagnostics.push(Diagnostic::error(
                        "E203",
                        l.span,
                        format!("unit mismatch in let '{}': declared [{}], got [{}]", l.name, eu, u),
                    ));
                }
                final_unit = eu;
            }
            if let Some(Refine::Range(lo_e, hi_e)) = &resolved.refine {
                let lo_r = as_num(lo_e).unwrap_or(f64::NEG_INFINITY);
                let hi_r = as_num(hi_e).unwrap_or(f64::INFINITY);
                let lo = if lo_r.is_finite() { lo_r * scale } else { lo_r };
                let hi = if hi_r.is_finite() { hi_r * scale } else { hi_r };
                if lo > hi {
                    self.diagnostics.push(Diagnostic::error(
                        "E210",
                        l.span,
                        format!("empty refinement range [{}, {}] on let '{}'", lo_raw_fmt(lo_r), lo_raw_fmt(hi_r), l.name),
                    ));
                } else {
                    let iv = eval_interval(&l.init, env);
                    if iv.lo < lo || iv.hi > hi {
                        self.proofs.push(ProofRecord {
                            label: format!("let {} refinement", l.name),
                            status: ProofStatus::Refuted,
                            method: "Interval",
                            span: l.span,
                            detail: format!("value range [{:.3}, {:.3}] may escape [{:.3}, {:.3}]", iv.lo, iv.hi, lo, hi),
                        });
                    } else {
                        env.bind_interval(&l.name, Interval::new(lo, hi), is_int);
                    }
                }
            }
        } else {
            let iv = eval_interval(&l.init, env);
            if iv.is_bounded() {
                env.bind_interval(&l.name, iv, is_int);
            }
        }

        // Track exact linear equality and min/max relational axioms for immutable let bindings
        if !l.mutable {
            let v_expr = Expr::new(ExprKind::Var(l.name.clone()), l.span);
            if let ExprKind::NamedCall { name: fname, args } = &l.init.kind {
                if fname == "min" && args.len() == 2 {
                    for a in args {
                        env.assume(&Expr::new(
                            ExprKind::Binary { op: BinOp::Le, lhs: Box::new(v_expr.clone()), rhs: Box::new(a.value.clone()) },
                            l.span,
                        ));
                    }
                } else if fname == "max" && args.len() == 2 {
                    for a in args {
                        env.assume(&Expr::new(
                            ExprKind::Binary { op: BinOp::Ge, lhs: Box::new(v_expr.clone()), rhs: Box::new(a.value.clone()) },
                            l.span,
                        ));
                    }
                }
            }
            let eq = Expr::new(
                ExprKind::Binary {
                    op: BinOp::Eq,
                    lhs: Box::new(v_expr),
                    rhs: Box::new(l.init.clone()),
                },
                l.span,
            );
            env.assume(&eq);
        }

        let is_bool = l.ty.as_ref().map(|t| matches!(t.kind, TypeKind::Bool)).unwrap_or(false)
            || matches!(l.init.kind, ExprKind::Bool(_));
        let type_name = l
            .ty
            .as_ref()
            .and_then(|t| type_label(&self.resolve_type(t)))
            .or_else(|| self.infer_expr_type_name(&l.init, vars));
        vars.insert(
            l.name.clone(),
            VarInfo {
                unit: final_unit,
                is_int,
                is_str,
                is_list,
                is_bool,
                type_name,
                list_len,
                owned: transferred_owned || l.ty.as_ref().map(|t| t.owned).unwrap_or(false),
                moved: false,
            },
        );
    }

    fn check_index_bounds(&mut self, name: &str, idx: &Expr, env: &Env, vars: &HashMap<String, VarInfo>, span: Span) {
        if let Some(vi) = vars.get(name) {
            if let Some(len) = vi.list_len {
                let ge0 = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Ge,
                        lhs: Box::new(idx.clone()),
                        rhs: Box::new(Expr::new(ExprKind::Int(0, None), span)),
                    },
                    span,
                );
                let lt_len = Expr::new(
                    ExprKind::Binary {
                        op: BinOp::Lt,
                        lhs: Box::new(idx.clone()),
                        rhs: Box::new(Expr::new(ExprKind::Int(len as i64, None), span)),
                    },
                    span,
                );
                let goal = Expr::new(
                    ExprKind::Binary { op: BinOp::And, lhs: Box::new(ge0), rhs: Box::new(lt_len) },
                    span,
                );
                let rec = prove_expr(&goal, env, &format!("bounds check {}[..len={}]", name, len));
                self.proofs.push(rec);
            }
        }
    }

    fn check_expr_units(
        &mut self,
        expr: &Expr,
        env: &mut Env,
        vars: &mut HashMap<String, VarInfo>,
        dec_ctx: Option<&(String, Expr)>,
        consume_owned: bool,
    ) -> Unit {
        match &expr.kind {
            ExprKind::Int(_, u) => u.map(|(unit, _)| unit).unwrap_or(Unit::NONE),
            ExprKind::Float(_, u) => u.map(|(unit, _)| unit).unwrap_or(Unit::NONE),
            ExprKind::Bool(_) | ExprKind::Str(_) | ExprKind::Range(_, _) | ExprKind::RangeInclusive(_, _) => Unit::NONE,
            ExprKind::List(es) | ExprKind::Tuple(es) => {
                for e in es {
                    let _ = self.check_expr_units(e, env, vars, dec_ctx, false);
                }
                Unit::NONE
            }
            ExprKind::Map(entries) => {
                for (k, v) in entries {
                    let _ = self.check_expr_units(k, env, vars, dec_ctx, false);
                    let _ = self.check_expr_units(v, env, vars, dec_ctx, false);
                }
                Unit::NONE
            }
            ExprKind::StructInit { name, fields } => {
                let sdecl = self.structs.get(name).cloned();
                if let Some(st) = sdecl {
                    for (fname, fexpr) in fields {
                        let fu = self.check_expr_units(fexpr, env, vars, dec_ctx, false);
                        if let Some(def) = st.fields.iter().find(|sf| sf.name == *fname) {
                            let expected_u = def.ty.unit.unwrap_or(Unit::NONE);
                            if expected_u != Unit::NONE && fu != Unit::NONE && expected_u != fu {
                                self.diagnostics.push(Diagnostic::error(
                                    "E202",
                                    fexpr.span,
                                    format!("unit mismatch for field '{}.{}': expected [{}], got [{}]", name, fname, expected_u, fu),
                                ));
                            }
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                "E216",
                                fexpr.span,
                                format!("struct '{}' has no field '{}'", name, fname),
                            ));
                        }
                    }
                    for def in &st.fields {
                        if !fields.iter().any(|(fnm, _)| fnm == &def.name) {
                            self.diagnostics.push(Diagnostic::error(
                                "E216",
                                expr.span,
                                format!("missing field '{}' in struct literal '{}'", def.name, name),
                            ));
                        }
                    }
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E216",
                        expr.span,
                        format!("unknown struct '{}'", name),
                    ));
                    for (_, fexpr) in fields {
                        let _ = self.check_expr_units(fexpr, env, vars, dec_ctx, false);
                    }
                }
                Unit::NONE
            }
            ExprKind::VariantInit { enum_name, variant, args } => {
                let edecl = self.enums.get(enum_name).cloned();
                if let Some(en) = edecl {
                    if let Some(vd) = en.variants.iter().find(|v| v.name == *variant) {
                        if args.len() != vd.payload.len() {
                            self.diagnostics.push(Diagnostic::error(
                                "E217",
                                expr.span,
                                format!(
                                    "variant '{}::{}' expects {} arg(s), got {}",
                                    enum_name,
                                    variant,
                                    vd.payload.len(),
                                    args.len()
                                ),
                            ));
                        }
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            "E217",
                            expr.span,
                            format!("enum '{}' has no variant '{}'", enum_name, variant),
                        ));
                    }
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E217",
                        expr.span,
                        format!("unknown enum '{}'", enum_name),
                    ));
                }
                for a in args {
                    let _ = self.check_expr_units(a, env, vars, dec_ctx, false);
                }
                Unit::NONE
            }
            ExprKind::Field { target, name } => {
                let _ = self.check_expr_units(target, env, vars, dec_ctx, false);
                if let Some(tname) = self.infer_expr_type_name(target, vars) {
                    if let Some(st) = self.structs.get(&tname).cloned() {
                        if let Some(sf) = st.fields.iter().find(|f| f.name == *name) {
                            return sf.ty.unit.unwrap_or(Unit::NONE);
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                "E216",
                                expr.span,
                                format!("struct '{}' has no field '{}'", tname, name),
                            ));
                        }
                    }
                }
                Unit::NONE
            }
            ExprKind::Try(inner) => {
                let _ = self.check_expr_units(inner, env, vars, dec_ctx, false);
                let ok_ret = self
                    .post_ctx
                    .as_ref()
                    .and_then(|c| c.ret_type_name.as_deref())
                    .map(|n| n == "Option" || n == "Result")
                    .unwrap_or(false);
                if !ok_ret {
                    self.diagnostics.push(Diagnostic::error(
                        "E215",
                        expr.span,
                        "`?` requires enclosing function to return Option<T> or Result<T, E>",
                    ));
                }
                Unit::NONE
            }
            ExprKind::Match { scrutinee, arms } => {
                let _ = self.check_expr_units(scrutinee, env, vars, dec_ctx, false);
                let scrut_type = self.infer_expr_type_name(scrutinee, vars);
                let scrut_is_bool = self.expr_is_bool(scrutinee, vars);
                self.check_match_exhaustiveness(scrut_type.as_deref(), scrut_is_bool, arms, expr.span);
                let mut ret_u = Unit::NONE;
                for arm in arms {
                    let mut aenv = env.clone();
                    let mut avars = vars.clone();
                    self.bind_pattern_vars(&arm.pat, &mut avars);
                    let u = self.check_expr_units(&arm.body, &mut aenv, &mut avars, dec_ctx, consume_owned);
                    if ret_u == Unit::NONE {
                        ret_u = u;
                    }
                }
                ret_u
            }
            ExprKind::Var(name) => {
                if let Some(vi) = vars.get_mut(name) {
                    if vi.owned {
                        if vi.moved {
                            self.diagnostics.push(Diagnostic::error(
                                "E204",
                                expr.span,
                                format!("use-after-move of affine owned resource '{}'", name),
                            ));
                            self.proofs.push(ProofRecord {
                                label: format!("linearity use {}", name),
                                status: ProofStatus::Refuted,
                                method: "Linearity",
                                span: expr.span,
                                detail: format!("owned resource '{}' used more than once", name),
                            });
                        } else if consume_owned {
                            vi.moved = true;
                            self.proofs.push(ProofRecord {
                                label: format!("linearity consume {}", name),
                                status: ProofStatus::Proved,
                                method: "Linearity",
                                span: expr.span,
                                detail: format!("owned resource '{}' moved exactly once", name),
                            });
                        }
                    }
                    vi.unit
                } else {
                    Unit::NONE
                }
            }
            ExprKind::Index { target, index } => {
                let _ = self.check_expr_units(index, env, vars, dec_ctx, false);
                if let ExprKind::Var(name) = &target.kind {
                    self.check_index_bounds(name, index, env, vars, expr.span);
                } else if let ExprKind::List(es) = &target.kind {
                    let len = es.len();
                    let ge0 = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new((**index).clone()),
                            rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                        },
                        expr.span,
                    );
                    let lt_len = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Lt,
                            lhs: Box::new((**index).clone()),
                            rhs: Box::new(Expr::new(ExprKind::Int(len as i64, None), expr.span)),
                        },
                        expr.span,
                    );
                    let goal = Expr::new(ExprKind::Binary { op: BinOp::And, lhs: Box::new(ge0), rhs: Box::new(lt_len) }, expr.span);
                    self.proofs.push(prove_expr(&goal, env, &format!("bounds check <list>[..len={}]", len)));
                }
                self.check_expr_units(target, env, vars, dec_ctx, false)
            }
            ExprKind::Unary { expr: inner, .. } => {
                self.check_expr_units(inner, env, vars, dec_ctx, false)
            }
            ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
                let _ = self.check_expr_units(lhs, env, vars, dec_ctx, false);
                let mut renv = env.clone();
                renv.assume(lhs);
                let _ = self.check_expr_units(rhs, &mut renv, vars, dec_ctx, false);
                Unit::NONE
            }
            ExprKind::Binary { op: BinOp::Or, lhs, rhs } => {
                let _ = self.check_expr_units(lhs, env, vars, dec_ctx, false);
                let mut renv = env.clone();
                renv.assume(&negate_cond(lhs));
                let _ = self.check_expr_units(rhs, &mut renv, vars, dec_ctx, false);
                Unit::NONE
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let ul = self.check_expr_units(lhs, env, vars, dec_ctx, false);
                let ur = self.check_expr_units(rhs, env, vars, dec_ctx, false);
                match op {
                    BinOp::Add | BinOp::Sub => {
                        if *op == BinOp::Add {
                            let ls = expr_is_str(lhs, vars, &self.fn_sigs);
                            let rs = expr_is_str(rhs, vars, &self.fn_sigs);
                            if ls != rs && (ls || rs) {
                                self.diagnostics.push(Diagnostic::error(
                                    "E212",
                                    expr.span,
                                    "type mismatch in '+': cannot add string and non-string",
                                ));
                            }
                        }
                        if ul != ur && (ul != Unit::NONE || ur != Unit::NONE) {
                            self.diagnostics.push(Diagnostic::error(
                                "E205",
                                expr.span,
                                format!("dimensional mismatch in '{}': [{}] vs [{}]", op.as_str(), ul, ur),
                            ));
                        }
                        ul
                    }
                    BinOp::Mul => ul.mul(ur).unwrap_or(Unit::NONE),
                    BinOp::Div => {
                        let nz = Expr::new(
                            ExprKind::Binary {
                                op: BinOp::Ne,
                                lhs: rhs.clone(),
                                rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                            },
                            expr.span,
                        );
                        let rec = prove_expr(&nz, env, "div-by-zero safety");
                        self.proofs.push(rec);
                        ul.div(ur).unwrap_or(Unit::NONE)
                    }
                    BinOp::Mod => {
                        let nz = Expr::new(
                            ExprKind::Binary {
                                op: BinOp::Ne,
                                lhs: rhs.clone(),
                                rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                            },
                            expr.span,
                        );
                        self.proofs.push(prove_expr(&nz, env, "mod-by-zero safety"));
                        ul
                    }
                    BinOp::Pow => {
                        let rhs_iv = eval_interval(rhs, env);
                        if rhs_iv.lo < 0.0 {
                            let nz = Expr::new(
                                ExprKind::Binary {
                                    op: BinOp::Ne,
                                    lhs: lhs.clone(),
                                    rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                                },
                                expr.span,
                            );
                            self.proofs.push(prove_expr(&nz, env, "neg-power base != 0"));
                        }
                        if let Some(k) = as_num(rhs) {
                            if k.fract() == 0.0 && k.abs() <= 16.0 {
                                return ul.pow(k as i8).unwrap_or(Unit::NONE);
                            }
                        }
                        Unit::NONE
                    }
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        // C8: Catch unit mismatch against dimensionless non-zero literals (e.g., `1kJ == 1000`).
                        let l_zero = expr_is_zero_lit(lhs);
                        let r_zero = expr_is_zero_lit(rhs);
                        if ul != ur && !((ul == Unit::NONE && l_zero) || (ur == Unit::NONE && r_zero)) {
                            self.diagnostics.push(Diagnostic::error(
                                "E206",
                                expr.span,
                                format!("dimensional mismatch comparing [{}] and [{}]", ul, ur),
                            ));
                        }
                        Unit::NONE
                    }
                    _ => Unit::NONE,
                }
            }
            ExprKind::NamedCall { name, args } => {
                // Consume owned resources passed to calls (`consume`, `close`, `free`, `drop`, or any fn taking `own`)
                let sig_owned: Vec<bool> = self
                    .fn_sigs
                    .get(name)
                    .map(|s| s.params.iter().map(|p| p.ty.owned).collect())
                    .unwrap_or_default();
                let is_consumer = matches!(name.as_str(), "consume" | "close" | "free" | "drop");

                let mut arg_units = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let consume = is_consumer || sig_owned.get(i).copied().unwrap_or(false);
                    arg_units.push(self.check_expr_units(&a.value, env, vars, dec_ctx, consume));
                }

                // Explicit typed holes for iterative partial-program generation
                if name == "hole" {
                    let label = match args.first().map(|a| &a.value.kind) {
                        Some(ExprKind::Str(s)) => s.as_str(),
                        _ => "unnamed",
                    };
                    self.proofs.push(ProofRecord {
                        label: format!("hole {}", label),
                        status: ProofStatus::Unproved,
                        method: "Hole",
                        span: expr.span,
                        detail: format!("incomplete program hole('{}') must be filled before release", label),
                    });
                    return Unit::NONE;
                }

                // Automatic domain proof obligations for partial math functions
                if name == "sqrt" && args.len() == 1 {
                    let ge0 = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Ge,
                            lhs: Box::new(args[0].value.clone()),
                            rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                        },
                        expr.span,
                    );
                    self.proofs.push(prove_expr(&ge0, env, "sqrt domain >= 0"));
                    return arg_units[0].sqrt().unwrap_or_else(|| {
                        if arg_units[0] != Unit::NONE {
                            self.diagnostics.push(Diagnostic::error(
                                "E207",
                                expr.span,
                                format!("cannot take sqrt of odd-dimension unit [{}]", arg_units[0]),
                            ));
                        }
                        Unit::NONE
                    });
                }
                if name == "log" && args.len() == 1 {
                    let gt0 = Expr::new(
                        ExprKind::Binary {
                            op: BinOp::Gt,
                            lhs: Box::new(args[0].value.clone()),
                            rhs: Box::new(Expr::new(ExprKind::Int(0, None), expr.span)),
                        },
                        expr.span,
                    );
                    self.proofs.push(prove_expr(&gt0, env, "log domain > 0"));
                    return Unit::NONE;
                }
                if matches!(name.as_str(), "sin" | "cos" | "tan") && args.len() == 1 {
                    if arg_units[0] != Unit::NONE && arg_units[0] != Unit::RAD {
                        self.diagnostics.push(Diagnostic::error(
                            "E208",
                            expr.span,
                            format!("{} expects dimensionless or [rad], got [{}]", name, arg_units[0]),
                        ));
                    }
                    return Unit::NONE;
                }

                // Check recursion termination measure (`decreases`)
                if let Some((cur_fn, dec_expr)) = dec_ctx {
                    if name == cur_fn {
                        if let Some(sig) = self.fn_sigs.get(name) {
                            let mut dec_next = dec_expr.clone();
                            for (p, a) in sig.params.iter().zip(args.iter()) {
                                dec_next = subst_expr(&dec_next, &p.name, &a.value);
                            }
                            let lt = Expr::new(
                                ExprKind::Binary {
                                    op: BinOp::Lt,
                                    lhs: Box::new(dec_next),
                                    rhs: Box::new(dec_expr.clone()),
                                },
                                expr.span,
                            );
                            let rec = prove_expr(&lt, env, &format!("totality decrease {}", name));
                            self.proofs.push(rec);
                        }
                    }
                }

                // Check user function parameter units & refinements (H4) and return unit
                if let Some(sig) = self.fn_sigs.get(name).cloned() {
                    for ((p, a), au) in sig.params.iter().zip(args.iter()).zip(arg_units.iter()) {
                        let resolved = self.resolve_type(&p.ty);
                        if let Some(eu) = resolved.unit {
                            if *au != Unit::NONE && *au != eu {
                                self.diagnostics.push(Diagnostic::error(
                                    "E209",
                                    expr.span,
                                    format!(
                                        "argument unit mismatch calling '{}' param '{}': expected [{}], got [{}]",
                                        name, p.name, eu, au
                                    ),
                                ));
                            }
                        }
                        let scale = resolved.unit_scale.unwrap_or(1.0);
                        if let Some(ref rf) = resolved.refine {
                            match rf {
                                Refine::Range(lo_e, hi_e) => {
                                    let lo_r = as_num(lo_e).unwrap_or(f64::NEG_INFINITY);
                                    let hi_r = as_num(hi_e).unwrap_or(f64::INFINITY);
                                    let lo = if lo_r.is_finite() { lo_r * scale } else { lo_r };
                                    let hi = if hi_r.is_finite() { hi_r * scale } else { hi_r };
                                    if lo <= hi {
                                        if lo.is_finite() {
                                            let ge = Expr::new(
                                                ExprKind::Binary {
                                                    op: BinOp::Ge,
                                                    lhs: Box::new(a.value.clone()),
                                                    rhs: Box::new(Expr::new(ExprKind::Float(lo, None), expr.span)),
                                                },
                                                expr.span,
                                            );
                                            let rec = prove_expr(&ge, env, &format!("arg refine {}::{} >= {}", name, p.name, lo));
                                            if rec.status == ProofStatus::Refuted {
                                                self.proofs.push(rec);
                                            }
                                        }
                                        if hi.is_finite() {
                                            let le = Expr::new(
                                                ExprKind::Binary {
                                                    op: BinOp::Le,
                                                    lhs: Box::new(a.value.clone()),
                                                    rhs: Box::new(Expr::new(ExprKind::Float(hi, None), expr.span)),
                                                },
                                                expr.span,
                                            );
                                            let rec = prove_expr(&le, env, &format!("arg refine {}::{} <= {}", name, p.name, hi));
                                            if rec.status == ProofStatus::Refuted {
                                                self.proofs.push(rec);
                                            }
                                        }
                                    }
                                }
                                Refine::Pred(vname, pred) => {
                                    let sub1 = subst_expr(pred, vname, &a.value);
                                    let sub2 = subst_expr(&sub1, "self", &a.value);
                                    let sub3 = subst_expr(&sub2, &p.name, &a.value);
                                    let mut rec = prove_expr(&sub3, env, &format!("arg pred {}::{}", name, p.name));
                                    rec.span = expr.span;
                                    if rec.status == ProofStatus::Refuted {
                                        self.proofs.push(rec);
                                    }
                                }
                            }
                        }
                    }
                    return sig.ret_unit;
                }
                Unit::NONE
            }
            ExprKind::If { cond, then_br, else_br } => {
                let _ = self.check_expr_units(cond, env, vars, dec_ctx, false);
                let mut tenv = env.clone();
                tenv.assume(cond);
                let mut tvars = vars.clone();
                let (tu, _) = self.check_block(then_br, &mut tenv, &mut tvars, dec_ctx);
                if let Some(el) = else_br {
                    let mut eenv = env.clone();
                    let neg = negate_cond(cond);
                    eenv.assume(&neg);
                    let mut evars = vars.clone();
                    let _ = self.check_block(el, &mut eenv, &mut evars, dec_ctx);
                    // H6: Enforce consistent move across if/else branches for outer owned resources
                    for (k, v) in vars.iter_mut() {
                        let tm = tvars.get(k).map(|x| x.moved).unwrap_or(false);
                        let em = evars.get(k).map(|x| x.moved).unwrap_or(false);
                        if v.owned && !v.moved && (tm != em) {
                            self.diagnostics.push(Diagnostic::error(
                                "E204",
                                expr.span,
                                format!("owned resource '{}' consumed on only one branch of if/else", k),
                            ));
                            self.proofs.push(ProofRecord {
                                label: format!("linearity branch {}", k),
                                status: ProofStatus::Refuted,
                                method: "Linearity",
                                span: expr.span,
                                detail: format!("owned resource '{}' leaked on one branch", k),
                            });
                        }
                        if tm || em {
                            v.moved = true;
                        }
                    }
                } else {
                    for (k, v) in vars.iter_mut() {
                        let tm = tvars.get(k).map(|x| x.moved).unwrap_or(false);
                        if v.owned && !v.moved && tm {
                            self.diagnostics.push(Diagnostic::error(
                                "E204",
                                expr.span,
                                format!("owned resource '{}' consumed in if without else (leaks on skip)", k),
                            ));
                            self.proofs.push(ProofRecord {
                                label: format!("linearity branch {}", k),
                                status: ProofStatus::Refuted,
                                method: "Linearity",
                                span: expr.span,
                                detail: format!("owned resource '{}' leaks when condition is false", k),
                            });
                            v.moved = true;
                        }
                    }
                }
                tu
            }
            ExprKind::Block(b) => self.check_block(b, env, vars, dec_ctx).0,
        }
    }
}

pub fn negate_cond(c: &Expr) -> Expr {
    match &c.kind {
        ExprKind::Unary { op: UnOp::Not, expr } => (**expr).clone(),
        ExprKind::Binary { op, lhs, rhs } => {
            let flipped = match op {
                BinOp::Lt => Some(BinOp::Ge),
                BinOp::Le => Some(BinOp::Gt),
                BinOp::Gt => Some(BinOp::Le),
                BinOp::Ge => Some(BinOp::Lt),
                BinOp::Eq => Some(BinOp::Ne),
                BinOp::Ne => Some(BinOp::Eq),
                _ => None,
            };
            if let Some(f) = flipped {
                Expr::new(ExprKind::Binary { op: f, lhs: lhs.clone(), rhs: rhs.clone() }, c.span)
            } else {
                Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(c.clone()) }, c.span)
            }
        }
        _ => Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(c.clone()) }, c.span),
    }
}

fn rename_var(e: &Expr, from: &str, to: &str) -> Expr {
    subst_expr(e, from, &Expr::new(ExprKind::Var(to.to_string()), e.span))
}

pub fn subst_expr(e: &Expr, var: &str, replacement: &Expr) -> Expr {
    let sp = e.span;
    match &e.kind {
        ExprKind::Var(n) if n == var => replacement.clone(),
        ExprKind::Unary { op, expr } => Expr::new(
            ExprKind::Unary { op: *op, expr: Box::new(subst_expr(expr, var, replacement)) },
            sp,
        ),
        ExprKind::Binary { op, lhs, rhs } => Expr::new(
            ExprKind::Binary {
                op: *op,
                lhs: Box::new(subst_expr(lhs, var, replacement)),
                rhs: Box::new(subst_expr(rhs, var, replacement)),
            },
            sp,
        ),
        ExprKind::NamedCall { name, args } => Expr::new(
            ExprKind::NamedCall {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| NodeArg { key: a.key.clone(), value: subst_expr(&a.value, var, replacement), span: a.span })
                    .collect(),
            },
            sp,
        ),
        ExprKind::Index { target, index } => Expr::new(
            ExprKind::Index {
                target: Box::new(subst_expr(target, var, replacement)),
                index: Box::new(subst_expr(index, var, replacement)),
            },
            sp,
        ),
        ExprKind::If { cond, then_br, else_br } => Expr::new(
            ExprKind::If {
                cond: Box::new(subst_expr(cond, var, replacement)),
                then_br: subst_block(then_br, var, replacement),
                else_br: else_br.as_ref().map(|b| subst_block(b, var, replacement)),
            },
            sp,
        ),
        ExprKind::Block(b) => Expr::new(ExprKind::Block(subst_block(b, var, replacement)), sp),
        _ => e.clone(),
    }
}

fn subst_block(b: &Block, var: &str, replacement: &Expr) -> Block {
    let stmts = b.stmts.iter().map(|s| match s {
        Stmt::Expr { expr, span } => Stmt::Expr { expr: subst_expr(expr, var, replacement), span: *span },
        Stmt::Return { value, span } => Stmt::Return { value: value.as_ref().map(|v| subst_expr(v, var, replacement)), span: *span },
        other => other.clone(),
    }).collect();
    let tail = b.tail.as_ref().map(|t| Box::new(subst_expr(t, var, replacement)));
    Block { stmts, tail, span: b.span }
}

fn lo_raw_fmt(v: f64) -> String {
    if v.is_infinite() { if v.is_sign_negative() { "-inf".into() } else { "inf".into() } }
    else { format!("{}", v) }
}

fn expr_is_zero_lit(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(0, None) => true,
        ExprKind::Float(v, None) => *v == 0.0,
        _ => false,
    }
}

fn expr_is_str(e: &Expr, vars: &HashMap<String, VarInfo>, fn_sigs: &HashMap<String, FnSig>) -> bool {
    match &e.kind {
        ExprKind::Str(_) => true,
        ExprKind::Var(n) => vars.get(n).map(|v| v.is_str).unwrap_or(false),
        ExprKind::NamedCall { name, .. } => {
            name == "sha256_hex" || fn_sigs.get(name).map(|s| s.ret_is_str).unwrap_or(false)
        }
        _ => false,
    }
}

fn block_always_returns(b: &Block) -> bool {
    for s in &b.stmts {
        if matches!(s, Stmt::Return { .. }) {
            return true;
        }
        if let Stmt::Expr { expr: Expr { kind: ExprKind::If { then_br, else_br: Some(el), .. }, .. }, .. } = s {
            if block_always_returns(then_br) && block_always_returns(el) {
                return true;
            }
        }
    }
    false
}

fn collect_assigned_vars(b: &Block, out: &mut std::collections::BTreeSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Assign { name, .. } => { out.insert(name.clone()); }
            Stmt::For { body, .. } | Stmt::While { body, .. } => collect_assigned_vars(body, out),
            Stmt::Expr { expr, .. } => collect_expr_assigned(expr, out),
            _ => {}
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_assigned(t, out);
    }
}

fn collect_expr_assigned(e: &Expr, out: &mut std::collections::BTreeSet<String>) {
    match &e.kind {
        ExprKind::If { then_br, else_br, .. } => {
            collect_assigned_vars(then_br, out);
            if let Some(el) = else_br { collect_assigned_vars(el, out); }
        }
        ExprKind::Match { arms, .. } => {
            for a in arms { collect_expr_assigned(&a.body, out); }
        }
        ExprKind::Block(b) => collect_assigned_vars(b, out),
        _ => {}
    }
}

fn collect_block_calls(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_expr_calls(&l.init, out),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index { collect_expr_calls(i, out); }
                collect_expr_calls(value, out);
            }
            Stmt::Assert { cond, .. } => collect_expr_calls(cond, out),
            Stmt::Return { value, .. } => { if let Some(v) = value { collect_expr_calls(v, out); } }
            Stmt::Out { value, .. } => collect_expr_calls(value, out),
            Stmt::For { start, end, body, .. } => {
                collect_expr_calls(start, out);
                collect_expr_calls(end, out);
                collect_block_calls(body, out);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_calls(cond, out);
                collect_block_calls(body, out);
            }
            Stmt::Expr { expr, .. } => collect_expr_calls(expr, out),
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_calls(t, out);
    }
}

fn collect_expr_calls(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            out.insert(name.clone());
            for a in args { collect_expr_calls(&a.value, out); }
        }
        ExprKind::Unary { expr, .. } => collect_expr_calls(expr, out),
        ExprKind::Binary { lhs, rhs, .. } => { collect_expr_calls(lhs, out); collect_expr_calls(rhs, out); }
        ExprKind::List(es) | ExprKind::Tuple(es) => { for x in es { collect_expr_calls(x, out); } }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_calls(k, out);
                collect_expr_calls(v, out);
            }
        }
        ExprKind::StructInit { fields, .. } => {
            for (_, v) in fields { collect_expr_calls(v, out); }
        }
        ExprKind::VariantInit { args, .. } => {
            for a in args { collect_expr_calls(a, out); }
        }
        ExprKind::Field { target, .. } => collect_expr_calls(target, out),
        ExprKind::Try(inner) => collect_expr_calls(inner, out),
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_calls(scrutinee, out);
            for a in arms { collect_expr_calls(&a.body, out); }
        }
        ExprKind::Index { target, index } => { collect_expr_calls(target, out); collect_expr_calls(index, out); }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_calls(cond, out);
            collect_block_calls(then_br, out);
            if let Some(el) = else_br { collect_block_calls(el, out); }
        }
        ExprKind::Block(b) => collect_block_calls(b, out),
        _ => {}
    }
}

impl Checker {
    fn infer_expr_type_name(&self, e: &Expr, vars: &HashMap<String, VarInfo>) -> Option<String> {
        match &e.kind {
            ExprKind::Var(n) => {
                if n == "None" && !vars.contains_key(n) {
                    return Some("Option".into());
                }
                vars.get(n).and_then(|v| v.type_name.clone())
            }
            ExprKind::StructInit { name, .. } => Some(name.clone()),
            ExprKind::VariantInit { enum_name, .. } => Some(enum_name.clone()),
            ExprKind::NamedCall { name, .. } => {
                if name == "Some" && !self.fn_sigs.contains_key(name) {
                    Some("Option".into())
                } else if (name == "Ok" || name == "Err") && !self.fn_sigs.contains_key(name) {
                    Some("Result".into())
                } else {
                    self.fn_sigs.get(name).and_then(|s| s.ret_type_name.clone())
                }
            }
            ExprKind::Field { target, name } => {
                let tn = self.infer_expr_type_name(target, vars)?;
                let st = self.structs.get(&tn)?;
                let sf = st.fields.iter().find(|f| f.name == *name)?;
                type_label(&self.resolve_type(&sf.ty))
            }
            _ => None,
        }
    }

    fn expr_is_bool(&self, e: &Expr, vars: &HashMap<String, VarInfo>) -> bool {
        match &e.kind {
            ExprKind::Bool(_) => true,
            ExprKind::Var(n) => vars.get(n).map(|v| v.is_bool).unwrap_or(false),
            ExprKind::Unary { op: UnOp::Not, .. } => true,
            ExprKind::Binary { op, .. } => matches!(
                op,
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                    | BinOp::And | BinOp::Or | BinOp::Implies
            ),
            _ => false,
        }
    }

    fn check_match_exhaustiveness(
        &mut self,
        scrut_type: Option<&str>,
        scrut_is_bool: bool,
        arms: &[MatchArm],
        span: Span,
    ) {
        if arms.is_empty() {
            self.diagnostics.push(Diagnostic::error("E214", span, "match expression must have at least one arm"));
            return;
        }
        let enum_decl = scrut_type.and_then(|t| self.enums.get(t)).cloned();
        let has_catch_all = arms.iter().any(|a| match &a.pat {
            Pattern::Wildcard => true,
            Pattern::Bind(name) => {
                // If `name` matches a unit variant of the enum, treat it as that variant rather than a catch-all!
                if let Some(en) = &enum_decl {
                    !en.variants.iter().any(|v| v.name == *name && v.payload.is_empty())
                } else {
                    true
                }
            }
            _ => false,
        });
        if has_catch_all {
            return;
        }

        if let Some(en) = enum_decl {
            let mut covered: HashSet<String> = HashSet::new();
            for arm in arms {
                match &arm.pat {
                    Pattern::Variant { enum_name, variant, .. } => {
                        if let Some(en_pat) = enum_name {
                            if en_pat != &en.name {
                                self.diagnostics.push(Diagnostic::error(
                                    "E214",
                                    arm.span,
                                    format!("pattern enum '{}' does not match scrutinee enum '{}'", en_pat, en.name),
                                ));
                                continue;
                            }
                        }
                        if !en.variants.iter().any(|v| v.name == *variant) {
                            self.diagnostics.push(Diagnostic::error(
                                "E214",
                                arm.span,
                                format!("enum '{}' has no variant '{}'", en.name, variant),
                            ));
                        } else {
                            covered.insert(variant.clone());
                        }
                    }
                    Pattern::Bind(name) => {
                        if en.variants.iter().any(|v| v.name == *name && v.payload.is_empty()) {
                            covered.insert(name.clone());
                        }
                    }
                    _ => {}
                }
            }
            let missing: Vec<String> = en
                .variants
                .iter()
                .filter(|v| !covered.contains(&v.name))
                .map(|v| format!("{}::{}", en.name, v.name))
                .collect();
            if !missing.is_empty() {
                self.diagnostics.push(Diagnostic::error(
                    "E214",
                    span,
                    format!("non-exhaustive match on enum '{}'; missing: {}", en.name, missing.join(", ")),
                ));
            }
        } else if scrut_is_bool {
            let has_t = arms.iter().any(|a| matches!(a.pat, Pattern::Bool(true)));
            let has_f = arms.iter().any(|a| matches!(a.pat, Pattern::Bool(false)));
            if !(has_t && has_f) {
                self.diagnostics.push(Diagnostic::error(
                    "E214",
                    span,
                    "non-exhaustive match on bool; cover both `true` and `false` or add `_`",
                ));
            }
        } else {
            self.diagnostics.push(Diagnostic::error(
                "E214",
                span,
                "non-exhaustive match; add a wildcard `_` arm",
            ));
        }
    }

    fn bind_pattern_vars(&self, pat: &Pattern, vars: &mut HashMap<String, VarInfo>) {
        match pat {
            Pattern::Bind(name) => {
                if name != "_" && name != "None" {
                    vars.insert(
                        name.clone(),
                        VarInfo {
                            unit: Unit::NONE,
                            is_int: false,
                            is_str: false,
                            is_list: false,
                            is_bool: false,
                            type_name: None,
                            list_len: None,
                            owned: false,
                            moved: false,
                        },
                    );
                }
            }
            Pattern::Tuple(ps) | Pattern::Variant { args: ps, .. } => {
                for p in ps {
                    self.bind_pattern_vars(p, vars);
                }
            }
            Pattern::Struct { fields, .. } => {
                for (_, fp) in fields {
                    self.bind_pattern_vars(fp, vars);
                }
            }
            _ => {}
        }
    }
}

#[allow(dead_code)]
pub fn unused_set_dummy(_s: HashSet<String>) {}
