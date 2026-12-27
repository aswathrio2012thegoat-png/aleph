//! ALEPH v0.8.0 Interactive REPL (`aleph repl`) & Stdio LSP Server (`aleph lsp`).
//!
//! Pure-Rust, zero external dependencies, reusing the existing lexer/parser,
//! formal verifier, prover contract inference, flat-arena VM, and RFC 8259 JSON engine.

use crate::ast::*;
use crate::json::{parse_json, Json};
use crate::mcp;
use crate::parser::parse;
use crate::printer::format_expr_str;
use crate::prover::ProofStatus;
use crate::prover_ext;
use crate::span::{Severity, Span};
use crate::types::verify_program;
use crate::vm::run_program;
use std::collections::HashMap;
use std::io::{self, BufRead, IsTerminal, Write};

const MAX_LSP_BODY_BYTES: usize = 16 * 1024 * 1024;

// ---------------------------------------------------------------------------
// 1. Interactive REPL (`aleph repl`)
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
pub struct ReplState {
    pub decls: Vec<String>,
    pub stmts: Vec<String>,
    pub pending: String,
}

impl ReplState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.decls.clear();
        self.stmts.clear();
        self.pending.clear();
    }

    fn assemble(&self, extra_decl: Option<&str>, extra_stmt: Option<&str>) -> String {
        let mut src = String::new();
        for d in &self.decls {
            src.push_str(d);
            src.push('\n');
        }
        if let Some(d) = extra_decl {
            src.push_str(d);
            src.push('\n');
        }
        src.push_str("fn main() {\n");
        for s in &self.stmts {
            src.push_str("  ");
            src.push_str(s);
            src.push('\n');
        }
        if let Some(s) = extra_stmt {
            src.push_str("  ");
            src.push_str(s);
            src.push('\n');
        }
        src.push_str("}\n");
        src
    }
}

fn brace_balance(s: &str) -> i32 {
    let mut bal = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for ch in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => bal += 1,
            '}' => bal -= 1,
            _ => {}
        }
    }
    bal
}

fn is_decl_start(trimmed: &str) -> bool {
    for kw in ["pub ", "fn ", "struct ", "enum ", "import ", "prove ", "type ", "alias "] {
        if trimmed.starts_with(kw) {
            return true;
        }
    }
    false
}

fn is_stmt_start(trimmed: &str) -> bool {
    for kw in ["let ", "mut ", "out ", "assert ", "for ", "while ", "return "] {
        if trimmed.starts_with(kw) {
            return true;
        }
    }
    false
}

fn is_assign_line(trimmed: &str) -> bool {
    if let Some(eq_idx) = trimmed.find('=') {
        let before = &trimmed[..eq_idx];
        let after = &trimmed[eq_idx + 1..];
        if after.starts_with('=') || before.ends_with(['!', '<', '>', '=']) {
            return false;
        }
        let lhs = before.trim_end_matches(['+', '-', '*', '/', '%']).trim();
        !lhs.is_empty()
            && lhs.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '[' || c == ']')
    } else {
        false
    }
}

/// Process one line in the REPL. Returns `Ok(Some(output))` to print, `Ok(None)` when awaiting
/// continuation lines or after quiet state updates, or `Err("__QUIT__")` when exiting.
pub fn repl_step(state: &mut ReplState, line: &str) -> Result<Option<String>, String> {
    let trimmed = line.trim();
    if state.pending.is_empty() {
        if trimmed.is_empty() {
            return Ok(None);
        }
        if trimmed.starts_with(':') {
            return match trimmed {
                ":quit" | ":exit" | ":q" => Err("__QUIT__".into()),
                ":clear" | ":reset" => {
                    state.clear();
                    Ok(Some("session cleared".into()))
                }
                ":help" | ":h" => Ok(Some(
                    "Commands: :check  :infer  :show  :clear  :quit  (enter decls, `let` bindings, or expressions)".into(),
                )),
                ":show" => {
                    let s = state.assemble(None, None);
                    Ok(Some(s.trim_end().to_string()))
                }
                ":check" => {
                    let src = state.assemble(None, None);
                    let prog = parse(&src).map_err(|d| d.to_string())?;
                    let rep = verify_program(&prog);
                    let mut out = Vec::new();
                    for d in &rep.diagnostics {
                        out.push(d.to_string());
                    }
                    out.push(format!(
                        "summary: {} proved, {} refuted, {} unproved, {} diagnostics",
                        rep.proved_count(),
                        rep.refuted_count(),
                        rep.unproved_count(),
                        rep.diagnostics.len()
                    ));
                    Ok(Some(out.join("\n")))
                }
                ":infer" => {
                    let src = state.assemble(None, None);
                    let prog = parse(&src).map_err(|d| d.to_string())?;
                    let inferred = prover_ext::infer_contracts(&prog);
                    if inferred.is_empty() {
                        Ok(Some("no additional contracts inferred".into()))
                    } else {
                        let lines: Vec<String> = inferred
                            .iter()
                            .map(|c| format!("{} [{}] {} ({})", c.target, c.kind, c.formula, c.method))
                            .collect();
                        Ok(Some(lines.join("\n")))
                    }
                }
                other => Err(format!("unknown command '{}' (try :help)", other)),
            };
        }
    }

    if !state.pending.is_empty() {
        state.pending.push('\n');
    }
    state.pending.push_str(line);

    let bal = brace_balance(&state.pending);
    if bal > 0 {
        return Ok(None);
    }
    let chunk = std::mem::take(&mut state.pending);
    let ctrim = chunk.trim();
    if ctrim.is_empty() {
        return Ok(None);
    }

    // Declaration (`fn`, `struct`, `enum`, `import`, `prove`, `type`, `alias`)
    if is_decl_start(ctrim) {
        let src = state.assemble(Some(ctrim), None);
        let prog = parse(&src).map_err(|d| d.to_string())?;
        let rep = verify_program(&prog);
        state.decls.push(ctrim.to_string());
        if rep.has_errors() {
            let msgs: Vec<String> = rep.diagnostics.iter().map(|d| d.to_string()).collect();
            return Ok(Some(format!("defined (with warnings/errors):\n{}", msgs.join("\n"))));
        }
        return Ok(Some(format!("ok ({} proved)", rep.proved_count())));
    }

    // Persistent `let` / `mut` binding or assignment
    if ctrim.starts_with("let ") || ctrim.starts_with("mut ") || is_assign_line(ctrim) {
        let src = state.assemble(None, Some(ctrim));
        let prog = parse(&src).map_err(|d| d.to_string())?;
        let rep = verify_program(&prog);
        if rep.has_errors() {
            let msgs: Vec<String> = rep.diagnostics.iter().map(|d| d.to_string()).collect();
            return Err(msgs.join("\n"));
        }
        run_program(&prog)?;
        state.stmts.push(ctrim.to_string());
        return Ok(None);
    }

    // Transient statement or expression: capture only newly emitted outputs
    let base_outputs = {
        let base_src = state.assemble(None, None);
        let base_prog = parse(&base_src).map_err(|d| d.to_string())?;
        run_program(&base_prog).map(|r| r.outputs.len()).unwrap_or(0)
    };
    let wrapped = if is_stmt_start(ctrim) {
        ctrim.to_string()
    } else {
        format!("out ({})", ctrim)
    };
    let src = state.assemble(None, Some(&wrapped));
    let prog = parse(&src).map_err(|d| d.to_string())?;
    let rep = verify_program(&prog);
    if rep.has_errors() {
        let msgs: Vec<String> = rep.diagnostics.iter().map(|d| d.to_string()).collect();
        return Err(msgs.join("\n"));
    }
    let res = run_program(&prog)?;
    if res.outputs.len() > base_outputs {
        Ok(Some(res.outputs[base_outputs..].join("\n")))
    } else {
        Ok(None)
    }
}

pub fn eval_repl_lines(lines: &[&str]) -> Vec<String> {
    let mut state = ReplState::new();
    let mut out = Vec::new();
    for line in lines {
        match repl_step(&mut state, line) {
            Ok(Some(s)) => out.push(s),
            Ok(None) => {}
            Err(e) if e == "__QUIT__" => break,
            Err(e) => out.push(format!("error: {}", e)),
        }
    }
    out
}

pub fn run_repl() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let interactive = stdin.is_terminal();
    let mut state = ReplState::new();
    if interactive {
        let _ = writeln!(stdout.lock(), "ALEPH v{} REPL — type :help for commands, :quit to exit", mcp::SERVER_VERSION);
    }
    let mut line = String::new();
    loop {
        if interactive {
            let prompt = if state.pending.is_empty() { "aleph> " } else { "...> " };
            let mut out = stdout.lock();
            let _ = out.write_all(prompt.as_bytes()).and_then(|_| out.flush());
        }
        line.clear();
        let n = stdin.lock().read_line(&mut line).map_err(|e| format!("stdin read error: {}", e))?;
        if n == 0 {
            break;
        }
        let trimmed_nl = line.trim_end_matches(['\r', '\n']);
        match repl_step(&mut state, trimmed_nl) {
            Ok(Some(s)) => {
                let mut out = stdout.lock();
                let _ = writeln!(out, "{}", s).and_then(|_| out.flush());
            }
            Ok(None) => {}
            Err(e) if e == "__QUIT__" => break,
            Err(e) => {
                let _ = writeln!(io::stderr(), "error: {}", e);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Language Server Protocol (`aleph lsp`, stdio Content-Length JSON-RPC 2.0)
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct LspState {
    pub docs: HashMap<String, String>,
    pub shutdown_requested: bool,
    pub exit_code: Option<i32>,
}

impl LspState {
    pub fn new() -> Self {
        Self::default()
    }
}

fn format_type_expr(t: &TypeExpr) -> String {
    let mut s = match &t.kind {
        TypeKind::Int => "int".into(),
        TypeKind::Float => "float".into(),
        TypeKind::Bool => "bool".into(),
        TypeKind::Str => "str".into(),
        TypeKind::UnitVoid => "()".into(),
        TypeKind::List(inner) => format!("list<{}>", format_type_expr(inner)),
        TypeKind::Map(k, v) => format!("map<{}, {}>", format_type_expr(k), format_type_expr(v)),
        TypeKind::Option(inner) => format!("Option<{}>", format_type_expr(inner)),
        TypeKind::Result(ok, err) => format!("Result<{}, {}>", format_type_expr(ok), format_type_expr(err)),
        TypeKind::Tuple(ts) => format!("({})", ts.iter().map(format_type_expr).collect::<Vec<_>>().join(", ")),
        TypeKind::Named(n) => n.clone(),
        TypeKind::Any => "any".into(),
    };
    if let Some(u) = &t.unit {
        s.push(' ');
        s.push_str(&u.to_string());
    }
    if let Some(r) = &t.refine {
        match r {
            Refine::Range(lo, hi) => s.push_str(&format!("[{}..{}]", format_expr_str(lo), format_expr_str(hi))),
            Refine::Pred(vn, pred) => s.push_str(&format!(" {{ {}: {} }}", vn, format_expr_str(pred))),
        }
    }
    if t.owned {
        s = format!("own {}", s);
    }
    s
}

fn lsp_range(span: Span) -> Json {
    let line0 = span.line.saturating_sub(1) as f64;
    let col0 = span.col.saturating_sub(1) as f64;
    let width = span.end.saturating_sub(span.start).max(1) as f64;
    Json::obj(vec![
        ("start", Json::obj(vec![("line", Json::Num(line0)), ("character", Json::Num(col0))])),
        ("end", Json::obj(vec![("line", Json::Num(line0)), ("character", Json::Num(col0 + width))])),
    ])
}

fn publish_diagnostics(uri: &str, src: &str) -> Json {
    let mut diags = Vec::new();
    match parse(src) {
        Err(d) => {
            diags.push(Json::obj(vec![
                ("range", lsp_range(d.span)),
                ("severity", Json::Num(1.0)),
                ("code", Json::s(d.code)),
                ("source", Json::s("aleph")),
                ("message", Json::s(d.message)),
            ]));
        }
        Ok(prog) => {
            let rep = verify_program(&prog);
            for d in &rep.diagnostics {
                let sev = match d.severity {
                    Severity::Error => 1.0,
                    Severity::Warning => 2.0,
                    Severity::Info | Severity::Proof | Severity::Prune => 3.0,
                };
                let mut msg = d.message.clone();
                if let Some(h) = &d.hint {
                    msg.push_str(&format!(" (hint: {})", h));
                }
                diags.push(Json::obj(vec![
                    ("range", lsp_range(d.span)),
                    ("severity", Json::Num(sev)),
                    ("code", Json::s(d.code)),
                    ("source", Json::s("aleph")),
                    ("message", Json::s(msg)),
                ]));
            }
            for p in &rep.proofs {
                if p.status == ProofStatus::Refuted {
                    diags.push(Json::obj(vec![
                        ("range", lsp_range(p.span)),
                        ("severity", Json::Num(1.0)),
                        ("code", Json::s("E299")),
                        ("source", Json::s("aleph-prover")),
                        ("message", Json::s(format!("Refuted {}: {}", p.label, p.detail))),
                    ]));
                }
            }
        }
    }
    Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("method", Json::s("textDocument/publishDiagnostics")),
        (
            "params",
            Json::obj(vec![
                ("uri", Json::s(uri)),
                ("diagnostics", Json::Arr(diags)),
            ]),
        ),
    ])
}

fn word_at(src: &str, line0: usize, col0: usize) -> Option<String> {
    let line = src.lines().nth(line0)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = col0.min(chars.len().saturating_sub(1));
    let is_id = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if !is_id(chars[idx]) && idx > 0 && is_id(chars[idx - 1]) {
        idx -= 1;
    }
    if !is_id(chars[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_id(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_id(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

fn hover_in_block(b: &Block, name: &str) -> Option<String> {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) if l.name == name => {
                let ty_s = l.ty.as_ref().map(format_type_expr).unwrap_or_else(|| "inferred".into());
                let kw = if l.mutable { "let mut" } else { "let" };
                return Some(format!("```aleph\n{} {}: {}\n```", kw, l.name, ty_s));
            }
            Stmt::For { body, .. } | Stmt::While { body, .. } => {
                if let Some(h) = hover_in_block(body, name) {
                    return Some(h);
                }
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { then_br, else_br, .. } = &expr.kind {
                    if let Some(h) = hover_in_block(then_br, name) {
                        return Some(h);
                    }
                    if let Some(el) = else_br {
                        if let Some(h) = hover_in_block(el, name) {
                            return Some(h);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

pub fn format_type_public(t: &TypeExpr) -> String {
    format_type_expr(t)
}

pub fn lsp_hover_markdown(src: &str, line0: usize, col0: usize) -> Option<String> {
    hover_info(src, line0, col0)
}

fn hover_info(src: &str, line0: usize, col0: usize) -> Option<String> {
    let word = word_at(src, line0, col0)?;
    let prog = parse(src).ok()?;
    let effects = crate::effects::infer_effects(&prog);
    let inferred = prover_ext::infer_contracts(&prog);
    for item in &prog.items {
        match item {
            Item::Fn(f) if f.name == word => {
                let ps: Vec<String> = f.params.iter().map(|p| format!("{}: {}", p.name, format_type_expr(&p.ty))).collect();
                let ret = f.ret.as_ref().map(|r| format!(" -> {}", format_type_expr(r))).unwrap_or_default();
                let mut doc = format!("```aleph\nfn {}({}){}\n```", f.name, ps.join(", "), ret);
                if let Some(eff) = effects.get(&f.name) {
                    doc.push_str(&format!("\n- `effects: {}`", eff.format()));
                }
                for pre in &f.pres {
                    doc.push_str(&format!("\n- `pre {}`", format_expr_str(pre)));
                }
                for post in &f.posts {
                    doc.push_str(&format!("\n- `post {}`", format_expr_str(post)));
                }
                for ic in inferred.iter().filter(|c| c.target == f.name && c.kind == "post") {
                    doc.push_str(&format!("\n- `inferred post: {}` ({})", ic.formula, ic.method));
                }
                return Some(doc);
            }
            Item::Struct(st) if st.name == word => {
                let fs: Vec<String> = st.fields.iter().map(|f| format!("  {}: {}", f.name, format_type_expr(&f.ty))).collect();
                return Some(format!("```aleph\nstruct {} {{\n{}\n}}\n```", st.name, fs.join(",\n")));
            }
            Item::Enum(en) if en.name == word => {
                let vs: Vec<String> = en
                    .variants
                    .iter()
                    .map(|v| {
                        if v.payload.is_empty() {
                            format!("  {}", v.name)
                        } else {
                            let ps: Vec<String> = v.payload.iter().map(format_type_expr).collect();
                            format!("  {}({})", v.name, ps.join(", "))
                        }
                    })
                    .collect();
                return Some(format!("```aleph\nenum {} {{\n{}\n}}\n```", en.name, vs.join(",\n")));
            }
            Item::Prove(p) if p.name == word => {
                return Some(format!("```aleph\nprove {} {{ {} }}\n```", p.name, format_expr_str(&p.goal)));
            }
            Item::Fn(f) => {
                for p in &f.params {
                    if p.name == word && f.span.line <= line0 + 1 {
                        return Some(format!("```aleph\nparam {}: {}\n```", p.name, format_type_expr(&p.ty)));
                    }
                }
                if let Some(h) = hover_in_block(&f.body, &word) {
                    return Some(h);
                }
            }
            _ => {}
        }
    }
    None
}

fn document_symbols(src: &str) -> Vec<Json> {
    let Ok(prog) = parse(src) else { return Vec::new() };
    let mut syms = Vec::new();
    for item in &prog.items {
        let (name, kind, span) = match item {
            Item::Fn(f) => (&f.name, 12.0, f.span),
            Item::Struct(s) => (&s.name, 23.0, s.span),
            Item::Enum(e) => (&e.name, 10.0, e.span),
            Item::Prove(p) => (&p.name, 12.0, p.span),
            _ => continue,
        };
        let r = lsp_range(span);
        syms.push(Json::obj(vec![
            ("name", Json::s(name)),
            ("kind", Json::Num(kind)),
            ("range", r.clone()),
            ("selectionRange", r),
        ]));
    }
    syms
}

fn jsonrpc_result(id: Json, result: Json) -> Json {
    Json::obj(vec![("jsonrpc", Json::s("2.0")), ("id", id), ("result", result)])
}

fn jsonrpc_error(id: Json, code: i32, msg: impl Into<String>) -> Json {
    Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("id", id),
        ("error", Json::obj(vec![("code", Json::Num(code as f64)), ("message", Json::s(msg))])),
    ])
}

/// Handle a single decoded LSP JSON-RPC message; returns zero or more outbound responses/notifications.
pub fn handle_lsp_message(state: &mut LspState, msg: &Json) -> Vec<Json> {
    let id = msg.get("id").cloned();
    let method = match msg.get("method").and_then(|m| m.as_str()) {
        Some(m) => m,
        None => return Vec::new(),
    };
    let params = msg.get("params");

    match method {
        "initialize" => {
            let caps = Json::obj(vec![
                ("textDocumentSync", Json::Num(1.0)),
                ("hoverProvider", Json::Bool(true)),
                ("documentSymbolProvider", Json::Bool(true)),
            ]);
            let res = Json::obj(vec![
                ("capabilities", caps),
                (
                    "serverInfo",
                    Json::obj(vec![("name", Json::s("aleph-lsp")), ("version", Json::s(mcp::SERVER_VERSION))]),
                ),
            ]);
            id.map(|i| vec![jsonrpc_result(i, res)]).unwrap_or_default()
        }
        "initialized" | "$/cancelRequest" => Vec::new(),
        "textDocument/didOpen" => {
            if let Some(td) = params.and_then(|p| p.get("textDocument")) {
                if let (Some(uri), Some(text)) = (td.get("uri").and_then(|v| v.as_str()), td.get("text").and_then(|v| v.as_str())) {
                    state.docs.insert(uri.to_string(), text.to_string());
                    return vec![publish_diagnostics(uri, text)];
                }
            }
            Vec::new()
        }
        "textDocument/didChange" => {
            if let (Some(uri), Some(changes)) = (
                params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str()),
                params.and_then(|p| p.get("contentChanges")).and_then(|c| c.as_arr()),
            ) {
                if let Some(text) = changes.last().and_then(|c| c.get("text")).and_then(|v| v.as_str()) {
                    state.docs.insert(uri.to_string(), text.to_string());
                    return vec![publish_diagnostics(uri, text)];
                }
            }
            Vec::new()
        }
        "textDocument/didClose" => {
            if let Some(uri) = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str()) {
                state.docs.remove(uri);
                return vec![Json::obj(vec![
                    ("jsonrpc", Json::s("2.0")),
                    ("method", Json::s("textDocument/publishDiagnostics")),
                    ("params", Json::obj(vec![("uri", Json::s(uri)), ("diagnostics", Json::Arr(Vec::new()))])),
                ])];
            }
            Vec::new()
        }
        "textDocument/hover" => {
            let Some(i) = id else { return Vec::new() };
            let uri = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str());
            let pos = params.and_then(|p| p.get("position"));
            let line0 = pos.and_then(|p| p.get("line")).and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(0);
            let col0 = pos.and_then(|p| p.get("character")).and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(0);
            let res = uri
                .and_then(|u| state.docs.get(u))
                .and_then(|src| hover_info(src, line0, col0))
                .map(|md| Json::obj(vec![("contents", Json::obj(vec![("kind", Json::s("markdown")), ("value", Json::s(md))]))]))
                .unwrap_or(Json::Null);
            vec![jsonrpc_result(i, res)]
        }
        "textDocument/documentSymbol" => {
            let Some(i) = id else { return Vec::new() };
            let uri = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str());
            let syms = uri.and_then(|u| state.docs.get(u)).map(|s| document_symbols(s)).unwrap_or_default();
            vec![jsonrpc_result(i, Json::Arr(syms))]
        }
        "shutdown" => {
            state.shutdown_requested = true;
            id.map(|i| vec![jsonrpc_result(i, Json::Null)]).unwrap_or_default()
        }
        "exit" => {
            state.exit_code = Some(if state.shutdown_requested { 0 } else { 1 });
            Vec::new()
        }
        other => id.map(|i| vec![jsonrpc_error(i, -32601, format!("method not found: {}", other))]).unwrap_or_default(),
    }
}

fn read_lsp_frame(reader: &mut impl BufRead) -> Result<Option<String>, String> {
    let mut content_len: Option<usize> = None;
    let mut header = String::new();
    loop {
        header.clear();
        let n = reader.read_line(&mut header).map_err(|e| format!("LSP read error: {}", e))?;
        if n == 0 {
            return Ok(None);
        }
        let h = header.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                let len = v.trim().parse::<usize>().map_err(|_| "invalid Content-Length header".to_string())?;
                if len > MAX_LSP_BODY_BYTES {
                    return Err(format!("LSP Content-Length {} exceeds limit {}", len, MAX_LSP_BODY_BYTES));
                }
                content_len = Some(len);
            }
        }
    }
    let len = content_len.ok_or_else(|| "missing Content-Length header".to_string())?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).map_err(|e| format!("LSP body read error: {}", e))?;
    let body = String::from_utf8(buf).map_err(|_| "LSP body is not valid UTF-8".to_string())?;
    Ok(Some(body))
}

fn write_lsp_frame(writer: &mut impl Write, msg: &Json) -> Result<(), String> {
    let body = msg.stringify();
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body).map_err(|e| format!("LSP write error: {}", e))?;
    writer.flush().map_err(|e| format!("LSP flush error: {}", e))
}

pub fn run_lsp_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut state = LspState::new();

    loop {
        let Some(body) = read_lsp_frame(&mut reader)? else { break };
        match parse_json(&body) {
            Ok(msg) => {
                for resp in handle_lsp_message(&mut state, &msg) {
                    if let Err(e) = write_lsp_frame(&mut writer, &resp) {
                        if e.contains("Broken pipe") {
                            return Ok(());
                        }
                        return Err(e);
                    }
                }
                if let Some(code) = state.exit_code {
                    if code == 0 {
                        return Ok(());
                    }
                    return Err("LSP exited before shutdown".into());
                }
            }
            Err(e) => {
                let err = jsonrpc_error(Json::Null, -32700, format!("parse error: {}", e));
                let _ = write_lsp_frame(&mut writer, &err);
            }
        }
    }
    Ok(())
}
