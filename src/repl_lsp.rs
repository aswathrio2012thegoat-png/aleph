//! ALEPH v0.8.0 Interactive REPL (`aleph repl`) & Stdio LSP Server (`aleph lsp`).
//!
//! Pure-Rust, zero external dependencies, reusing the existing lexer/parser,
//! formal verifier, prover contract inference, flat-arena VM, and RFC 8259 JSON engine.

use crate::aes::{self, Cap};
use crate::asme;
use crate::ast::*;
use crate::dx;
use crate::effects;
use crate::expr_ops::format_type_expr;
use crate::json::{parse_json, Json};
use crate::parser::parse;
use crate::printer::{format_expr_str, format_program};
use crate::prover::ProofStatus;
use crate::prover_ext;
use crate::span::{Diagnostic, Severity, Span};
use crate::types::verify_program;
use crate::vm::run_program;
use std::collections::{BTreeSet, HashMap};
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
        let _ = writeln!(stdout.lock(), "ALEPH v{} REPL — type :help for commands, :quit to exit", env!("CARGO_PKG_VERSION"));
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
    pub allowed_caps: Option<BTreeSet<Cap>>,
    pub provided_caps: Option<BTreeSet<Cap>>,
    pub shutdown_requested: bool,
    pub exit_code: Option<i32>,
}

impl LspState {
    pub fn new() -> Self {
        Self::default()
    }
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

fn lsp_range_pos(start_line: usize, start_char: usize, end_line: usize, end_char: usize) -> Json {
    Json::obj(vec![
        ("start", Json::obj(vec![("line", Json::Num(start_line as f64)), ("character", Json::Num(start_char as f64))])),
        ("end", Json::obj(vec![("line", Json::Num(end_line as f64)), ("character", Json::Num(end_char as f64))])),
    ])
}

fn end_position(src: &str) -> (usize, usize) {
    let mut line = 0usize;
    let mut col_u16 = 0usize;
    for ch in src.chars() {
        if ch == '\n' {
            line += 1;
            col_u16 = 0;
        } else {
            col_u16 += ch.len_utf16();
        }
    }
    (line, col_u16)
}

fn pos_to_byte_offset(src: &str, target_line: usize, target_col_u16: usize) -> usize {
    let mut line = 0usize;
    let mut col_u16 = 0usize;
    for (idx, ch) in src.char_indices() {
        if line == target_line && col_u16 >= target_col_u16 {
            return idx;
        }
        if ch == '\n' {
            if line == target_line {
                return idx;
            }
            line += 1;
            col_u16 = 0;
        } else if line == target_line {
            let next_col = col_u16 + ch.len_utf16();
            if next_col > target_col_u16 {
                return idx;
            }
            col_u16 = next_col;
        }
    }
    src.len()
}

fn apply_content_change(current: &str, change: &Json) -> Option<String> {
    let new_text = change.get("text").and_then(|v| v.as_str())?;
    let Some(range) = change.get("range") else {
        return Some(new_text.to_string());
    };
    let s = range.get("start")?;
    let e = range.get("end")?;
    let s_line = s.get("line").and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(0);
    let s_char = s.get("character").and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(0);
    let e_line = e.get("line").and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(s_line);
    let e_char = e.get("character").and_then(|v| v.as_f64()).map(|n| n.max(0.0) as usize).unwrap_or(s_char);
    let start_b = pos_to_byte_offset(current, s_line, s_char);
    let end_b = pos_to_byte_offset(current, e_line, e_char).max(start_b);
    let mut updated = String::with_capacity(current.len() - (end_b - start_b) + new_text.len());
    updated.push_str(&current[..start_b]);
    updated.push_str(new_text);
    updated.push_str(&current[end_b..]);
    Some(updated)
}

fn diag_to_lsp(d: &Diagnostic, source: &str) -> Json {
    let sev = match d.severity {
        Severity::Error => 1.0,
        Severity::Warning => 2.0,
        Severity::Info | Severity::Proof | Severity::Prune => 3.0,
    };
    let mut msg = d.message.clone();
    if let Some(h) = &d.hint {
        msg.push_str(&format!(" (hint: {})", h));
    }
    Json::obj(vec![
        ("range", lsp_range(d.span)),
        ("severity", Json::Num(sev)),
        ("code", Json::s(d.code)),
        ("source", Json::s(source)),
        ("message", Json::s(msg)),
    ])
}

/// Collect LSP diagnostics across parse, types/prover, ASME (`S001..S009`),
/// AES (`C001`/`C002`), and DX lint (`L001..L007`).
pub fn lsp_diagnostics_for(
    src: &str,
    allowed_caps: Option<&BTreeSet<Cap>>,
    provided_caps: Option<&BTreeSet<Cap>>,
) -> Vec<Json> {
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
                diags.push(diag_to_lsp(d, "aleph"));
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
            let asme_rep = asme::analyze_program(&prog);
            for d in &asme_rep.diagnostics {
                diags.push(diag_to_lsp(d, "aleph-asme"));
            }
            let aes_rep = aes::analyze_capabilities(&prog, allowed_caps, provided_caps);
            for d in &aes_rep.diagnostics {
                diags.push(diag_to_lsp(d, "aleph-aes"));
            }
            let lint_diags = dx::lint_program(&prog);
            for d in &lint_diags {
                diags.push(diag_to_lsp(d, "aleph-lint"));
            }
        }
    }
    diags
}

fn publish_diagnostics_with_caps(
    uri: &str,
    src: &str,
    allowed_caps: Option<&BTreeSet<Cap>>,
    provided_caps: Option<&BTreeSet<Cap>>,
) -> Json {
    let diags = lsp_diagnostics_for(src, allowed_caps, provided_caps);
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

fn format_document_edits(src: &str) -> Option<Vec<Json>> {
    let prog = parse(src).ok()?;
    let formatted = format_program(&prog);
    let norm = |s: &str| s.replace("\r\n", "\n").trim_end().to_string();
    if norm(src) == norm(&formatted) {
        return Some(Vec::new());
    }
    let (end_line, end_col) = end_position(src);
    Some(vec![Json::obj(vec![
        ("range", lsp_range_pos(0, 0, end_line, end_col)),
        ("newText", Json::s(formatted)),
    ])])
}

fn code_action_edit(uri: &str, edits: Vec<Json>) -> Json {
    Json::obj(vec![("changes", Json::obj(vec![(uri, Json::Arr(edits))]))])
}

fn extract_quoted_name(msg: &str, prefix: &str) -> Option<String> {
    let rest = msg.strip_prefix(prefix)?;
    let end = rest.find('\'')?;
    let name = &rest[..end];
    if name.is_empty() { None } else { Some(name.to_string()) }
}

fn find_let_binding_col(line: &str, name: &str) -> Option<usize> {
    let code = line.split("//").next().unwrap_or(line);
    let bytes = code.as_bytes();
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for kw in ["let mut ", "let ", "mut "] {
        for (pos, _) in code.match_indices(kw) {
            let start = pos + kw.len();
            if code[start..].starts_with(name) {
                let end = start + name.len();
                let boundary_ok = end >= bytes.len() || !is_id(bytes[end]);
                if boundary_ok {
                    return Some(code[..start].encode_utf16().count());
                }
            }
        }
    }
    None
}

fn line_indent(line: &str) -> &str {
    let n = line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
    &line[..n]
}

fn build_code_actions(uri: &str, src: &str, diag_items: &[Json]) -> Vec<Json> {
    let lines: Vec<&str> = src.lines().collect();
    let mut actions = Vec::new();
    let mut added_hole_lines = BTreeSet::new();
    let mut added_e218_lines = BTreeSet::new();
    let mut saw_e218 = false;

    for d in diag_items {
        let code = d.get("code").and_then(|v| v.as_str()).unwrap_or("");
        let msg = d.get("message").and_then(|v| v.as_str()).unwrap_or("");
        let line0 = d
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0) as usize)
            .unwrap_or(0);

        match code {
            "L001" => {
                if let Some(name) = extract_quoted_name(msg, "unused local binding '") {
                    if !name.starts_with('_') {
                        if let Some(line) = lines.get(line0) {
                            if let Some(col_u16) = find_let_binding_col(line, &name) {
                                let edit = Json::obj(vec![
                                    ("range", lsp_range_pos(line0, col_u16, line0, col_u16)),
                                    ("newText", Json::s("_")),
                                ]);
                                actions.push(Json::obj(vec![
                                    ("title", Json::s(format!("Prefix unused binding '{}' with '_'", name))),
                                    ("kind", Json::s("quickfix")),
                                    ("isPreferred", Json::Bool(true)),
                                    ("diagnostics", Json::Arr(vec![d.clone()])),
                                    ("edit", code_action_edit(uri, vec![edit])),
                                ]));
                            }
                        }
                    }
                }
            }
            "L003" => {
                let target_line = (line0..lines.len()).find(|&idx| lines[idx].contains("hole("));
                if let Some(tl) = target_line {
                    if added_hole_lines.insert(tl) {
                        let indent = line_indent(lines[tl]);
                        let already_hinted = tl > 0 && lines[tl - 1].contains("TODO(aleph): fill hole()");
                        if !already_hinted {
                            let hint_line = format!(
                                "{}// TODO(aleph): fill hole() with a typed expression matching contract\n",
                                indent
                            );
                            let edit = Json::obj(vec![
                                ("range", lsp_range_pos(tl, 0, tl, 0)),
                                ("newText", Json::s(hint_line)),
                            ]);
                            actions.push(Json::obj(vec![
                                ("title", Json::s("Insert repair hint comment for hole()")),
                                ("kind", Json::s("quickfix")),
                                ("diagnostics", Json::Arr(vec![d.clone()])),
                                ("edit", code_action_edit(uri, vec![edit])),
                            ]));
                        }
                    }
                }
            }
            "E218" => {
                saw_e218 = true;
                if let Some(line) = lines.get(line0) {
                    if added_e218_lines.insert(line0) {
                        let indent = line_indent(line);
                        let hint_line = format!(
                            "{}// TODO(aleph): remove impure call or lift effect outside pure boundary (E218)\n",
                            indent
                        );
                        let edit = Json::obj(vec![
                            ("range", lsp_range_pos(line0, 0, line0, 0)),
                            ("newText", Json::s(hint_line)),
                        ]);
                        actions.push(Json::obj(vec![
                            ("title", Json::s("Insert purity remediation hint (E218)")),
                            ("kind", Json::s("quickfix")),
                            ("diagnostics", Json::Arr(vec![d.clone()])),
                            ("edit", code_action_edit(uri, vec![edit])),
                        ]));
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(fmt_edits) = format_document_edits(src) {
        if !fmt_edits.is_empty() {
            let kind = if saw_e218 { "quickfix" } else { "source.format" };
            actions.push(Json::obj(vec![
                ("title", Json::s("Format document (ALEPH canonical)")),
                ("kind", Json::s(kind)),
                ("isPreferred", Json::Bool(!saw_e218)),
                ("edit", code_action_edit(uri, fmt_edits)),
            ]));
        }
    }

    actions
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
    let effs = effects::infer_effects(&prog);
    let aes_rep = aes::analyze_capabilities(&prog, None, None);
    let asme_rep = asme::analyze_program(&prog);
    let inferred = prover_ext::infer_contracts(&prog);
    for item in &prog.items {
        match item {
            Item::Fn(f) if f.name == word => {
                let ps: Vec<String> = f.params.iter().map(|p| format!("{}: {}", p.name, format_type_expr(&p.ty))).collect();
                let ret = f.ret.as_ref().map(|r| format!(" -> {}", format_type_expr(r))).unwrap_or_default();
                let mut doc = format!("```aleph\nfn {}({}){}\n```", f.name, ps.join(", "), ret);
                if let Some(eff) = effs.get(&f.name) {
                    doc.push_str(&format!("\n- `effects: {}`", eff.format()));
                }
                if let Some(cap_sum) = aes_rep.functions.get(&f.name) {
                    if cap_sum.caps.is_empty() {
                        doc.push_str("\n- `capabilities: none`");
                    } else {
                        let cs: Vec<&str> = cap_sum.caps.iter().map(|c| c.as_str()).collect();
                        doc.push_str(&format!("\n- `capabilities: {}`", cs.join(", ")));
                    }
                    if !cap_sum.failures.is_empty() {
                        let fs: Vec<String> = cap_sum.failures.iter().map(|fk| fk.label()).collect();
                        doc.push_str(&format!("\n- `failures: {}`", fs.join(", ")));
                    }
                    if !cap_sum.provided_services.is_empty() {
                        let pv: Vec<&str> = cap_sum.provided_services.iter().map(|c| c.as_str()).collect();
                        doc.push_str(&format!("\n- `provides: {}`", pv.join(", ")));
                    }
                }
                if let Some(mem) = asme_rep.summaries.get(&f.name) {
                    let mut parts = Vec::new();
                    if !mem.mutated_params.is_empty() {
                        let ms: Vec<&str> = mem.mutated_params.iter().map(String::as_str).collect();
                        parts.push(format!("mutates=[{}]", ms.join(", ")));
                    }
                    if !mem.consumed_params.is_empty() {
                        let cs: Vec<&str> = mem.consumed_params.iter().map(String::as_str).collect();
                        parts.push(format!("consumes=[{}]", cs.join(", ")));
                    }
                    if !mem.return_origins.is_empty() {
                        let rs: Vec<&str> = mem.return_origins.iter().map(String::as_str).collect();
                        parts.push(format!("return_origins=[{}]", rs.join(", ")));
                    }
                    if parts.is_empty() {
                        doc.push_str("\n- `memory: read-only`");
                    } else {
                        doc.push_str(&format!("\n- `memory: {}`", parts.join(", ")));
                    }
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

fn parse_opt_cap_set(val: Option<&Json>) -> Option<BTreeSet<Cap>> {
    let arr = val?.as_arr()?;
    let mut set = BTreeSet::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            if let Some(c) = Cap::parse(s) {
                set.insert(c);
            }
        }
    }
    Some(set)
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
            if let Some(init_opts) = params.and_then(|p| p.get("initializationOptions")) {
                state.allowed_caps = parse_opt_cap_set(init_opts.get("allowed_caps"));
                state.provided_caps = parse_opt_cap_set(init_opts.get("provided_caps"));
            }
            let caps = Json::obj(vec![
                ("textDocumentSync", Json::Num(2.0)),
                ("hoverProvider", Json::Bool(true)),
                ("documentSymbolProvider", Json::Bool(true)),
                ("documentFormattingProvider", Json::Bool(true)),
                ("codeActionProvider", Json::Bool(true)),
            ]);
            let res = Json::obj(vec![
                ("capabilities", caps),
                (
                    "serverInfo",
                    Json::obj(vec![("name", Json::s("aleph-lsp")), ("version", Json::s(env!("CARGO_PKG_VERSION")))]),
                ),
            ]);
            id.map(|i| vec![jsonrpc_result(i, res)]).unwrap_or_default()
        }
        "initialized" | "$/cancelRequest" => Vec::new(),
        "textDocument/didOpen" => {
            if let Some(td) = params.and_then(|p| p.get("textDocument")) {
                if let (Some(uri), Some(text)) = (td.get("uri").and_then(|v| v.as_str()), td.get("text").and_then(|v| v.as_str())) {
                    state.docs.insert(uri.to_string(), text.to_string());
                    return vec![publish_diagnostics_with_caps(
                        uri,
                        text,
                        state.allowed_caps.as_ref(),
                        state.provided_caps.as_ref(),
                    )];
                }
            }
            Vec::new()
        }
        "textDocument/didChange" => {
            if let (Some(uri), Some(changes)) = (
                params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str()),
                params.and_then(|p| p.get("contentChanges")).and_then(|c| c.as_arr()),
            ) {
                let mut current = state.docs.get(uri).cloned().unwrap_or_default();
                let mut changed = false;
                for ch in changes {
                    if let Some(updated) = apply_content_change(&current, ch) {
                        current = updated;
                        changed = true;
                    }
                }
                if changed {
                    state.docs.insert(uri.to_string(), current.clone());
                    return vec![publish_diagnostics_with_caps(
                        uri,
                        &current,
                        state.allowed_caps.as_ref(),
                        state.provided_caps.as_ref(),
                    )];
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
        "textDocument/formatting" => {
            let Some(i) = id else { return Vec::new() };
            let uri = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str());
            let res = uri
                .and_then(|u| state.docs.get(u))
                .and_then(|src| format_document_edits(src))
                .map(Json::Arr)
                .unwrap_or(Json::Null);
            vec![jsonrpc_result(i, res)]
        }
        "textDocument/codeAction" => {
            let Some(i) = id else { return Vec::new() };
            let uri = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(|v| v.as_str());
            let ctx_diags = params
                .and_then(|p| p.get("context"))
                .and_then(|c| c.get("diagnostics"))
                .and_then(|d| d.as_arr())
                .unwrap_or(&[]);
            let actions = uri
                .and_then(|u| state.docs.get(u).map(|src| build_code_actions(u, src, ctx_diags)))
                .unwrap_or_default();
            vec![jsonrpc_result(i, Json::Arr(actions))]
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
