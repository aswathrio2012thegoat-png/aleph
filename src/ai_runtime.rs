//! ALEPH v0.8.0 Phase 8 — First-Class AI-Agent Runtime Primitives.
//!
//! Directly implements the agent-native capabilities requested for AI coding agents:
//! - Verified JSON repair (`json_repair`: markdown fences, comments, single/smart quotes,
//!   bare keys, trailing commas, truncated closers -> strict RFC 8259 validation)
//! - Recursive schema validation (`validate_schema`) for first-class `tool_call`
//! - Token-budgeted deterministic working memory (`AgentContext`: `ctx_new/put/get/tokens/compact`)
//! - Closed-loop hole filling (`fill_hole_in_source` -> re-parse, re-verify, effects, cert)
//! - IR1 agent query & rewrite engine (`ir_query`: `pure_fns`, `with_effect`, `deps`, `fold`, `match_arms`)
//! - Self-verifying portable proof bundles (`@ALEPH-BUNDLE-1`: source + `@ALC1` + `@IR1` + effects + `@ALEPH-CERT-1`)

use crate::agent::{find_holes, report_to_json};
use crate::ast::*;
use crate::effects;
use crate::ir;
use crate::json::{parse_json, Json};
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use crate::printer::{estimate_tokens, pack_ai};
use crate::prover_ext::{emit_proof_certificate, infer_contracts, verify_program_parallel, verify_proof_certificate};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// 1. Verified JSON Repair (strictly validated by crate::json::parse_json)
// ---------------------------------------------------------------------------

/// Repair common LLM-malformed JSON artifacts and strictly validate via RFC 8259 parser.
pub fn json_repair(raw: &str) -> Result<Json, String> {
    if let Ok(v) = parse_json(raw.trim()) {
        return Ok(v);
    }
    let mut s = raw.trim().to_string();

    // 1. Strip markdown code fences (```json ... ``` or ``` ... ```)
    if s.starts_with("```") {
        if let Some(nl) = s.find('\n') {
            s = s[nl + 1..].to_string();
        }
        if let Some(end) = s.rfind("```") {
            s.truncate(end);
        }
        s = s.trim().to_string();
    }

    // Extract outermost {...} or [...] if surrounded by prose
    if let (Some(first_obj), Some(first_arr)) = (s.find('{'), s.find('[')) {
        let start = first_obj.min(first_arr);
        if start > 0 {
            s = s[start..].to_string();
        }
    } else if let Some(start) = s.find('{').or_else(|| s.find('[')) {
        if start > 0 {
            s = s[start..].to_string();
        }
    }

    // 2. Normalize smart quotes outside strings & convert single-quoted strings + strip // comments
    let chars: Vec<char> = s.chars().collect();
    let mut norm = String::with_capacity(s.len() + 16);
    let mut i = 0usize;
    let mut in_dq = false;
    while i < chars.len() {
        let c = chars[i];
        if in_dq {
            if c == '\\' && i + 1 < chars.len() {
                norm.push(c);
                norm.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_dq = false;
            }
            norm.push(c);
            i += 1;
            continue;
        }
        match c {
            '“' | '”' => {
                norm.push('"');
                in_dq = !in_dq;
                i += 1;
            }
            '"' => {
                in_dq = true;
                norm.push('"');
                i += 1;
            }
            '‘' | '’' | '\'' => {
                // Convert single-quoted string to double-quoted JSON string
                norm.push('"');
                i += 1;
                while i < chars.len() {
                    let sc = chars[i];
                    if sc == '\\' && i + 1 < chars.len() {
                        norm.push(sc);
                        norm.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    if matches!(sc, '\'' | '’' | '‘') {
                        i += 1;
                        break;
                    }
                    if sc == '"' {
                        norm.push_str("\\\"");
                    } else {
                        norm.push(sc);
                    }
                    i += 1;
                }
                norm.push('"');
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '/' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            other => {
                norm.push(other);
                i += 1;
            }
        }
    }
    if in_dq {
        norm.push('"');
    }

    // 3. Quote unquoted identifier object keys ({foo: 1, bar_2: 2})
    let nchars: Vec<char> = norm.chars().collect();
    let mut quoted = String::with_capacity(norm.len() + 16);
    let mut j = 0usize;
    in_dq = false;
    while j < nchars.len() {
        let c = nchars[j];
        if in_dq {
            if c == '\\' && j + 1 < nchars.len() {
                quoted.push(c);
                quoted.push(nchars[j + 1]);
                j += 2;
                continue;
            }
            if c == '"' {
                in_dq = false;
            }
            quoted.push(c);
            j += 1;
            continue;
        }
        if c == '"' {
            in_dq = true;
            quoted.push('"');
            j += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = j;
            while j < nchars.len() && (nchars[j].is_ascii_alphanumeric() || nchars[j] == '_' || nchars[j] == '-') {
                j += 1;
            }
            let word: String = nchars[start..j].iter().collect();
            let mut k = j;
            while k < nchars.len() && nchars[k].is_whitespace() {
                k += 1;
            }
            let prev = quoted.trim_end().chars().last();
            if k < nchars.len() && nchars[k] == ':' && matches!(prev, Some('{') | Some(',')) {
                quoted.push('"');
                quoted.push_str(&word);
                quoted.push('"');
            } else {
                quoted.push_str(&word);
            }
            continue;
        }
        quoted.push(c);
        j += 1;
    }

    // 4. Remove trailing commas before '}' or ']'
    let qchars: Vec<char> = quoted.chars().collect();
    let mut cleaned = String::with_capacity(quoted.len());
    let mut m = 0usize;
    in_dq = false;
    while m < qchars.len() {
        let c = qchars[m];
        if in_dq {
            if c == '\\' && m + 1 < qchars.len() {
                cleaned.push(c);
                cleaned.push(qchars[m + 1]);
                m += 2;
                continue;
            }
            if c == '"' { in_dq = false; }
            cleaned.push(c);
            m += 1;
            continue;
        }
        if c == '"' {
            in_dq = true;
            cleaned.push('"');
            m += 1;
            continue;
        }
        if c == ',' {
            let mut look = m + 1;
            while look < qchars.len() && qchars[look].is_whitespace() {
                look += 1;
            }
            if look < qchars.len() && matches!(qchars[look], '}' | ']') {
                m += 1;
                continue;
            }
        }
        cleaned.push(c);
        m += 1;
    }

    // 5. Close any truncated '{' or '[' brackets (respecting max depth 256)
    let mut stack = Vec::new();
    in_dq = false;
    let cbytes: Vec<char> = cleaned.chars().collect();
    let mut p = 0usize;
    while p < cbytes.len() {
        let c = cbytes[p];
        if in_dq {
            if c == '\\' && p + 1 < cbytes.len() {
                p += 2;
                continue;
            }
            if c == '"' { in_dq = false; }
            p += 1;
            continue;
        }
        match c {
            '"' => in_dq = true,
            '{' => {
                if stack.len() >= 256 { return Err("json_repair: nesting depth exceeds 256".into()); }
                stack.push('}');
            }
            '[' => {
                if stack.len() >= 256 { return Err("json_repair: nesting depth exceeds 256".into()); }
                stack.push(']');
            }
            '}' | ']' => {
                if let Some(top) = stack.last().copied() {
                    if top == c {
                        stack.pop();
                    }
                }
            }
            _ => {}
        }
        p += 1;
    }
    while let Some(closer) = stack.pop() {
        cleaned.push(closer);
    }

    parse_json(&cleaned).map_err(|e| format!("json_repair failed strict validation: {}", e))
}

// ---------------------------------------------------------------------------
// 2. Recursive Schema Validation (for first-class tool_call & structured outputs)
// ---------------------------------------------------------------------------

/// Validate a JSON value against a compact JSON schema object (`type`, `required`, `properties`, `min`, `max`, `min_len`, `max_len`, `items`).
pub fn validate_schema(val: &Json, schema: &Json) -> Result<(), String> {
    validate_at(val, schema, "$")
}

fn validate_at(val: &Json, schema: &Json, path: &str) -> Result<(), String> {
    if let Some(ty) = schema.get("type").and_then(|v| v.as_str()) {
        let ok = match ty {
            "any" => true,
            "null" | "void" => matches!(val, Json::Null),
            "bool" | "boolean" => matches!(val, Json::Bool(_)),
            "int" | "integer" => matches!(val, Json::Num(n) if n.is_finite() && n.fract() == 0.0),
            "float" | "number" => matches!(val, Json::Num(n) if n.is_finite()),
            "str" | "string" => matches!(val, Json::Str(_)),
            "list" | "array" => matches!(val, Json::Arr(_)),
            "map" | "object" => matches!(val, Json::Obj(_)),
            other => return Err(format!("{}: unknown schema type '{}'", path, other)),
        };
        if !ok {
            return Err(format!("{}: expected type '{}', got {}", path, ty, val.stringify()));
        }
    }

    if let Json::Num(n) = val {
        if let Some(lo) = schema.get("min").and_then(|v| v.as_f64()) {
            if *n < lo {
                return Err(format!("{}: value {} < min {}", path, n, lo));
            }
        }
        if let Some(hi) = schema.get("max").and_then(|v| v.as_f64()) {
            if *n > hi {
                return Err(format!("{}: value {} > max {}", path, n, hi));
            }
        }
    }

    if let Json::Str(s) = val {
        let len = s.chars().count() as f64;
        if let Some(lo) = schema.get("min_len").and_then(|v| v.as_f64()) {
            if len < lo {
                return Err(format!("{}: string length {} < min_len {}", path, len, lo));
            }
        }
        if let Some(hi) = schema.get("max_len").and_then(|v| v.as_f64()) {
            if len > hi {
                return Err(format!("{}: string length {} > max_len {}", path, len, hi));
            }
        }
    }

    if let Json::Arr(xs) = val {
        if let Some(item_schema) = schema.get("items") {
            for (i, x) in xs.iter().enumerate() {
                validate_at(x, item_schema, &format!("{}[{}]", path, i))?;
            }
        }
    }

    if matches!(val, Json::Obj(_)) {
        if let Some(req) = schema.get("required").and_then(|v| v.as_arr()) {
            for r in req {
                if let Some(k) = r.as_str() {
                    if val.get(k).is_none() {
                        return Err(format!("{}: missing required field '{}'", path, k));
                    }
                }
            }
        }
        if let Some(Json::Obj(props)) = schema.get("properties") {
            for (k, prop_schema) in props {
                if let Some(fv) = val.get(k) {
                    validate_at(fv, prop_schema, &format!("{}.{}", path, k))?;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. Token-Budgeted Agent Working Context Memory (`ctx_*`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AgentContext {
    pub max_tokens: usize,
    entries: BTreeMap<String, (u64, String)>, // key -> (seq, text)
    next_seq: u64,
}

impl AgentContext {
    pub fn new(max_tokens: usize) -> Self {
        Self {
            max_tokens: max_tokens.max(16),
            entries: BTreeMap::new(),
            next_seq: 0,
        }
    }

    pub fn put(&mut self, key: String, text: String) {
        self.next_seq += 1;
        self.entries.insert(key, (self.next_seq, text));
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|(_, s)| s.as_str())
    }

    pub fn tokens(&self) -> usize {
        self.entries.values().map(|(_, s)| estimate_tokens(s)).sum()
    }

    /// Evict oldest entries until total estimated tokens <= max_tokens. Returns evicted count.
    pub fn compact(&mut self) -> usize {
        let mut evicted = 0usize;
        while self.tokens() > self.max_tokens && !self.entries.is_empty() {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (seq, _))| *seq)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.entries.remove(&k);
                evicted += 1;
            } else {
                break;
            }
        }
        evicted
    }
}

// ---------------------------------------------------------------------------
// 4. Closed-Loop Typed Hole Fill (`aleph fill` / `aleph_hole_fill`)
// ---------------------------------------------------------------------------

fn find_hole_call_span(src: &str, prog: &Program, target_name: &str) -> Option<(usize, usize)> {
    fn walk_block(src: &str, b: &Block, target: &str) -> Option<(usize, usize)> {
        for s in &b.stmts {
            let hit = match s {
                Stmt::Let(l) => walk_expr(src, &l.init, target),
                Stmt::Assign { index, value, .. } => index
                    .as_ref()
                    .and_then(|i| walk_expr(src, i, target))
                    .or_else(|| walk_expr(src, value, target)),
                Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } => walk_expr(src, v, target),
                Stmt::Assert { cond, .. } => walk_expr(src, cond, target),
                Stmt::For { start, end, body, .. } => walk_expr(src, start, target)
                    .or_else(|| walk_expr(src, end, target))
                    .or_else(|| walk_block(src, body, target)),
                Stmt::While { cond, body, .. } => walk_expr(src, cond, target)
                    .or_else(|| walk_block(src, body, target)),
                Stmt::Expr { expr, .. } => walk_expr(src, expr, target),
                _ => None,
            };
            if hit.is_some() {
                return hit;
            }
        }
        b.tail.as_deref().and_then(|t| walk_expr(src, t, target))
    }

    fn call_byte_end(src: &str, start: usize) -> Option<usize> {
        let slice = src.get(start..)?;
        let open_rel = slice.find('(')?;
        let bytes = slice.as_bytes();
        let mut i = open_rel;
        let mut depth = 0i32;
        let mut in_str = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == b'"' { in_str = false; }
                i += 1;
                continue;
            }
            match b {
                b'"' => in_str = true,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(start + i + 1);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    }

    fn walk_expr(src: &str, e: &Expr, target: &str) -> Option<(usize, usize)> {
        match &e.kind {
            ExprKind::NamedCall { name, args } if name == "hole" => {
                let label = args
                    .first()
                    .and_then(|a| match &a.value.kind {
                        ExprKind::Str(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .unwrap_or("unnamed");
                if label == target {
                    let end = call_byte_end(src, e.span.start)?;
                    return Some((e.span.start, end));
                }
                None
            }
            ExprKind::NamedCall { args, .. } => args.iter().find_map(|a| walk_expr(src, &a.value, target)),
            ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => walk_expr(src, expr, target),
            ExprKind::Binary { lhs, rhs, .. }
            | ExprKind::Range(lhs, rhs)
            | ExprKind::RangeInclusive(lhs, rhs) => walk_expr(src, lhs, target).or_else(|| walk_expr(src, rhs, target)),
            ExprKind::List(es) | ExprKind::Tuple(es) => es.iter().find_map(|x| walk_expr(src, x, target)),
            ExprKind::Map(entries) => entries
                .iter()
                .find_map(|(k, v)| walk_expr(src, k, target).or_else(|| walk_expr(src, v, target))),
            ExprKind::StructInit { fields, .. } => fields.iter().find_map(|(_, v)| walk_expr(src, v, target)),
            ExprKind::VariantInit { args, .. } => args.iter().find_map(|a| walk_expr(src, a, target)),
            ExprKind::Field { target: t, .. } => walk_expr(src, t, target),
            ExprKind::Index { target: t, index } => walk_expr(src, t, target).or_else(|| walk_expr(src, index, target)),
            ExprKind::If { cond, then_br, else_br } => walk_expr(src, cond, target)
                .or_else(|| walk_block(src, then_br, target))
                .or_else(|| else_br.as_ref().and_then(|el| walk_block(src, el, target))),
            ExprKind::Match { scrutinee, arms } => walk_expr(src, scrutinee, target)
                .or_else(|| arms.iter().find_map(|a| walk_expr(src, &a.body, target))),
            ExprKind::Block(b) => walk_block(src, b, target),
            _ => None,
        }
    }

    for it in &prog.items {
        if let Item::Fn(f) = it {
            if let Some(sp) = walk_block(src, &f.body, target_name) {
                return Some(sp);
            }
        }
    }
    None
}

/// Fill a named `hole("name")` expression, re-parse, re-verify, and return updated code + proof delta.
pub fn fill_hole_in_source(src: &str, hole_name: &str, replacement: &str) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let (start, end) = find_hole_call_span(src, &prog, hole_name)
        .ok_or_else(|| format!("hole '{}' not found in source", hole_name))?;
    let mut updated = String::with_capacity(src.len() + replacement.len());
    updated.push_str(&src[..start]);
    updated.push_str(replacement);
    updated.push_str(&src[end..]);

    let new_prog = parse(&updated).map_err(|d| format!("filled code failed to parse: {}", d))?;
    let rep = verify_program_parallel(&new_prog);
    let cert = emit_proof_certificate(&updated, &rep);
    let remaining = find_holes(&new_prog);
    Ok(Json::obj(vec![
        ("replaced_hole", Json::s(hole_name)),
        ("code", Json::s(&updated)),
        ("remaining_holes", Json::Arr(remaining)),
        ("verification", report_to_json(&updated, &rep, Some(&new_prog))),
        ("certificate_sha256", cert.get("bundle_sha256").cloned().unwrap_or(Json::Null)),
    ]))
}

// ---------------------------------------------------------------------------
// 5. IR1 Query & Rewrite Engine (`aleph ir-query` / `aleph_ir_query`)
// ---------------------------------------------------------------------------

pub fn ir_query(src: &str, op: &str, arg: Option<&str>) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let ir_prog = ir::lower_program(&prog);
    let report = ir::optimize_and_validate(&ir_prog);

    match op {
        "pure_fns" => {
            let pure: Vec<Json> = report
                .optimized
                .items
                .iter()
                .filter_map(|it| match it {
                    ir::IrItem::Fn(f) if f.effects == vec!["pure".to_string()] => Some(Json::s(&f.name)),
                    _ => None,
                })
                .collect();
            Ok(Json::obj(vec![("op", Json::s(op)), ("pure_fns", Json::Arr(pure))]))
        }
        "with_effect" => {
            let eff = arg.ok_or("ir-query with_effect requires effect tag (e.g. io, fs, net, conc, mut, agent, hole)")?;
            let matches: Vec<Json> = report
                .optimized
                .items
                .iter()
                .filter_map(|it| match it {
                    ir::IrItem::Fn(f) if f.effects.iter().any(|e| e == eff) => Some(Json::s(&f.name)),
                    _ => None,
                })
                .collect();
            Ok(Json::obj(vec![("op", Json::s(op)), ("effect", Json::s(eff)), ("functions", Json::Arr(matches))]))
        }
        "deps" => {
            let mut edges = Vec::new();
            for it in &report.optimized.items {
                if let ir::IrItem::Fn(f) = it {
                    edges.push(Json::obj(vec![
                        ("fn", Json::s(&f.name)),
                        ("deps", Json::Arr(f.deps.iter().map(Json::s).collect())),
                        ("effects", Json::Arr(f.effects.iter().map(Json::s).collect())),
                    ]));
                }
            }
            let cycles: Vec<Json> = report
                .scc_cycles
                .iter()
                .map(|c| Json::Arr(c.iter().map(Json::s).collect()))
                .collect();
            let topo = report
                .topo_order
                .map(|xs| Json::Arr(xs.into_iter().map(Json::s).collect()))
                .unwrap_or(Json::Null);
            Ok(Json::obj(vec![
                ("op", Json::s(op)),
                ("graph", Json::Arr(edges)),
                ("scc_cycles", Json::Arr(cycles)),
                ("topo_order", topo),
            ]))
        }
        "fold" => Ok(Json::obj(vec![
            ("op", Json::s(op)),
            ("folded_nodes", Json::Num(report.folded_nodes as f64)),
            ("logic_warnings", Json::Arr(report.logic_warnings.into_iter().map(Json::s).collect())),
            ("ir1", Json::s(ir::emit_compact(&report.optimized))),
        ])),
        "match_arms" => {
            fn scan(n: &ir::IrNode, out: &mut Vec<Json>) {
                match n {
                    ir::IrNode::Call { name, args } if name == "__match" => {
                        let arms: Vec<Json> = args
                            .iter()
                            .filter_map(|(k, _)| k.as_ref().map(Json::s))
                            .collect();
                        out.push(Json::Arr(arms));
                        for (_, v) in args { scan(v, out); }
                    }
                    ir::IrNode::Call { args, .. } => { for (_, v) in args { scan(v, out); } }
                    ir::IrNode::List(xs) => { for x in xs { scan(x, out); } }
                    ir::IrNode::Index { target, index } => { scan(target, out); scan(index, out); }
                    ir::IrNode::Un { expr, .. } | ir::IrNode::Out(expr) => scan(expr, out),
                    ir::IrNode::Bin { lhs, rhs, .. } => { scan(lhs, out); scan(rhs, out); }
                    ir::IrNode::If { cond, then_br, else_br } => {
                        scan(cond, out); scan(then_br, out);
                        if let Some(el) = else_br { scan(el, out); }
                    }
                    ir::IrNode::Seq { stmts, tail } => {
                        for s in stmts { scan(s, out); }
                        if let Some(t) = tail { scan(t, out); }
                    }
                    ir::IrNode::Let { init, .. } => scan(init, out),
                    ir::IrNode::Assign { index, value, .. } => {
                        if let Some(i) = index { scan(i, out); }
                        scan(value, out);
                    }
                    ir::IrNode::Ret(Some(v)) => scan(v, out),
                    ir::IrNode::For { start, end, body, .. } => { scan(start, out); scan(end, out); scan(body, out); }
                    ir::IrNode::While { cond, body, .. } => { scan(cond, out); scan(body, out); }
                    _ => {}
                }
            }
            let mut found = Vec::new();
            for it in &report.optimized.items {
                if let ir::IrItem::Fn(f) = it {
                    let mut arms = Vec::new();
                    scan(&f.body, &mut arms);
                    if !arms.is_empty() {
                        found.push(Json::obj(vec![("fn", Json::s(&f.name)), ("matches", Json::Arr(arms))]));
                    }
                }
            }
            Ok(Json::obj(vec![("op", Json::s(op)), ("match_sites", Json::Arr(found))]))
        }
        other => Err(format!("unknown ir-query op '{}' (expected pure_fns, with_effect, deps, fold, match_arms)", other)),
    }
}

// ---------------------------------------------------------------------------
// 6. Self-Verifying Portable Proof Bundle (`@ALEPH-BUNDLE-1`)
// ---------------------------------------------------------------------------

/// Emit a portable `@ALEPH-BUNDLE-1` JSON carrying source, `@ALC1`, `@IR1`, effects,
/// inferred contracts, and `@ALEPH-CERT-1` so certificates travel with the code.
pub fn emit_portable_bundle(src: &str) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let report = verify_program_parallel(&prog);
    let cert = emit_proof_certificate(src, &report);
    let alc1 = pack_ai(&prog);
    let ir1 = ir::emit_compact(&ir::optimize_and_validate(&ir::lower_program(&prog)).optimized);
    let effs = effects::effects_to_json(&prog);
    let inferred = infer_contracts(&prog);
    let inf_json: Vec<Json> = inferred
        .iter()
        .map(|ic| Json::obj(vec![
            ("target", Json::s(&ic.target)),
            ("kind", Json::s(ic.kind)),
            ("formula", Json::s(&ic.formula)),
            ("method", Json::s(ic.method)),
        ]))
        .collect();
    let cert_bundle = cert.get("bundle_sha256").and_then(|v| v.as_str()).unwrap_or("");
    let bundle_hash = sha256_hex(format!("@ALEPH-BUNDLE-1|{}|{}|{}|{}", src, alc1, ir1, cert_bundle).as_bytes());
    Ok(Json::obj(vec![
        ("format", Json::s("@ALEPH-BUNDLE-1")),
        ("source", Json::s(src)),
        ("alc1", Json::s(alc1)),
        ("ir1", Json::s(ir1)),
        ("effects", effs),
        ("inferred_contracts", Json::Arr(inf_json)),
        ("certificate", cert),
        ("bundle_sha256", Json::s(bundle_hash)),
    ]))
}

/// Independently verify a `@ALEPH-BUNDLE-1` JSON artifact before an agent executes its code.
pub fn verify_portable_bundle(bundle_json: &str) -> Result<String, String> {
    let doc = parse_json(bundle_json).map_err(|e| format!("invalid bundle JSON: {}", e))?;
    if doc.get("format").and_then(|v| v.as_str()) != Some("@ALEPH-BUNDLE-1") {
        return Err("expected format @ALEPH-BUNDLE-1".into());
    }
    let src = doc.get("source").and_then(|v| v.as_str()).ok_or("missing source")?;
    let alc1 = doc.get("alc1").and_then(|v| v.as_str()).ok_or("missing alc1")?;
    let ir1 = doc.get("ir1").and_then(|v| v.as_str()).ok_or("missing ir1")?;
    let cert = doc.get("certificate").ok_or("missing certificate")?;
    let cert_status = verify_proof_certificate(&cert.stringify(), Some(src))?;
    let cert_bundle = cert.get("bundle_sha256").and_then(|v| v.as_str()).ok_or("missing certificate.bundle_sha256")?;
    let expected = doc.get("bundle_sha256").and_then(|v| v.as_str()).ok_or("missing bundle_sha256")?;
    let actual = sha256_hex(format!("@ALEPH-BUNDLE-1|{}|{}|{}|{}", src, alc1, ir1, cert_bundle).as_bytes());
    if actual != expected {
        return Err("tampered @ALEPH-BUNDLE-1: bundle_sha256 mismatch".into());
    }
    Ok(format!("BUNDLE_VALID @ALEPH-BUNDLE-1 | {} | digest={}", cert_status, &actual[..16]))
}
