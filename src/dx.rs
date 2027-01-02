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

fn diag_entry_json(source: &str, d: &Diagnostic) -> Json {
    let sev = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info | Severity::Proof | Severity::Prune => "info",
    };
    Json::obj(vec![
        ("source", Json::s(source)),
        ("code", Json::s(d.code)),
        ("severity", Json::s(sev)),
        ("line", Json::Num(d.span.line as f64)),
        ("col", Json::Num(d.span.col as f64)),
        ("message", Json::s(&d.message)),
        ("hint", d.hint.as_deref().map(Json::s).unwrap_or(Json::Null)),
    ])
}

/// Fast unified safety & style report for editors/agents combining:
/// - `dx::lint_program` (`L001..L007`)
/// - `asme::analyze_program` (`S001..S009`)
/// - `aes::analyze_capabilities` (`C001`/`C002` + per-fn capability/failure summaries)
pub fn lint_program_json_with_safety(src: &str) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let lint_diags = lint_program(&prog);
    let asme_rep = crate::asme::analyze_program(&prog);
    let aes_rep = crate::aes::analyze_capabilities(&prog, None, None);

    let mut all_diags = Vec::with_capacity(
        lint_diags.len() + asme_rep.diagnostics.len() + aes_rep.diagnostics.len(),
    );
    let mut error_count = 0usize;
    let mut warning_count = 0usize;
    for (source, slice) in [
        ("lint", lint_diags.as_slice()),
        ("asme", asme_rep.diagnostics.as_slice()),
        ("aes", aes_rep.diagnostics.as_slice()),
    ] {
        for d in slice {
            match d.severity {
                Severity::Error => error_count += 1,
                Severity::Warning => warning_count += 1,
                _ => {}
            }
            all_diags.push(diag_entry_json(source, d));
        }
    }

    Ok(Json::obj(vec![
        ("ok", Json::Bool(error_count == 0)),
        ("error_count", Json::Num(error_count as f64)),
        ("warning_count", Json::Num(warning_count as f64)),
        ("lint", lint_to_json(&lint_diags)),
        ("memory", asme_rep.to_json()),
        ("capabilities", aes_rep.to_json()),
        ("diagnostics", Json::Arr(all_diags)),
    ]))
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
    use std::path::Component;
    let p = raw.trim();
    if p.is_empty()
        || p.starts_with('/')
        || p.starts_with('\\')
        || p.contains("..")
        || p.contains('\0')
        || (p.len() >= 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic())
    {
        return Err(format!("unsafe manifest path rejected: '{}'", raw));
    }
    let norm = p.replace('\\', "/");
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("unsafe manifest path rejected: '{}'", raw));
            }
        }
    }
    Ok(norm)
}

fn check_no_symlink_components(root: &Path, rel: &str) -> Result<Option<String>, String> {
    use std::path::Component;
    let mut cur = root.to_path_buf();
    for comp in Path::new(rel).components() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            if let Ok(meta) = fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    return Ok(Some(format!("path component '{}' is a symlink (refused)", rel)));
                }
            }
        }
    }
    Ok(None)
}

fn parse_cap_set(arr: &[Json], label: &str) -> Result<BTreeSet<Cap>, String> {
    let mut caps = BTreeSet::new();
    for c in arr {
        let cs = c
            .as_str()
            .ok_or_else(|| format!("{} capability entry must be string", label))?;
        let cap = Cap::parse(cs).ok_or_else(|| format!("unknown capability '{}'", cs))?;
        caps.insert(cap);
    }
    Ok(caps)
}

/// Verify an `aleph.pkg.json` manifest offline: checks capability grants, path safety,
/// symlink refusal, and optional SHA-256 lockfile digests.
pub fn verify_package_manifest(manifest_path: &Path) -> Result<Json, String> {
    if fs::symlink_metadata(manifest_path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(format!(
            "manifest path '{}' is a symlink (refused)",
            manifest_path.display()
        ));
    }
    let raw = fs::read_to_string(manifest_path).map_err(|e| format!("cannot read manifest: {}", e))?;
    let j = parse_json(&raw)?;
    let name = j.get("name").and_then(|v| v.as_str()).ok_or("manifest missing 'name'")?;
    let version = j.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0");
    let pkg_root = manifest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let pkg_caps = match j.get("caps") {
        Some(v) => {
            let arr = v.as_arr().ok_or("manifest 'caps' must be an array")?;
            parse_cap_set(arr, "manifest")?
        }
        None => BTreeSet::new(),
    };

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
            if let Some(sym_issue) = check_no_symlink_components(pkg_root, &rel)? {
                issues.push(format!("dep '{}' {}", dn, sym_issue));
                continue;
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

/// Verify a multi-member `aleph.workspace.json` offline:
/// - Rejects `..`, absolute paths, Windows drive prefixes, and symlink escapes (on any path component).
/// - Enforces workspace-level capability ceiling (`caps`) across every member package.
/// - Verifies every member's `aleph.pkg.json` offline via `verify_package_manifest`.
pub fn verify_workspace_manifest(ws_path: &Path) -> Result<Json, String> {
    if fs::symlink_metadata(ws_path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(format!(
            "workspace manifest path '{}' is a symlink (refused)",
            ws_path.display()
        ));
    }
    let raw = fs::read_to_string(ws_path)
        .map_err(|e| format!("cannot read workspace manifest: {}", e))?;
    let j = parse_json(&raw)?;
    let name = j.get("name").and_then(|v| v.as_str()).unwrap_or("workspace");
    let version = j.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0");
    let ws_root = ws_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let ws_root_canon = fs::canonicalize(ws_root).ok();

    let ws_caps = match j.get("caps") {
        Some(v) => {
            let arr = v.as_arr().ok_or("workspace 'caps' must be an array")?;
            parse_cap_set(arr, "workspace")?
        }
        None => BTreeSet::new(),
    };

    let members_arr = j
        .get("members")
        .and_then(|v| v.as_arr())
        .ok_or("workspace manifest missing 'members' array")?;

    let mut issues: Vec<String> = Vec::new();
    let mut member_reports: Vec<Json> = Vec::new();
    let mut seen_paths: BTreeSet<String> = BTreeSet::new();
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut verified_members = 0usize;

    for m_val in members_arr {
        let raw_member = m_val
            .as_str()
            .ok_or("workspace member entry must be a string path")?;
        let rel = safe_rel_path(raw_member)?;
        if !seen_paths.insert(rel.clone()) {
            issues.push(format!("duplicate workspace member path '{}'", rel));
            continue;
        }
        if let Some(sym_issue) = check_no_symlink_components(ws_root, &rel)? {
            let msg = format!("member '{}' {}", raw_member, sym_issue);
            issues.push(msg.clone());
            member_reports.push(Json::obj(vec![
                ("path", Json::s(&rel)),
                ("ok", Json::Bool(false)),
                ("issues", Json::Arr(vec![Json::s(msg)])),
            ]));
            continue;
        }

        let candidate = ws_root.join(&rel);
        let manifest_path = if rel.ends_with("aleph.pkg.json") || candidate.is_file() {
            candidate
        } else {
            candidate.join("aleph.pkg.json")
        };

        if fs::symlink_metadata(&manifest_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            let msg = format!("member '{}' manifest '{}' is a symlink (refused)", raw_member, manifest_path.display());
            issues.push(msg.clone());
            member_reports.push(Json::obj(vec![
                ("path", Json::s(&rel)),
                ("ok", Json::Bool(false)),
                ("issues", Json::Arr(vec![Json::s(msg)])),
            ]));
            continue;
        }

        if let Some(ref root_canon) = ws_root_canon {
            if manifest_path.exists() {
                if let Ok(m_canon) = fs::canonicalize(&manifest_path) {
                    if !m_canon.starts_with(root_canon) {
                        let msg = format!("member '{}' escapes workspace root (refused)", raw_member);
                        issues.push(msg.clone());
                        member_reports.push(Json::obj(vec![
                            ("path", Json::s(&rel)),
                            ("ok", Json::Bool(false)),
                            ("issues", Json::Arr(vec![Json::s(msg)])),
                        ]));
                        continue;
                    }
                }
            }
        }

        match verify_package_manifest(&manifest_path) {
            Ok(rep) => {
                let m_name = rep
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(raw_member)
                    .to_string();
                let mut m_issues: Vec<String> = rep
                    .get("issues")
                    .and_then(|v| v.as_arr())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let m_caps_arr = rep
                    .get("caps")
                    .and_then(|v| v.as_arr())
                    .map(|a| a.to_vec())
                    .unwrap_or_default();
                for c_val in &m_caps_arr {
                    if let Some(cs) = c_val.as_str() {
                        match Cap::parse(cs) {
                            Some(cap) if !ws_caps.contains(&cap) => {
                                m_issues.push(format!(
                                    "capability '{}' exceeds workspace ceiling",
                                    cs
                                ));
                            }
                            None => {
                                m_issues.push(format!("unknown capability '{}'", cs));
                            }
                            _ => {}
                        }
                    }
                }
                if !seen_names.insert(m_name.clone()) {
                    m_issues.push(format!("duplicate workspace package name '{}'", m_name));
                }
                let m_ok = m_issues.is_empty()
                    && rep.get("ok").and_then(|v| v.as_bool()) == Some(true);
                if m_ok {
                    verified_members += 1;
                } else {
                    for mi in &m_issues {
                        issues.push(format!("member '{}': {}", m_name, mi));
                    }
                }
                member_reports.push(Json::obj(vec![
                    ("name", Json::s(&m_name)),
                    ("path", Json::s(&rel)),
                    ("ok", Json::Bool(m_ok)),
                    ("caps", Json::Arr(m_caps_arr)),
                    (
                        "verified_files",
                        rep.get("verified_files").cloned().unwrap_or(Json::Num(0.0)),
                    ),
                    (
                        "issues",
                        Json::Arr(m_issues.iter().map(|s| Json::s(s)).collect()),
                    ),
                ]));
            }
            Err(e) => {
                let msg = format!("member '{}': {}", raw_member, e);
                issues.push(msg.clone());
                member_reports.push(Json::obj(vec![
                    ("path", Json::s(&rel)),
                    ("ok", Json::Bool(false)),
                    ("issues", Json::Arr(vec![Json::s(msg)])),
                ]));
            }
        }
    }

    Ok(Json::obj(vec![
        ("ok", Json::Bool(issues.is_empty())),
        ("name", Json::s(name)),
        ("version", Json::s(version)),
        ("caps", Json::Arr(ws_caps.iter().map(|c| Json::s(c.as_str())).collect())),
        ("member_count", Json::Num(members_arr.len() as f64)),
        ("verified_members", Json::Num(verified_members as f64)),
        ("members", Json::Arr(member_reports)),
        ("issues", Json::Arr(issues.iter().map(|s| Json::s(s)).collect())),
    ]))
}
