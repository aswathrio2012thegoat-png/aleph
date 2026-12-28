//! ALEPH v0.7.0 Agent-Native Tooling, Fuzzing, Compatibility Front-End & Verified Corpus Generator.
//!
//! - Structured LLM-oriented JSON verification reports with repair hints
//! - Typed hole inspection (`hole("name")`) for partial-program refinement
//! - Refinement-aware property-based fuzz testing (`fuzz_program`)
//! - One-shot `refine` pipeline: parse -> parallel prove -> infer -> distill -> pack -> digest
//! - Project symbol/text search (sandboxed to `ALEPH_FS_ROOT` / cwd)
//! - Math / Python-like notation compatibility lowerer (`lower_compat`)
//! - Prover-filtered synthetic verified corpus generator (`generate_verified_corpus`)

use crate::ast::*;
use crate::ir;
use crate::json::Json;
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use crate::printer::{estimate_tokens, format_program, pack_ai};
use crate::prover_ext::{counterexample_json, emit_proof_certificate, infer_contracts, verify_program_parallel};
use crate::prune::distill_program;
use crate::span::Severity;
use crate::sym::as_num;
use crate::types::VerificationReport;
use crate::vm::run_program;
use std::env;
use std::fs;
use std::path::PathBuf;

/// Convert a verification report into structured JSON with repair hints designed for LLMs.
pub fn report_to_json(src: &str, report: &VerificationReport, prog: Option<&Program>) -> Json {
    let diags: Vec<Json> = report
        .diagnostics
        .iter()
        .map(|d| {
            let sev = match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Proof => "proof",
                Severity::Prune => "prune",
                Severity::Info => "info",
            };
            let auto_hint = d.hint.clone().unwrap_or_else(|| repair_hint_for_code(d.code).to_string());
            Json::obj(vec![
                ("severity", Json::s(sev)),
                ("code", Json::s(d.code)),
                ("line", Json::Num(d.span.line as f64)),
                ("col", Json::Num(d.span.col as f64)),
                ("message", Json::s(&d.message)),
                ("repair_hint", Json::s(auto_hint)),
            ])
        })
        .collect();
    let proofs: Vec<Json> = report.proofs.iter().map(counterexample_json).collect();
    let holes: Vec<Json> = prog.map(find_holes).unwrap_or_default();
    let effects = prog.map(crate::effects::effects_to_json).unwrap_or_else(|| Json::obj(vec![]));
    let ok = !report.has_errors() && report.unproved_count() == 0 && holes.is_empty();
    Json::obj(vec![
        ("ok", Json::Bool(ok)),
        ("source_sha256", Json::s(sha256_hex(src.as_bytes()))),
        ("proved", Json::Num(report.proved_count() as f64)),
        ("refuted", Json::Num(report.refuted_count() as f64)),
        ("unproved", Json::Num(report.unproved_count() as f64)),
        ("effects", effects),
        ("diagnostics", Json::Arr(diags)),
        ("proofs", Json::Arr(proofs)),
        ("holes", Json::Arr(holes)),
    ])
}

fn repair_hint_for_code(code: &str) -> &'static str {
    match code {
        "E001" | "E002" | "E003" | "E005" => "Fix lexical token (valid unit suffix, numeric literal, or UTF-8 symbol).",
        "E101" | "E102" | "E106" | "E107" => "Check ALEPH syntax: `fn name(x: int) -> int { ... }`, `h: own int`, balanced braces.",
        "E109" => "Reduce expression/block nesting depth below 64 levels.",
        "E201" | "E206" => "Align dimensional units (e.g. convert kJ/J or add explicit SI suffix); never compare unit values with non-zero dimensionless scalars.",
        "E204" => "Consume each `own` value at most once across all branches, never inside a loop, and do not reuse moved aliases.",
        "E210" => "Fix refinement bounds so `lo <= hi`.",
        "E211" => "Eliminate mutual recursion cycle or convert to iterative `while`/`for` loop.",
        "E212" => "Do not concatenate `str` with non-`str` values via `+`.",
        "E213" => "Ensure constant list index `i` satisfies `0 <= i < len(list)`.",
        "E214" => "Make `match` exhaustive by covering every enum variant / boolean branch or adding a wildcard `_ => ...` arm.",
        "E215" => "Use `?` only inside functions returning `Option<T>` or `Result<T, E>` matching the propagated error type.",
        "E216" | "E217" => "Supply all required struct fields with matching types and units; remove unknown fields.",
        "E218" => "Remove impure builtins/calls (`out`, `fs_*`, `http_*`, `ws_*`, `chan_*`, `db_insert`, `hole`) from functions required to be pure.",
        "E301" => "Break the circular `import` cycle by extracting shared types into a third module.",
        "E302" => "Use a relative `import` path that stays strictly inside the project root (no `..` or symlink escape).",
        "E303" => "Ensure the imported `.al` module file exists relative to the importing file.",
        _ => "Inspect the reported span and adjust types, units, or preconditions.",
    }
}

/// Locate typed program holes (`hole("name")` or `hole()`) for partial-program refinement.
pub fn find_holes(prog: &Program) -> Vec<Json> {
    let mut out = Vec::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            let ret_ctx = f.ret.as_ref().map(|r| crate::repl_lsp::format_type_public(r)).unwrap_or_else(|| "()".into());
            scan_block_holes(&f.name, &ret_ctx, &f.body, &mut out);
        }
    }
    out
}

fn scan_block_holes(owner: &str, ret_ctx: &str, b: &Block, out: &mut Vec<Json>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => scan_expr_holes(owner, ret_ctx, &l.init, out),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index { scan_expr_holes(owner, ret_ctx, i, out); }
                scan_expr_holes(owner, ret_ctx, value, out);
            }
            Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } => scan_expr_holes(owner, ret_ctx, v, out),
            Stmt::Assert { cond, .. } => scan_expr_holes(owner, ret_ctx, cond, out),
            Stmt::For { start, end, body, .. } => {
                scan_expr_holes(owner, ret_ctx, start, out);
                scan_expr_holes(owner, ret_ctx, end, out);
                scan_block_holes(owner, ret_ctx, body, out);
            }
            Stmt::While { cond, body, .. } => {
                scan_expr_holes(owner, ret_ctx, cond, out);
                scan_block_holes(owner, ret_ctx, body, out);
            }
            Stmt::Expr { expr, .. } => scan_expr_holes(owner, ret_ctx, expr, out),
            _ => {}
        }
    }
    if let Some(t) = &b.tail { scan_expr_holes(owner, ret_ctx, t, out); }
}

fn scan_expr_holes(owner: &str, ret_ctx: &str, e: &Expr, out: &mut Vec<Json>) {
    match &e.kind {
        ExprKind::NamedCall { name, args } if name == "hole" => {
            let label = args.first().and_then(|a| match &a.value.kind {
                ExprKind::Str(s) => Some(s.clone()),
                _ => None,
            }).unwrap_or_else(|| "unnamed".into());
            out.push(Json::obj(vec![
                ("fn", Json::s(owner)),
                ("fn_ret", Json::s(ret_ctx)),
                ("name", Json::s(label)),
                ("line", Json::Num(e.span.line as f64)),
                ("col", Json::Num(e.span.col as f64)),
                ("hint", Json::s(format!("Replace `hole(...)` in `{}` (returns `{}`) with a verified expression matching the enclosing type and unit.", owner, ret_ctx))),
            ]));
        }
        ExprKind::NamedCall { args, .. } => { for a in args { scan_expr_holes(owner, ret_ctx, &a.value, out); } }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => scan_expr_holes(owner, ret_ctx, expr, out),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Range(lhs, rhs) | ExprKind::RangeInclusive(lhs, rhs) => {
            scan_expr_holes(owner, ret_ctx, lhs, out);
            scan_expr_holes(owner, ret_ctx, rhs, out);
        }
        ExprKind::List(es) | ExprKind::Tuple(es) => { for x in es { scan_expr_holes(owner, ret_ctx, x, out); } }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                scan_expr_holes(owner, ret_ctx, k, out);
                scan_expr_holes(owner, ret_ctx, v, out);
            }
        }
        ExprKind::StructInit { fields, .. } => { for (_, v) in fields { scan_expr_holes(owner, ret_ctx, v, out); } }
        ExprKind::VariantInit { args, .. } => { for a in args { scan_expr_holes(owner, ret_ctx, a, out); } }
        ExprKind::Field { target, .. } => scan_expr_holes(owner, ret_ctx, target, out),
        ExprKind::Index { target, index } => {
            scan_expr_holes(owner, ret_ctx, target, out);
            scan_expr_holes(owner, ret_ctx, index, out);
        }
        ExprKind::If { cond, then_br, else_br } => {
            scan_expr_holes(owner, ret_ctx, cond, out);
            scan_block_holes(owner, ret_ctx, then_br, out);
            if let Some(el) = else_br { scan_block_holes(owner, ret_ctx, el, out); }
        }
        ExprKind::Match { scrutinee, arms } => {
            scan_expr_holes(owner, ret_ctx, scrutinee, out);
            for arm in arms {
                scan_expr_holes(owner, ret_ctx, &arm.body, out);
            }
        }
        ExprKind::Block(b) => scan_block_holes(owner, ret_ctx, b, out),
        _ => {}
    }
}

/// One-shot agent refinement loop: parse -> parallel prove -> infer -> effects -> distill -> pack -> cert.
pub fn refine_pipeline(src: &str) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let report = verify_program_parallel(&prog);
    let inferred = infer_contracts(&prog);
    let effects = crate::effects::effects_to_json(&prog);
    let distilled = distill_program(&prog, src);
    let dist_src = format_program(&distilled.distilled);
    let packed = pack_ai(&distilled.distilled);
    let cert = emit_proof_certificate(src, &report);

    let inf_json: Vec<Json> = inferred
        .iter()
        .map(|ic| {
            Json::obj(vec![
                ("target", Json::s(&ic.target)),
                ("kind", Json::s(ic.kind)),
                ("formula", Json::s(&ic.formula)),
                ("method", Json::s(ic.method)),
            ])
        })
        .collect();

    Ok(Json::obj(vec![
        ("verification", report_to_json(src, &report, Some(&prog))),
        ("effects", effects),
        ("inferred_contracts", Json::Arr(inf_json)),
        ("distilled_code", Json::s(&dist_src)),
        ("packed_alc1", Json::s(&packed)),
        ("tokens_before", Json::Num(estimate_tokens(src) as f64)),
        ("tokens_distilled", Json::Num(estimate_tokens(&dist_src) as f64)),
        ("tokens_packed", Json::Num(estimate_tokens(&packed) as f64)),
        ("certificate_sha256", cert.get("bundle_sha256").cloned().unwrap_or(Json::Null)),
    ]))
}

/// Deterministic PRNG (SplitMix64) for reproducible fuzzing & corpus generation.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        let u = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        lo + (hi - lo) * u
    }
    fn range_i64(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo { return lo; }
        let span = (hi as i128 - lo as i128 + 1) as u128;
        (lo as i128 + (self.next_u64() as u128 % span) as i128) as i64
    }
}

/// Property-based fuzz test for a single numeric function inside its declared parameter refinements.
pub fn fuzz_program(src: &str, fn_name_opt: Option<&str>, iters: usize) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let target = prog
        .items
        .iter()
        .find_map(|it| match it {
            Item::Fn(f) if fn_name_opt.map(|n| n == f.name).unwrap_or(f.name != "main" && !f.params.is_empty()) => Some(f),
            _ => None,
        })
        .ok_or("no target function with parameters found to fuzz")?;

    let n = iters.clamp(1, 2000);
    let mut rng = Rng(0xA1E9_F070_2026_1225);
    let mut passed = 0usize;
    let mut failures = Vec::new();

    for i in 0..n {
        let mut call_args = Vec::new();
        for p in &target.params {
            let is_int = matches!(p.ty.kind, TypeKind::Int);
            let (lo, hi) = match &p.ty.refine {
                Some(Refine::Range(lo_e, hi_e)) => (
                    as_num(lo_e).filter(|x| x.is_finite()).unwrap_or(-100.0),
                    as_num(hi_e).filter(|x| x.is_finite()).unwrap_or(100.0),
                ),
                _ => (-100.0, 100.0),
            };
            if is_int {
                let (li, hi_i) = (lo.ceil() as i64, hi.floor() as i64);
                let v = match i {
                    0 => li,
                    1 => hi_i,
                    2 if li <= 0 && hi_i >= 0 => 0,
                    _ => rng.range_i64(li, hi_i),
                };
                call_args.push(format!("{}", v));
            } else {
                let v = match i {
                    0 => lo,
                    1 => hi,
                    2 if lo <= 0.0 && hi >= 0.0 => 0.0,
                    _ => rng.range_f64(lo, hi),
                };
                let mut s = format!("{:.6}", v);
                if !s.contains('.') { s.push_str(".0"); }
                call_args.push(s);
            }
        }
        let harness = format!("{}\nfn main() {{ out {}({}) }}\n", strip_main(src), target.name, call_args.join(", "));
        let hp = match parse(&harness) {
            Ok(p) => p,
            Err(e) => return Err(format!("fuzz harness parse error: {}", e)),
        };
        match run_program(&hp) {
            Ok(_) => passed += 1,
            Err(err) => {
                failures.push(Json::obj(vec![
                    ("iter", Json::Num(i as f64)),
                    ("args", Json::s(call_args.join(", "))),
                    ("error", Json::s(err)),
                ]));
                if failures.len() >= 5 { break; }
            }
        }
    }

    Ok(Json::obj(vec![
        ("function", Json::s(&target.name)),
        ("iterations", Json::Num(n as f64)),
        ("passed", Json::Num(passed as f64)),
        ("failures", Json::Arr(failures)),
    ]))
}

fn strip_main(src: &str) -> String {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut depth = 0i32;
    for line in src.lines() {
        let t = line.trim();
        if !skipping && (t.starts_with("fn main(") || t.starts_with("pub fn main(")) {
            skipping = true;
            depth = line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if depth <= 0 { skipping = false; }
            continue;
        }
        if skipping {
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if depth <= 0 { skipping = false; }
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

/// Sandboxed substring search across project `.al` / `.rs` / `.md` / `.json` files.
pub fn project_search(query: &str, max_hits: usize) -> Result<Json, String> {
    let root_raw = env::var("ALEPH_FS_ROOT").ok().filter(|s| !s.trim().is_empty()).map(PathBuf::from)
        .unwrap_or(env::current_dir().map_err(|e| e.to_string())?);
    project_search_in(&root_raw, query, max_hits)
}

pub(crate) fn project_search_in(root_raw: &std::path::Path, query: &str, max_hits: usize) -> Result<Json, String> {
    if query.is_empty() { return Err("search query must not be empty".into()); }
    let root = fs::canonicalize(root_raw).map_err(|e| e.to_string())?;
    let mut hits = Vec::new();
    let cap = max_hits.clamp(1, 200);
    fn walk(dir: &std::path::Path, root: &std::path::Path, q: &str, cap: usize, hits: &mut Vec<Json>) {
        if hits.len() >= cap { return; }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for ent in entries {
            if hits.len() >= cap { break; }
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "target" || name == "dist" || name == "__pycache__" {
                continue;
            }
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                let Ok(dp) = fs::canonicalize(&p) else { continue };
                if !dp.starts_with(root) { continue; }
                walk(&dp, root, q, cap, hits);
            } else if ft.is_file() {
                let Ok(fp) = fs::canonicalize(&p) else { continue };
                if !fp.starts_with(root) { continue; }
                let ext = fp.extension().and_then(|s| s.to_str()).unwrap_or("");
                if !matches!(ext, "al" | "alc" | "ir" | "rs" | "md" | "py" | "json" | "toml") { continue; }
                let Ok(meta) = fs::metadata(&fp) else { continue };
                if meta.len() > 2 * 1024 * 1024 { continue; }
                let Ok(text) = fs::read_to_string(&fp) else { continue };
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().to_string();
                for (ln, line) in text.lines().enumerate() {
                    if line.contains(q) {
                        hits.push(Json::obj(vec![
                            ("file", Json::s(&rel)),
                            ("line", Json::Num((ln + 1) as f64)),
                            ("snippet", Json::s(line.trim().chars().take(160).collect::<String>())),
                        ]));
                        if hits.len() >= cap { break; }
                    }
                }
            }
        }
    }
    walk(&root, &root, query, cap, &mut hits);
    Ok(Json::obj(vec![("query", Json::s(query)), ("hits", Json::Arr(hits))]))
}

/// Compatibility front-end: lower Unicode math notation & Python-like `def`/operators into core ALEPH.
pub fn lower_compat(src: &str) -> String {
    let mut s = src
        .replace('≤', "<=")
        .replace('≥', ">=")
        .replace('≠', "!=")
        .replace('→', "->")
        .replace('⇒', "=>")
        .replace('∧', "&&")
        .replace('∨', "||")
        .replace('¬', "!")
        .replace("**", "^")
        .replace("True", "true")
        .replace("False", "false");

    // Simple Python `def name(args):` single-indent block lowering
    let lines: Vec<String> = s.lines().map(|l| l.to_string()).collect();
    if lines.iter().any(|l| l.trim_start().starts_with("def ") && l.trim_end().ends_with(':')) {
        let mut out = Vec::new();
        let mut indent_stack: Vec<usize> = Vec::new();
        for raw in lines {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let indent = raw.chars().take_while(|c| *c == ' ').count();
            while let Some(&top) = indent_stack.last() {
                if indent <= top {
                    indent_stack.pop();
                    out.push("}".to_string());
                } else {
                    break;
                }
            }
            if let Some(rest) = trimmed.strip_prefix("def ").and_then(|r| r.strip_suffix(':')) {
                out.push(format!("fn {} {{", rest.trim()));
                indent_stack.push(indent);
            } else if let Some(rest) = trimmed.strip_prefix("if ").and_then(|r| r.strip_suffix(':')) {
                out.push(format!("if {} {{", rest.trim()));
                indent_stack.push(indent);
            } else if let Some(rest) = trimmed.strip_prefix("elif ").and_then(|r| r.strip_suffix(':')) {
                out.push(format!("else if {} {{", rest.trim()));
                indent_stack.push(indent);
            } else if trimmed == "else:" {
                out.push("else {".to_string());
                indent_stack.push(indent);
            } else if let Some(rest) = trimmed.strip_prefix("while ").and_then(|r| r.strip_suffix(':')) {
                out.push(format!("while {} {{", rest.trim()));
                indent_stack.push(indent);
            } else if let Some(rest) = trimmed.strip_prefix("print(").and_then(|r| r.strip_suffix(')')) {
                out.push(format!("  out {}", rest.trim()));
            } else {
                out.push(format!("  {}", trimmed));
            }
        }
        while indent_stack.pop().is_some() {
            out.push("}".to_string());
        }
        s = out.join("\n") + "\n";
    }
    s
}

/// Deterministic, prover-filtered synthetic corpus generator emitting verified JSONL lines.
pub fn generate_verified_corpus(count: usize) -> Vec<String> {
    let target = count.clamp(1, 200);
    let mut records = Vec::new();
    let mut rng = Rng(0x5EED_0700_A1E9_2026);
    let mut i = 0usize;

    while records.len() < target && i < target * 4 {
        let cat = i % 12;
        let a = rng.range_i64(1, 25);
        let b = rng.range_i64(1, 25);
        let (prompt, code) = match cat {
            0 => (
                format!("Prove that (x + {})^2 expands identically to x^2 + {}*x + {}", a, 2 * a, a * a),
                format!("prove binom_{}(x: float) {{ (x + {})^2 == x^2 + {} * x + {} }}\nfn main() {{ out 1 }}", i, a, 2 * a, a * a),
            ),
            1 => (
                format!("Write a unit-checked kinetic energy helper for mass [0..{}] kg and speed [-{}..{}] m/s", a * 10, b * 2, b * 2),
                format!(
                    "fn ke_{}(m: float[0..{}] kg, v: float[-{}..{}] mps) -> float post result >= 0 {{ 0.5 * m * v * v }}\nfn main() {{ out ke_{}({}kg, {}mps) }}",
                    i, a * 10, b * 2, b * 2, i, a, b
                ),
            ),
            2 => (
                format!("Write a refinement-safe division returning {}/d for d in [1..{}]", a * b, b + 10),
                format!(
                    "fn sdiv_{}(n: float, d: float[1..{}]) -> float {{ n / d }}\nfn main() {{ out sdiv_{}({}, {}) }}",
                    i, b + 10, i, a * b, b
                ),
            ),
            3 => (
                format!("Prove linear transitivity with offset {} and {}", a, b),
                format!(
                    "prove trans_{}(x: int, y: int) pre x <= y {{ x - {} <= y + {} }}\nfn main() {{ out 1 }}",
                    i, a, b
                ),
            ),
            4 => (
                format!("Compute exact sum 1..={} with verified non-negative inductive invariant", a),
                format!(
                    "fn main() {{ mut s = 0\n for k in 1..={} inv s >= 0 {{ s = s + k }}\n out s }}",
                    a
                ),
            ),
            5 => (
                format!("Write a terminating recursive countdown starting from {}", (a % 10) + 1),
                format!(
                    "fn sum_{}(n: int[0..12]) -> int decreases n {{ if n <= 0 {{ 0 }} else {{ n + sum_{}(n - 1) }} }}\nfn main() {{ out sum_{}({}) }}",
                    i, i, i, (a % 10) + 1
                ),
            ),
            6 => (
                format!("Use native Math Engine builtins to compute gcd({}, {}) and fib_exact({})", a * 6, b * 6, a + 10),
                format!(
                    "fn main() {{ out gcd({}, {})\n out fib_exact({}) }}",
                    a * 6, b * 6, a + 10
                ),
            ),
            7 => (
                format!("Prove quadratic discriminant non-negativity (x - {})^2 + {} >= 0", a, b),
                format!(
                    "prove sos_{}(x: float) {{ x * x - {} * x + {} >= 0 }}\nfn main() {{ out 1 }}",
                    i, 2 * a, a * a + b
                ),
            ),
            8 => (
                format!("Define a unit-checked struct Vec2_{} and shift its x field by {}m", i, a),
                format!(
                    "struct Vec2_{i} {{ x: float m, y: float m }}\nfn main() {{ let mut p: Vec2_{i} = Vec2_{i} {{ x: {b}.0m, y: 1.0m }}\n p.x += {a}.0m\n out p.x + p.y }}",
                    i = i, a = a, b = b
                ),
            ),
            9 => (
                format!("Define an enum Shape_{} and exhaustively match its area", i),
                format!(
                    "enum Shape_{i} {{ Point, Rect(int, int) }}\nfn area_{i}(s: Shape_{i}) -> int {{ return match s {{ Shape_{i}::Point => 0, Shape_{i}::Rect(w, h) => w * h }} }}\nfn main() {{ out area_{i}(Shape_{i}::Rect({a}, {b})) }}",
                    i = i, a = a, b = b
                ),
            ),
            10 => (
                "Write a safe integer division returning Result<int, str> and propagate with ?".to_string(),
                format!(
                    "fn sdiv_{i}(x: int, y: int) -> Result<int, str> {{ if y == 0 {{ return Err(\"zero\") }}\n return Ok(x / y) }}\nfn calc_{i}(x: int, y: int) -> Result<int, str> {{ let q = sdiv_{i}(x, y)?\n return Ok(q + {a}) }}\nfn main() {{ out match calc_{i}({ab}, {b}) {{ Ok(v) => v, Err(_) => -1 }} }}",
                    i = i, a = a, b = b, ab = a * b
                ),
            ),
            _ => (
                "Store and query scores in a typed map<str, int> using UFCS .get() and tuples".to_string(),
                format!(
                    "fn main() {{ let mut m: map<str, int> = {{\"a\": {a}, \"b\": {b}}}\n let t: (int, int) = (m.get(\"a\", 0), m.get(\"missing\", {a}))\n out t.0 + t.1 }}",
                    a = a, b = b
                ),
            ),
        };
        i += 1;

        let Ok(prog) = parse(&code) else { continue };
        let rep = verify_program_parallel(&prog);
        if rep.has_errors() || rep.unproved_count() > 0 {
            continue;
        }
        let Ok(vm_res) = run_program(&prog) else { continue };
        let packed = pack_ai(&prog);
        let ir_out = ir::emit_compact(&ir::optimize_and_validate(&ir::lower_program(&prog)).optimized);
        let effects = crate::effects::effects_to_json(&prog);
        let rec = Json::obj(vec![
            ("id", Json::Num(records.len() as f64)),
            ("source", Json::s("prover_filtered_synthetic_v0.8")),
            ("prompt", Json::s(prompt)),
            ("code", Json::s(&code)),
            ("alc1", Json::s(packed)),
            ("ir1", Json::s(ir_out)),
            ("effects", effects),
            ("proved", Json::Num(rep.proved_count() as f64)),
            ("outputs", Json::Arr(vm_res.outputs.into_iter().map(Json::s).collect())),
            ("sha256", Json::s(sha256_hex(code.as_bytes()))),
        ]);
        records.push(rec.stringify());
    }
    records
}
