//! ALEPH Developer Experience Suite (DX) — Phase 5.
//!
//! Zero-crate implementations:
//! - Structured concurrency (`TaskScope` using `std::thread::scope`, bounded workers, cancellation).
//! - Compile-time `@derive` expander (`Eq`, `Show`, `Clone`, `Default` for `struct` decls).
//! - Canonical formatter idempotency check (`format_check`).
//! - Static linter (`L001..L007`: unused locals, dead private fns, `hole()`, nesting, shadowing,
//!   pure-named impure fn, empty branch).
//! - Offline package / workspace manifest & SHA-256 lockfile capability verifier.

use crate::aes::Cap;
use crate::ast::*;
use crate::effects::infer_effects;
use crate::json::{parse_json, Json};
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use crate::printer::format_program;
use crate::span::{Diagnostic, Severity, Span};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

// ---------- 1. Structured Concurrency (`TaskScope`) ----------

#[derive(Debug, Clone)]
pub struct ScopeResult<T> {
    pub results: Vec<Result<T, String>>,
    pub cancelled: bool,
    pub workers_used: usize,
}

/// Execute `tasks` concurrently with bounded workers (`1..=16`), deterministic index ordering,
/// cooperative cancellation via `AtomicBool`, and guaranteed join (zero leaked threads).
pub fn run_scoped_tasks<T, F>(
    tasks: Vec<F>,
    max_workers: usize,
    cancel_on_err: bool,
) -> ScopeResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AtomicBool) -> Result<T, String> + Send,
{
    let n = tasks.len();
    if n == 0 {
        return ScopeResult { results: Vec::new(), cancelled: false, workers_used: 0 };
    }
    let workers = max_workers.clamp(1, 16).min(n);
    let cancelled = AtomicBool::new(false);
    let queue: Mutex<Vec<(usize, F)>> = Mutex::new(tasks.into_iter().enumerate().rev().collect());
    let slots: Mutex<Vec<Option<Result<T, String>>>> = Mutex::new((0..n).map(|_| None).collect());

    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let q = &queue;
            let sl = &slots;
            let c = &cancelled;
            handles.push(s.spawn(move || loop {
                if c.load(Ordering::Acquire) {
                    break;
                }
                let next = q.lock().ok().and_then(|mut g| g.pop());
                let Some((idx, job)) = next else { break };
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(c)))
                    .unwrap_or_else(|_| Err("task panicked inside TaskScope".into()));
                if res.is_err() && cancel_on_err {
                    c.store(true, Ordering::Release);
                }
                if let Ok(mut guard) = sl.lock() {
                    guard[idx] = Some(res);
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });

    let was_cancelled = cancelled.load(Ordering::Acquire);
    let results = slots
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .map(|opt| opt.unwrap_or_else(|| Err("cancelled before start".into())))
        .collect();
    ScopeResult { results, cancelled: was_cancelled, workers_used: workers }
}

pub fn run_concurrency_demo(num_tasks: usize, max_workers: usize) -> Json {
    let n = num_tasks.clamp(1, 64);
    let jobs: Vec<_> = (0..n)
        .map(|i| {
            move |cancel: &AtomicBool| -> Result<u64, String> {
                if cancel.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                let mut acc = 0u64;
                for k in 0..=(i as u64 + 1) * 100 {
                    acc = acc.wrapping_add(k);
                }
                Ok(acc)
            }
        })
        .collect();
    let res = run_scoped_tasks(jobs, max_workers, true);
    let ok_count = res.results.iter().filter(|r| r.is_ok()).count();
    let checksum: u64 = res
        .results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .fold(0u64, |a, &b| a.wrapping_add(b));
    Json::obj(vec![
        ("tasks", Json::Num(n as f64)),
        ("workers_used", Json::Num(res.workers_used as f64)),
        ("ok_count", Json::Num(ok_count as f64)),
        ("cancelled", Json::Bool(res.cancelled)),
        ("checksum", Json::Num(checksum as f64)),
        ("deterministic_order", Json::Bool(true)),
    ])
}

// ---------- 2. Compile-Time `@derive` Expander ----------

fn default_literal_for_type(ty: &TypeExpr) -> &'static str {
    match &ty.kind {
        TypeKind::Int => "0",
        TypeKind::Float => "0.0",
        TypeKind::Bool => "false",
        TypeKind::Str => "\"\"",
        TypeKind::List(_) => "[]",
        _ => "0",
    }
}

fn type_label(ty: &TypeExpr) -> &'static str {
    match &ty.kind {
        TypeKind::Int => "int",
        TypeKind::Float => "float",
        TypeKind::Bool => "bool",
        TypeKind::Str => "str",
        _ => "int",
    }
}

/// Generate pure ALEPH helper functions (`Eq`, `Show`, `Clone`, `Default`) for a `struct`.
pub fn expand_derives(src: &str, type_name: &str, traits: &[&str]) -> Result<String, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let decl = prog
        .items
        .iter()
        .find_map(|it| match it {
            Item::Struct(s) if s.name == type_name => Some(s),
            _ => None,
        })
        .ok_or_else(|| format!("struct '{}' not found in source", type_name))?;

    let mut out = String::new();
    let mut emitted = BTreeSet::new();
    for raw in traits {
        let tr = raw.trim().to_ascii_lowercase();
        if !emitted.insert(tr.clone()) {
            continue;
        }
        match tr.as_str() {
            "eq" => {
                let cond = if decl.fields.is_empty() {
                    "true".to_string()
                } else {
                    decl.fields
                        .iter()
                        .map(|f| format!("a.{} == b.{}", f.name, f.name))
                        .collect::<Vec<_>>()
                        .join(" && ")
                };
                out.push_str(&format!(
                    "pub fn {}_eq(a: {}, b: {}) -> bool {{\n    return {};\n}}\n\n",
                    decl.name.to_lowercase(),
                    decl.name,
                    decl.name,
                    cond
                ));
            }
            "clone" => {
                let fields = decl
                    .fields
                    .iter()
                    .map(|f| format!("{}: a.{}", f.name, f.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "pub fn {}_clone(a: {}) -> {} {{\n    return {} {{ {} }};\n}}\n\n",
                    decl.name.to_lowercase(),
                    decl.name,
                    decl.name,
                    decl.name,
                    fields
                ));
            }
            "default" => {
                let fields = decl
                    .fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, default_literal_for_type(&f.ty)))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "pub fn {}_default() -> {} {{\n    return {} {{ {} }};\n}}\n\n",
                    decl.name.to_lowercase(),
                    decl.name,
                    decl.name,
                    fields
                ));
            }
            "show" | "debug" => {
                let parts = decl
                    .fields
                    .iter()
                    .map(|f| format!("{}:{}", f.name, type_label(&f.ty)))
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(&format!(
                    "pub fn {}_schema() -> str {{\n    return \"{}({})\";\n}}\n\n",
                    decl.name.to_lowercase(),
                    decl.name,
                    parts
                ));
            }
            other => return Err(format!("unsupported derive trait '{}' (supported: Eq, Clone, Default, Show)", other)),
        }
    }
    // Self-verify generated code parses cleanly!
    let combined = format!("{}\n{}", src.trim_end(), out);
    parse(&combined).map_err(|d| format!("derived code failed to parse: {}", d))?;
    Ok(out)
}

// ---------- 3. Canonical Formatter Check ----------

pub fn format_check(src: &str) -> Result<(bool, String), String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let formatted = format_program(&prog);
    let norm = |s: &str| s.replace("\r\n", "\n").trim_end().to_string();
    Ok((norm(src) == norm(&formatted), formatted))
}

// ---------- 4. Static Linter (`L001..L007`) ----------

fn collect_used_vars_expr(e: &Expr, used: &mut BTreeSet<String>, calls: &mut BTreeSet<String>, has_hole: &mut bool) {
    match &e.kind {
        ExprKind::Var(v) => { used.insert(v.clone()); }
        ExprKind::NamedCall { name, args } => {
            calls.insert(name.clone());
            if name == "hole" { *has_hole = true; }
            for a in args { collect_used_vars_expr(&a.value, used, calls, has_hole); }
        }
        ExprKind::Field { target, .. } => collect_used_vars_expr(target, used, calls, has_hole),
        ExprKind::Index { target, index } => {
            collect_used_vars_expr(target, used, calls, has_hole);
            collect_used_vars_expr(index, used, calls, has_hole);
        }
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Range(lhs, rhs) | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_used_vars_expr(lhs, used, calls, has_hole);
            collect_used_vars_expr(rhs, used, calls, has_hole);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => collect_used_vars_expr(expr, used, calls, has_hole),
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs { collect_used_vars_expr(x, used, calls, has_hole); }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                collect_used_vars_expr(k, used, calls, has_hole);
                collect_used_vars_expr(v, used, calls, has_hole);
            }
        }
        ExprKind::StructInit { fields, .. } => {
            for (_, v) in fields { collect_used_vars_expr(v, used, calls, has_hole); }
        }
        ExprKind::VariantInit { args, .. } => {
            for a in args { collect_used_vars_expr(a, used, calls, has_hole); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_used_vars_expr(cond, used, calls, has_hole);
            collect_used_vars_block(then_br, used, calls, has_hole);
            if let Some(el) = else_br { collect_used_vars_block(el, used, calls, has_hole); }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_used_vars_expr(scrutinee, used, calls, has_hole);
            for a in arms { collect_used_vars_expr(&a.body, used, calls, has_hole); }
        }
        ExprKind::Block(b) => collect_used_vars_block(b, used, calls, has_hole),
        _ => {}
    }
}

fn collect_used_vars_block(b: &Block, used: &mut BTreeSet<String>, calls: &mut BTreeSet<String>, has_hole: &mut bool) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_used_vars_expr(&l.init, used, calls, has_hole),
            Stmt::Assign { name, index, value, .. } => {
                used.insert(name.clone());
                if let Some(i) = index { collect_used_vars_expr(i, used, calls, has_hole); }
                collect_used_vars_expr(value, used, calls, has_hole);
            }
            Stmt::Assert { cond, .. } => collect_used_vars_expr(cond, used, calls, has_hole),
            Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } | Stmt::Expr { expr: v, .. } => {
                collect_used_vars_expr(v, used, calls, has_hole);
            }
            Stmt::For { start, end, body, .. } => {
                collect_used_vars_expr(start, used, calls, has_hole);
                collect_used_vars_expr(end, used, calls, has_hole);
                collect_used_vars_block(body, used, calls, has_hole);
            }
            Stmt::While { cond, body, .. } => {
                collect_used_vars_expr(cond, used, calls, has_hole);
                collect_used_vars_block(body, used, calls, has_hole);
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        collect_used_vars_expr(t, used, calls, has_hole);
    }
}

fn lint_block(
    b: &Block,
    depth: usize,
    seen_locals: &mut BTreeSet<String>,
    diags: &mut Vec<Diagnostic>,
) {
    if depth > 5 {
        diags.push(
            Diagnostic::warning("L004", b.span, format!("nesting depth {} exceeds recommended max 5", depth))
                .with_hint("Extract inner blocks into helper functions."),
        );
    }
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                if !l.name.starts_with('_') && seen_locals.contains(&l.name) {
                    diags.push(Diagnostic::warning("L005", l.span, format!("local '{}' shadows an earlier binding", l.name)));
                }
                seen_locals.insert(l.name.clone());
                if matches!(&l.init.kind, ExprKind::NamedCall { name, .. } if name == "hole") {
                    diags.push(Diagnostic::warning("L003", l.span, format!("unfinished hole() assigned to '{}'", l.name)));
                }
            }
            Stmt::For { body, .. } | Stmt::While { body, .. } => {
                let mut inner = seen_locals.clone();
                lint_block(body, depth + 1, &mut inner, diags);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { then_br, else_br, .. } = &expr.kind {
                    if then_br.stmts.is_empty() && then_br.tail.is_none() {
                        diags.push(Diagnostic::warning("L007", expr.span, "empty `if` branch"));
                    }
                    let mut inner = seen_locals.clone();
                    lint_block(then_br, depth + 1, &mut inner, diags);
                    if let Some(el) = else_br {
                        let mut inner2 = seen_locals.clone();
                        lint_block(el, depth + 1, &mut inner2, diags);
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn lint_program(prog: &Program) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let effs = infer_effects(prog);
    let mut all_calls = BTreeSet::new();
    let mut priv_fns: Vec<(String, Span)> = Vec::new();

    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut used = BTreeSet::new();
            let mut calls = BTreeSet::new();
            let mut has_hole = false;
            collect_used_vars_block(&f.body, &mut used, &mut calls, &mut has_hole);
            all_calls.extend(calls);

            if has_hole {
                diags.push(Diagnostic::warning("L003", f.span, format!("function '{}' contains incomplete hole()", f.name)));
            }
            if !f.is_pub && f.name != "main" {
                priv_fns.push((f.name.clone(), f.span));
            }
            // L001: unused let bindings inside function body (top-level).
            for s in &f.body.stmts {
                if let Stmt::Let(l) = s {
                    if !l.name.starts_with('_') && !used.contains(&l.name) {
                        diags.push(
                            Diagnostic::warning("L001", l.span, format!("unused local binding '{}'", l.name))
                                .with_hint("Prefix with '_' if intentionally unused."),
                        );
                    }
                }
            }
            // L006: pure-named fn calling side effects.
            if f.name.starts_with("pure_") {
                if let Some(eff) = effs.get(&f.name).copied() {
                    if !eff.is_pure() {
                        diags.push(Diagnostic::warning(
                            "L006",
                            f.span,
                            format!("function '{}' is named pure_* but has effects: {}", f.name, eff.format()),
                        ));
                    }
                }
            }
            let mut seen = BTreeSet::new();
            for p in &f.params { seen.insert(p.name.clone()); }
            lint_block(&f.body, 0, &mut seen, &mut diags);
        }
    }

    // L002: dead private functions.
    for (name, span) in priv_fns {
        if !all_calls.contains(&name) {
            diags.push(Diagnostic::warning("L002", span, format!("private function '{}' is never called", name)));
        }
    }
    diags
}

pub fn lint_to_json(diags: &[Diagnostic]) -> Json {
    Json::obj(vec![
        ("warning_count", Json::Num(diags.iter().filter(|d| d.severity == Severity::Warning).count() as f64)),
        ("diagnostics", Json::Arr(diags.iter().map(|d| Json::obj(vec![
            ("code", Json::s(d.code)),
            ("line", Json::Num(d.span.line as f64)),
            ("col", Json::Num(d.span.col as f64)),
            ("message", Json::s(&d.message)),
        ])).collect())),
    ])
}

// ---------- 5. Offline Package & Workspace Manager ----------

#[derive(Debug, Clone)]
pub struct PackageManifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub caps: BTreeSet<Cap>,
    pub deps: BTreeMap<String, (String, BTreeSet<Cap>)>, // name -> (rel_path, granted_caps)
    pub lock_digests: BTreeMap<String, String>,          // rel_path -> expected sha256
}

fn safe_rel_path(raw: &str) -> Result<String, String> {
    let p = raw.trim();
    if p.is_empty() || p.starts_with('/') || p.starts_with('\\') || p.contains("..") || p.contains('\0') {
        return Err(format!("unsafe manifest path rejected: '{}'", raw));
    }
    Ok(p.replace('\\', "/"))
}

/// Verify an `aleph.pkg.json` manifest offline: checks capability grants, path safety,
/// symlink refusal, and optional SHA-256 lockfile digests.
pub fn verify_package_manifest(manifest_path: &Path) -> Result<Json, String> {
    let raw = fs::read_to_string(manifest_path).map_err(|e| format!("cannot read manifest: {}", e))?;
    let j = parse_json(&raw)?;
    let name = j.get("name").and_then(|v| v.as_str()).ok_or("manifest missing 'name'")?;
    let version = j.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0");
    let pkg_root = manifest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let mut pkg_caps = BTreeSet::new();
    if let Some(arr) = j.get("caps").and_then(|v| v.as_arr()) {
        for c in arr {
            let cs = c.as_str().ok_or("capability entry must be string")?;
            let cap = Cap::parse(cs).ok_or_else(|| format!("unknown capability '{}'", cs))?;
            pkg_caps.insert(cap);
        }
    }

    let mut issues: Vec<String> = Vec::new();
    let mut verified_files = 0usize;

    if let Some(deps) = j.get("deps").and_then(|v| v.as_arr()) {
        for d in deps {
            let dn = d.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let dp = d.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let rel = safe_rel_path(dp)?;
            if let Some(dcaps) = d.get("caps").and_then(|v| v.as_arr()) {
                for dc in dcaps {
                    if let Some(s) = dc.as_str() {
                        match Cap::parse(s) {
                            Some(cap) if !pkg_caps.contains(&cap) => {
                                issues.push(format!("dep '{}' requests ungranted capability '{}'", dn, s));
                            }
                            None => issues.push(format!("dep '{}' names unknown capability '{}'", dn, s)),
                            _ => {}
                        }
                    }
                }
            }
            let target = pkg_root.join(&rel);
            if fs::symlink_metadata(&target).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                issues.push(format!("dep '{}' path '{}' is a symlink (refused)", dn, rel));
            } else if let Some(expected_sha) = d.get("sha256").and_then(|v| v.as_str()) {
                let bytes = fs::read(&target).map_err(|e| format!("dep '{}' missing '{}': {}", dn, rel, e))?;
                let actual = sha256_hex(&bytes);
                if actual != expected_sha {
                    issues.push(format!("dep '{}' SHA-256 mismatch (expected {}, got {})", dn, expected_sha, actual));
                } else {
                    verified_files += 1;
                }
            } else if target.exists() {
                verified_files += 1;
            } else {
                issues.push(format!("dep '{}' file '{}' not found", dn, rel));
            }
        }
    }

    Ok(Json::obj(vec![
        ("ok", Json::Bool(issues.is_empty())),
        ("name", Json::s(name)),
        ("version", Json::s(version)),
        ("caps", Json::Arr(pkg_caps.iter().map(|c| Json::s(c.as_str())).collect())),
        ("verified_files", Json::Num(verified_files as f64)),
        ("issues", Json::Arr(issues.iter().map(|s| Json::s(s)).collect())),
    ]))
}
