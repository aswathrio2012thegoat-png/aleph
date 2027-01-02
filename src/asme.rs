//! ALEPH Safe Memory Engine (ASME) — Phase 2.
//!
//! Independent clean-room static ownership, move, borrow, field-sensitive, alias,
//! reference-origin, region-escape, and linear-resource checker over ALEPH ASTs.
//!
//! Diagnostic codes:
//! - `S001`: use after move
//! - `S002`: mutation conflicts with live borrow/view (field-sensitive)
//! - `S003`: mutating call conflicts with live view via interprocedural field summary
//! - `S004`: aliased mutable arguments in call
//! - `S005`: move out of indexed element (must clone/borrow)
//! - `S006`: borrowed view of local escapes via return
//! - `S007`: region/arena-scoped allocation escapes enclosing region or return
//! - `S008`: partial move field read or empty field left on exit
//! - `S009`: linear resource handle dropped without being consumed/closed/returned

use crate::ast::*;
use crate::ir::{lower_program, optimize_and_validate, IrReport};
use crate::json::Json;
use crate::span::{Diagnostic, Severity, Span};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarState {
    Live,
    Moved(Span),
    PartialMoved(BTreeSet<String>, Span),
    LinearOpen(String, Span),
    Consumed,
}

#[derive(Debug, Clone)]
struct Loan {
    holder: String,
    root_var: String,
    field: Option<String>,
    origin_vars: BTreeSet<String>,
    span: Span,
    last_use: usize,
}

#[derive(Debug, Clone, Default)]
pub struct FnMemorySummary {
    pub name: String,
    pub param_order: Vec<String>,
    pub mutated_params: BTreeSet<String>,
    pub mutated_fields: BTreeMap<String, BTreeSet<String>>, // param -> fields mutated ("*" means whole)
    pub consumed_params: BTreeSet<String>,
    pub return_origins: BTreeSet<String>, // param names a returned view may borrow from
}

#[derive(Debug, Clone)]
pub struct AsmeReport {
    pub diagnostics: Vec<Diagnostic>,
    pub summaries: BTreeMap<String, FnMemorySummary>,
}

impl AsmeReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn to_json(&self) -> Json {
        let diags = self
            .diagnostics
            .iter()
            .map(|d| {
                Json::obj(vec![
                    ("code", Json::s(d.code)),
                    ("line", Json::Num(d.span.line as f64)),
                    ("col", Json::Num(d.span.col as f64)),
                    ("message", Json::s(&d.message)),
                    ("hint", d.hint.as_deref().map(Json::s).unwrap_or(Json::Null)),
                ])
            })
            .collect();
        let sums = self
            .summaries
            .values()
            .map(|s| {
                let mf: Vec<(String, Json)> = s
                    .mutated_fields
                    .iter()
                    .map(|(k, fs)| {
                        (k.clone(), Json::Arr(fs.iter().map(|f| Json::s(f)).collect()))
                    })
                    .collect();
                (
                    s.name.clone(),
                    Json::obj(vec![
                        ("mutated_params", Json::Arr(s.mutated_params.iter().map(|x| Json::s(x)).collect())),
                        ("mutated_fields", Json::Obj(mf)),
                        ("consumed_params", Json::Arr(s.consumed_params.iter().map(|x| Json::s(x)).collect())),
                        ("return_origins", Json::Arr(s.return_origins.iter().map(|x| Json::s(x)).collect())),
                    ]),
                )
            })
            .collect();
        Json::obj(vec![
            ("ok", Json::Bool(!self.has_errors())),
            ("error_count", Json::Num(self.diagnostics.iter().filter(|d| d.severity == Severity::Error).count() as f64)),
            ("diagnostics", Json::Arr(diags)),
            ("summaries", Json::Obj(sums)),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct AsmeIrReport {
    pub memory: AsmeReport,
    pub ir: IrReport,
}

impl AsmeIrReport {
    pub fn ok(&self) -> bool {
        !self.memory.has_errors()
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("ok", Json::Bool(self.ok())),
            ("memory", self.memory.to_json()),
            ("ir_folded_constants", Json::Num(self.ir.folded_nodes as f64)),
            ("ir_sccs", Json::Num(self.ir.scc_cycles.len() as f64)),
        ])
    }
}

fn is_consuming_builtin(name: &str) -> bool {
    matches!(
        name,
        "move" | "consume" | "take" | "drop_val" | "release" | "close" | "fs_close" | "db_close" | "chan_close"
    )
}

fn is_linear_constructor(name: &str) -> Option<&'static str> {
    match name {
        "db_open" | "db_new" => Some("DbHandle"),
        "chan_new" => Some("Channel"),
        "fs_open" => Some("FileHandle"),
        "linear_new" => Some("LinearToken"),
        "mutex_new" => Some("MutexGuard"),
        _ => None,
    }
}

fn is_view_constructor(name: &str) -> bool {
    matches!(name, "view_of" | "borrow" | "get_view" | "map_get_view" | "slice_view")
}

fn is_region_call(name: &str) -> bool {
    matches!(name, "region" | "with_arena" | "arena_alloc" | "region_alloc")
}

fn collect_expr_vars(e: &Expr, out: &mut BTreeSet<String>) {
    match &e.kind {
        ExprKind::Var(v) => {
            out.insert(v.clone());
        }
        ExprKind::Field { target, .. } => collect_expr_vars(target, out),
        ExprKind::Index { target, index } => {
            collect_expr_vars(target, out);
            collect_expr_vars(index, out);
        }
        ExprKind::NamedCall { args, .. } => {
            for a in args {
                collect_expr_vars(&a.value, out);
            }
        }
        ExprKind::StructInit { fields, .. } => {
            for (_, v) in fields {
                collect_expr_vars(v, out);
            }
        }
        ExprKind::VariantInit { args, .. } | ExprKind::List(args) | ExprKind::Tuple(args) => {
            for a in args {
                collect_expr_vars(a, out);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                collect_expr_vars(k, out);
                collect_expr_vars(v, out);
            }
        }
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::Range(lhs, rhs)
        | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_expr_vars(lhs, out);
            collect_expr_vars(rhs, out);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => collect_expr_vars(expr, out),
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_vars(cond, out);
            collect_block_vars(then_br, out);
            if let Some(el) = else_br {
                collect_block_vars(el, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_vars(scrutinee, out);
            for a in arms {
                collect_expr_vars(&a.body, out);
            }
        }
        ExprKind::Block(b) => collect_block_vars(b, out),
        _ => {}
    }
}

fn collect_block_vars(b: &Block, out: &mut BTreeSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_expr_vars(&l.init, out),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index {
                    collect_expr_vars(i, out);
                }
                collect_expr_vars(value, out);
            }
            Stmt::Assert { cond, .. } => collect_expr_vars(cond, out),
            Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } | Stmt::Expr { expr: v, .. } => {
                collect_expr_vars(v, out);
            }
            Stmt::For { start, end, body, .. } => {
                collect_expr_vars(start, out);
                collect_expr_vars(end, out);
                collect_block_vars(body, out);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_vars(cond, out);
                collect_block_vars(body, out);
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_vars(t, out);
    }
}

/// Extract `(root_var, optional_field)` for simple places like `g` or `g.name`.
fn extract_place(e: &Expr) -> Option<(String, Option<String>)> {
    match &e.kind {
        ExprKind::Var(v) => Some((v.clone(), None)),
        ExprKind::Field { target, name } => {
            if let ExprKind::Var(v) = &target.kind {
                Some((v.clone(), Some(name.clone())))
            } else {
                None
            }
        }
        ExprKind::Index { target, .. } => {
            if let ExprKind::Var(v) = &target.kind {
                Some((v.clone(), Some("[]".into())))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Summarize parameter mutations, consumed params, and return origins across a function body.
fn summarize_fn(f: &FnDecl) -> FnMemorySummary {
    let param_order: Vec<String> = f.params.iter().map(|p| p.name.clone()).collect();
    let params: BTreeSet<String> = param_order.iter().cloned().collect();
    let mut sum = FnMemorySummary {
        name: f.name.clone(),
        param_order,
        ..Default::default()
    };
    let mut view_origins: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in &f.params {
        let mut s = BTreeSet::new();
        s.insert(p.name.clone());
        view_origins.insert(p.name.clone(), s);
    }
    summarize_block(&f.body, &params, &mut view_origins, &mut sum);
    sum
}

fn summarize_block(
    b: &Block,
    params: &BTreeSet<String>,
    view_origins: &mut BTreeMap<String, BTreeSet<String>>,
    sum: &mut FnMemorySummary,
) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                if let Some((root, _)) = extract_view_source(&l.init) {
                    if let Some(orig) = view_origins.get(&root).cloned() {
                        view_origins.insert(l.name.clone(), orig);
                    }
                }
                summarize_expr(&l.init, params, sum);
            }
            Stmt::Assign { name, field, value, .. } => {
                if params.contains(name) {
                    sum.mutated_params.insert(name.clone());
                    let entry = sum.mutated_fields.entry(name.clone()).or_default();
                    if let Some(f) = field {
                        entry.insert(f.clone());
                    } else {
                        entry.insert("*".into());
                    }
                }
                summarize_expr(value, params, sum);
            }
            Stmt::Return { value: Some(v), .. } => {
                if let Some((root, _)) = extract_view_source(v) {
                    if let Some(orig) = view_origins.get(&root) {
                        for o in orig {
                            if params.contains(o) {
                                sum.return_origins.insert(o.clone());
                            }
                        }
                    }
                }
                summarize_expr(v, params, sum);
            }
            Stmt::Out { value, .. } | Stmt::Expr { expr: value, .. } | Stmt::Assert { cond: value, .. } => {
                summarize_expr(value, params, sum);
            }
            Stmt::For { start, end, body, .. } => {
                summarize_expr(start, params, sum);
                summarize_expr(end, params, sum);
                summarize_block(body, params, view_origins, sum);
            }
            Stmt::While { cond, body, .. } => {
                summarize_expr(cond, params, sum);
                summarize_block(body, params, view_origins, sum);
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        if let Some((root, _)) = extract_view_source(t) {
            if let Some(orig) = view_origins.get(&root) {
                for o in orig {
                    if params.contains(o) {
                        sum.return_origins.insert(o.clone());
                    }
                }
            }
        }
        summarize_expr(t, params, sum);
    }
}

fn summarize_expr(e: &Expr, params: &BTreeSet<String>, sum: &mut FnMemorySummary) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            if is_consuming_builtin(name) {
                for a in args {
                    if let ExprKind::Var(v) = &a.value.kind {
                        if params.contains(v) {
                            sum.consumed_params.insert(v.clone());
                        }
                    }
                }
            }
            for a in args {
                summarize_expr(&a.value, params, sum);
            }
        }
        ExprKind::If { cond, then_br, else_br } => {
            summarize_expr(cond, params, sum);
            let mut m = BTreeMap::new();
            summarize_block(then_br, params, &mut m, sum);
            if let Some(el) = else_br {
                summarize_block(el, params, &mut m, sum);
            }
        }
        ExprKind::Block(b) => {
            let mut m = BTreeMap::new();
            summarize_block(b, params, &mut m, sum);
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            summarize_expr(lhs, params, sum);
            summarize_expr(rhs, params, sum);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) | ExprKind::Field { target: expr, .. } => {
            summarize_expr(expr, params, sum);
        }
        ExprKind::Match { scrutinee, arms } => {
            summarize_expr(scrutinee, params, sum);
            for a in arms {
                summarize_expr(&a.body, params, sum);
            }
        }
        _ => {}
    }
}

/// If `e` creates a borrow/view of a place, return `(root_var, field_opt)`.
fn extract_view_source(e: &Expr) -> Option<(String, Option<String>)> {
    match &e.kind {
        ExprKind::Field { .. } | ExprKind::Index { .. } => extract_place(e),
        ExprKind::NamedCall { name, args } if is_view_constructor(name) => {
            args.first().and_then(|a| extract_place(&a.value))
        }
        _ => None,
    }
}

fn is_region_expr(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::NamedCall { name, .. } if is_region_call(name))
}

fn compute_last_uses(stmts: &[Stmt], tail: Option<&Expr>) -> BTreeMap<String, usize> {
    let mut last = BTreeMap::new();
    for (idx, s) in stmts.iter().enumerate() {
        let mut vars = BTreeSet::new();
        match s {
            Stmt::Let(l) => collect_expr_vars(&l.init, &mut vars),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index {
                    collect_expr_vars(i, &mut vars);
                }
                collect_expr_vars(value, &mut vars);
            }
            Stmt::Assert { cond, .. } => collect_expr_vars(cond, &mut vars),
            Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } | Stmt::Expr { expr: v, .. } => {
                collect_expr_vars(v, &mut vars);
            }
            Stmt::For { start, end, body, .. } => {
                collect_expr_vars(start, &mut vars);
                collect_expr_vars(end, &mut vars);
                collect_block_vars(body, &mut vars);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_vars(cond, &mut vars);
                collect_block_vars(body, &mut vars);
            }
            Stmt::Return { value: None, .. } => {}
        }
        for v in vars {
            last.insert(v, idx);
        }
    }
    if let Some(t) = tail {
        let mut vars = BTreeSet::new();
        collect_expr_vars(t, &mut vars);
        for v in vars {
            last.insert(v, stmts.len());
        }
    }
    last
}

struct FnChecker<'a> {
    params: BTreeSet<String>,
    summaries: &'a BTreeMap<String, FnMemorySummary>,
    states: BTreeMap<String, VarState>,
    loans: Vec<Loan>,
    region_locals: BTreeSet<String>,
    region_depth: usize,
    diags: Vec<Diagnostic>,
}

impl<'a> FnChecker<'a> {
    fn check_block(&mut self, b: &Block, is_fn_root: bool) {
        let last_uses = compute_last_uses(&b.stmts, b.tail.as_deref());
        for (idx, stmt) in b.stmts.iter().enumerate() {
            match stmt {
                Stmt::Let(l) => {
                    // Check RHS reads/moves BEFORE registering new binding.
                    self.check_expr(&l.init, idx, false);

                    // Track linear resource construction.
                    if let ExprKind::NamedCall { name, .. } = &l.init.kind {
                        if let Some(res) = is_linear_constructor(name) {
                            self.states.insert(l.name.clone(), VarState::LinearOpen(res.into(), l.span));
                        } else if is_region_call(name) {
                            self.region_locals.insert(l.name.clone());
                            self.states.insert(l.name.clone(), VarState::Live);
                        } else {
                            self.states.insert(l.name.clone(), VarState::Live);
                        }
                    } else {
                        if self.region_depth > 0 || is_region_expr(&l.init) {
                            self.region_locals.insert(l.name.clone());
                        }
                        // Propagate region tag through simple alias `let y = x`.
                        if let ExprKind::Var(src) = &l.init.kind {
                            if self.region_locals.contains(src) {
                                self.region_locals.insert(l.name.clone());
                            }
                        }
                        self.states.insert(l.name.clone(), VarState::Live);
                    }

                    // Register borrow loan if RHS produces a view of an existing local/param.
                    if let Some((root, field)) = extract_view_source(&l.init) {
                        let holder_last = last_uses.get(&l.name).copied().unwrap_or(idx);
                        if holder_last > idx {
                            let mut orig = BTreeSet::new();
                            orig.insert(root.clone());
                            self.loans.push(Loan {
                                holder: l.name.clone(),
                                root_var: root,
                                field,
                                origin_vars: orig,
                                span: l.span,
                                last_use: holder_last,
                            });
                        }
                    }
                }
                Stmt::Assign { name, field, value, span, .. } => {
                    self.check_expr(value, idx, false);
                    // Region escape check: assigning region-local into outer non-region variable.
                    if let ExprKind::Var(src) = &value.kind {
                        if self.region_locals.contains(src) && !self.region_locals.contains(name) {
                            self.diags.push(
                                Diagnostic::error(
                                    "S007",
                                    *span,
                                    format!("region-scoped value '{}' escapes into outer binding '{}'", src, name),
                                )
                                .with_hint("Clone/copy data out of the region before exiting the arena scope."),
                            );
                        }
                    }
                    // Field-sensitive loan conflict check (S002).
                    self.check_write_conflict(name, field.as_deref(), idx, *span, "S002");

                    // Updating whole var or moved field restores Live state.
                    match self.states.get_mut(name) {
                        Some(VarState::PartialMoved(fields, _)) => {
                            if let Some(f) = field {
                                fields.remove(f);
                                if fields.is_empty() {
                                    self.states.insert(name.clone(), VarState::Live);
                                }
                            } else {
                                self.states.insert(name.clone(), VarState::Live);
                            }
                        }
                        Some(VarState::Moved(_)) if field.is_some() => {
                            self.diags.push(
                                Diagnostic::error(
                                    "S001",
                                    *span,
                                    format!("cannot assign field '{}' on moved value '{}'", field.as_deref().unwrap_or(""), name),
                                )
                                .with_hint("Reassign the whole struct before modifying individual fields."),
                            );
                        }
                        _ => {
                            if field.is_none() {
                                self.states.insert(name.clone(), VarState::Live);
                            }
                        }
                    }
                }
                Stmt::Return { value: Some(v), span } => {
                    self.check_escape(v, *span);
                    self.check_expr(v, idx, true);
                }
                Stmt::Return { value: None, .. } => {}
                Stmt::Assert { cond, .. } => self.check_expr(cond, idx, false),
                Stmt::Out { value, .. } | Stmt::Expr { expr: value, .. } => {
                    self.check_expr(value, idx, false);
                }
                Stmt::For { start, end, body, .. } => {
                    self.check_expr(start, idx, false);
                    self.check_expr(end, idx, false);
                    self.check_block(body, false);
                }
                Stmt::While { cond, body, .. } => {
                    self.check_expr(cond, idx, false);
                    self.check_block(body, false);
                }
            }
            // Expire loans whose holder has reached its last use.
            self.loans.retain(|ln| ln.last_use > idx);
        }

        if let Some(t) = &b.tail {
            let tail_idx = b.stmts.len();
            if is_fn_root {
                self.check_escape(t, t.span);
            }
            self.check_expr(t, tail_idx, is_fn_root);
        }

        if is_fn_root {
            // S008: empty partial-moved fields left on exit.
            let partials: Vec<(String, BTreeSet<String>, Span)> = self
                .states
                .iter()
                .filter_map(|(k, v)| match v {
                    VarState::PartialMoved(fs, sp) if !fs.is_empty() => Some((k.clone(), fs.clone(), *sp)),
                    _ => None,
                })
                .collect();
            for (var, fs, sp) in partials {
                let list: Vec<_> = fs.into_iter().collect();
                self.diags.push(
                    Diagnostic::error(
                        "S008",
                        sp,
                        format!("partially moved binding '{}' leaves field(s) {} empty on exit", var, list.join(", ")),
                    )
                    .with_hint("Refill moved fields before function exit or move the whole value."),
                );
            }

            // S009: linear handles dropped without being consumed/returned.
            let leaked: Vec<(String, String, Span)> = self
                .states
                .iter()
                .filter_map(|(k, v)| match v {
                    VarState::LinearOpen(res, sp) => Some((k.clone(), res.clone(), *sp)),
                    _ => None,
                })
                .collect();
            for (var, res, sp) in leaked {
                self.diags.push(
                    Diagnostic::error(
                        "S009",
                        sp,
                        format!("linear resource '{}' ({}) dropped without being closed, consumed, or returned", var, res),
                    )
                    .with_hint("Pass the handle to a closing/consuming call (e.g. `close(h)` / `db_close(h)`) or return it."),
                );
            }
        }
    }

    fn check_escape(&mut self, e: &Expr, span: Span) {
        if let Some((root, _)) = extract_view_source(e) {
            if self.region_locals.contains(&root) {
                self.diags.push(
                    Diagnostic::error(
                        "S007",
                        span,
                        format!("region-scoped value '{}' cannot escape via return", root),
                    )
                    .with_hint("Copy owned data out of the region before returning."),
                );
            } else if !self.params.contains(&root) && self.states.contains_key(&root) {
                self.diags.push(
                    Diagnostic::error(
                        "S006",
                        span,
                        format!("borrowed view derived from local '{}' escapes via return", root),
                    )
                    .with_hint("Return an owned copy or borrow from a function parameter instead."),
                );
            }
        } else if let ExprKind::Var(v) = &e.kind {
            if self.region_locals.contains(v) {
                self.diags.push(
                    Diagnostic::error(
                        "S007",
                        span,
                        format!("region-scoped allocation '{}' cannot escape via return", v),
                    )
                    .with_hint("Clone/materialize the value outside the region before returning."),
                );
            }
        }
    }

    fn check_write_conflict(
        &mut self,
        root: &str,
        field: Option<&str>,
        idx: usize,
        span: Span,
        code: &'static str,
    ) {
        for ln in &self.loans {
            if ln.last_use <= idx {
                continue;
            }
            if ln.root_var != root {
                continue;
            }
            let conflicts = match (ln.field.as_deref(), field) {
                (None, _) | (_, None) | (_, Some("*")) => true,
                (Some(lf), Some(wf)) => lf == wf,
            };
            if conflicts {
                let place_desc = match field {
                    Some(f) if f != "*" => format!("{}.{}", root, f),
                    _ => root.to_string(),
                };
                self.diags.push(
                    Diagnostic::error(
                        code,
                        span,
                        format!(
                            "cannot mutate '{}' while view '{}' borrows '{}{}' (active until stmt {})",
                            place_desc,
                            ln.holder,
                            ln.root_var,
                            ln.field.as_deref().map(|f| format!(".{}", f)).unwrap_or_default(),
                            ln.last_use
                        ),
                    )
                    .with_hint("Use the view before mutating, clone the borrowed field, or mutate a disjoint field."),
                );
            }
        }
    }

    fn check_read_state(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Var(v) => match self.states.get(v) {
                Some(VarState::Moved(sp)) => {
                    self.diags.push(
                        Diagnostic::error(
                            "S001",
                            e.span,
                            format!("use of moved value '{}' (moved at {}:{})", v, sp.line, sp.col),
                        )
                        .with_hint("Clone before moving, borrow instead of moving, or reassign before reuse."),
                    );
                }
                Some(VarState::Consumed) => {
                    self.diags.push(
                        Diagnostic::error("S001", e.span, format!("use of consumed linear resource '{}'", v))
                            .with_hint("Do not access linear handles after closing/consuming them."),
                    );
                }
                Some(VarState::PartialMoved(fs, _)) if !fs.is_empty() => {
                    let list: Vec<_> = fs.iter().cloned().collect();
                    self.diags.push(
                        Diagnostic::error(
                            "S008",
                            e.span,
                            format!("use of '{}' while field(s) {} are moved out", v, list.join(", ")),
                        )
                        .with_hint("Refill moved fields before reading the whole struct."),
                    );
                }
                _ => {}
            },
            ExprKind::Field { target, name } => {
                if let ExprKind::Var(v) = &target.kind {
                    match self.states.get(v) {
                        Some(VarState::PartialMoved(fs, sp)) if fs.contains(name) => {
                            self.diags.push(
                                Diagnostic::error(
                                    "S008",
                                    e.span,
                                    format!("read of moved field '{}.{}' (moved at {}:{})", v, name, sp.line, sp.col),
                                )
                                .with_hint("Reassign the field before reading it again."),
                            );
                        }
                        Some(VarState::Moved(sp)) => {
                            self.diags.push(
                                Diagnostic::error(
                                    "S001",
                                    e.span,
                                    format!("read of field '{}.{}' on moved value (moved at {}:{})", v, name, sp.line, sp.col),
                                ),
                            );
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn consume_expr(&mut self, e: &Expr, span: Span) {
        match &e.kind {
            ExprKind::Index { .. } => {
                self.diags.push(
                    Diagnostic::error(
                        "S005",
                        span,
                        "cannot move out of an indexed collection element",
                    )
                    .with_hint("Clone the element or borrow it instead of moving."),
                );
            }
            ExprKind::Var(v) => {
                match self.states.get(v) {
                    Some(VarState::Moved(_)) | Some(VarState::Consumed) => {
                        self.check_read_state(e);
                    }
                    Some(VarState::LinearOpen(_, _)) => {
                        self.states.insert(v.clone(), VarState::Consumed);
                    }
                    _ => {
                        self.states.insert(v.clone(), VarState::Moved(span));
                    }
                }
            }
            ExprKind::Field { target, name } => {
                if let ExprKind::Var(v) = &target.kind {
                    let entry = self
                        .states
                        .entry(v.clone())
                        .or_insert_with(|| VarState::PartialMoved(BTreeSet::new(), span));
                    match entry {
                        VarState::PartialMoved(fs, _) => {
                            fs.insert(name.clone());
                        }
                        VarState::Live => {
                            let mut fs = BTreeSet::new();
                            fs.insert(name.clone());
                            *entry = VarState::PartialMoved(fs, span);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn check_expr(&mut self, e: &Expr, idx: usize, is_return: bool) {
        match &e.kind {
            ExprKind::Var(_) | ExprKind::Field { .. } => {
                if is_return {
                    if let ExprKind::Var(v) = &e.kind {
                        if matches!(self.states.get(v), Some(VarState::LinearOpen(_, _))) {
                            self.states.insert(v.clone(), VarState::Consumed);
                            return;
                        }
                    }
                }
                self.check_read_state(e);
            }
            ExprKind::NamedCall { name, args } => {
                // Region scope block helper: `region({ ... })` / `with_arena({ ... })`
                if is_region_call(name) {
                    self.region_depth += 1;
                    for a in args {
                        self.check_expr(&a.value, idx, false);
                    }
                    self.region_depth -= 1;
                    return;
                }

                // First detect aliased mutable arguments (S004).
                let summary = self.summaries.get(name);
                if let Some(sum) = summary {
                    if !sum.mutated_params.is_empty() {
                        let mut seen_vars: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                        for (ai, a) in args.iter().enumerate() {
                            if let ExprKind::Var(v) = &a.value.kind {
                                seen_vars.entry(v.clone()).or_default().push(ai);
                            }
                        }
                        for (v, indices) in seen_vars {
                            if indices.len() > 1 {
                                let touches_mut = indices.iter().any(|&idx_i| {
                                    sum.param_order
                                        .get(idx_i)
                                        .map(|pn| sum.mutated_params.contains(pn))
                                        .unwrap_or(false)
                                });
                                if touches_mut {
                                    self.diags.push(
                                        Diagnostic::error(
                                            "S004",
                                            e.span,
                                            format!("aliased argument '{}' passed multiple times to mutating call '{}'", v, name),
                                        )
                                        .with_hint("Pass distinct bindings or clone the non-mutated copy."),
                                    );
                                }
                            }
                        }
                    }

                    // Interprocedural field-sensitive conflict check (S003) using exact param_order.
                    for (ai, a) in args.iter().enumerate() {
                        if let ExprKind::Var(v) = &a.value.kind {
                            if let Some(param_name) = sum.param_order.get(ai) {
                                if let Some(fields) = sum.mutated_fields.get(param_name) {
                                    for f in fields {
                                        self.check_write_conflict(v, Some(f.as_str()), idx, e.span, "S003");
                                    }
                                }
                            }
                        }
                    }
                }

                // Check argument expressions and handle moves using exact param_order.
                let is_consume_fn = is_consuming_builtin(name);
                for (ai, a) in args.iter().enumerate() {
                    if is_consume_fn {
                        self.consume_expr(&a.value, a.span);
                    } else if let Some(sum) = summary {
                        let consumes_slot = sum
                            .param_order
                            .get(ai)
                            .map(|pn| sum.consumed_params.contains(pn))
                            .unwrap_or(false);
                        if consumes_slot {
                            self.consume_expr(&a.value, a.span);
                        } else {
                            self.check_expr(&a.value, idx, false);
                        }
                    } else {
                        self.check_expr(&a.value, idx, false);
                    }
                }
            }
            ExprKind::Index { target, index } => {
                self.check_expr(target, idx, false);
                self.check_expr(index, idx, false);
            }
            ExprKind::Binary { lhs, rhs, .. }
            | ExprKind::Range(lhs, rhs)
            | ExprKind::RangeInclusive(lhs, rhs) => {
                self.check_expr(lhs, idx, false);
                self.check_expr(rhs, idx, false);
            }
            ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => self.check_expr(expr, idx, false),
            ExprKind::StructInit { fields, .. } => {
                for (_, v) in fields {
                    self.check_expr(v, idx, false);
                }
            }
            ExprKind::VariantInit { args, .. } | ExprKind::List(args) | ExprKind::Tuple(args) => {
                for a in args {
                    self.check_expr(a, idx, false);
                }
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    self.check_expr(k, idx, false);
                    self.check_expr(v, idx, false);
                }
            }
            ExprKind::If { cond, then_br, else_br } => {
                self.check_expr(cond, idx, false);
                let saved = self.states.clone();
                self.check_block(then_br, false);
                let after_then = self.states.clone();
                if let Some(el) = else_br {
                    self.states = saved;
                    self.check_block(el, false);
                    // Conservative merge: if moved in either branch, mark Moved.
                    for (k, tv) in after_then {
                        if matches!(tv, VarState::Moved(_) | VarState::Consumed) {
                            self.states.insert(k, tv);
                        }
                    }
                } else {
                    for (k, tv) in after_then {
                        if matches!(tv, VarState::Moved(_) | VarState::Consumed) {
                            self.states.insert(k, tv);
                        }
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_expr(scrutinee, idx, false);
                for a in arms {
                    self.check_expr(&a.body, idx, is_return);
                }
            }
            ExprKind::Block(b) => self.check_block(b, false),
            _ => {}
        }
    }
}

/// Analyze ownership, moves, borrows, field sensitivity, aliases, origins, region escape & linear handles.
pub fn analyze_program(prog: &Program) -> AsmeReport {
    let mut summaries = BTreeMap::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            summaries.insert(f.name.clone(), summarize_fn(f));
        }
    }

    let mut diagnostics = Vec::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut states = BTreeMap::new();
            let mut params = BTreeSet::new();
            for p in &f.params {
                params.insert(p.name.clone());
                states.insert(p.name.clone(), VarState::Live);
            }
            let mut checker = FnChecker {
                params,
                summaries: &summaries,
                states,
                loans: Vec::new(),
                region_locals: BTreeSet::new(),
                region_depth: 0,
                diags: Vec::new(),
            };
            checker.check_block(&f.body, true);
            diagnostics.extend(checker.diags);
        }
    }

    AsmeReport { diagnostics, summaries }
}

/// Integrated IR verification combining existing `@IR1` lowering/validation with ASME memory safety.
pub fn verify_with_ir(prog: &Program) -> AsmeIrReport {
    let memory = analyze_program(prog);
    let ir_prog = lower_program(prog);
    let ir = optimize_and_validate(&ir_prog);
    AsmeIrReport { memory, ir }
}
