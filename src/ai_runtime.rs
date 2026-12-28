//! ALEPH v0.8.0 Phase 8/9 — Hardened First-Class AI-Agent Runtime Primitives.
//!
//! Includes Phase 9 independent audit fixes:
//! - `json_repair`: handles smart quotes (`“ ”`/`‘ ’`) in both states, trims trailing prose
//!   after balanced top-level `{...}`/`[...]`, keeps duplicate-closer rejection strict,
//!   and rejects bare-scalar corruption of malformed structural inputs.
//! - `validate_schema`: enforces schema object shape, strict `required`/`min`/`max`/`min_len`/`max_len`
//!   types, `additionalProperties: false` / `additional: false`, and recursion depth <= 64.
//! - `AgentContext`: bounded entry count (1024), bounded byte size (1 MiB), includes key tokens,
//!   and honors exact `max_tokens.max(1)` without silently inflating small budgets.
//! - `fill_hole_in_source`: validates replacement parses as a single isolated expression with
//!   balanced delimiters (blocks `}` top-level code injection!).
//! - `@ALEPH-BUNDLE-1`: length-prefixed canonical hash binding `source`, `alc1`, `ir1`, `effects`,
//!   `inferred_contracts`, and `certificate`; `verify_portable_bundle` independently recomputes
//!   `effects`/`alc1`/`ir1` from `source` and rejects `refuted`/`unproved`/`diagnostics` unless explicitly unverified.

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

pub const MAX_SCHEMA_DEPTH: usize = 64;
pub const MAX_CTX_ENTRIES: usize = 1024;
pub const MAX_CTX_BYTES: usize = 1_048_576;

// ---------------------------------------------------------------------------
// 1. Verified JSON Repair (strictly validated by crate::json::parse_json)
// ---------------------------------------------------------------------------

fn trim_trailing_prose(s: &str) -> String {
    let bytes = s.as_bytes();
    if bytes.is_empty() || (bytes[0] != b'{' && bytes[0] != b'[') {
        return s.to_string();
    }
    let mut stack = Vec::new();
    let mut in_dq = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_dq {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_dq = true,
            b'{' => {
                if stack.len() >= 256 { return s.to_string(); }
                stack.push(b'}');
            }
            b'[' => {
                if stack.len() >= 256 { return s.to_string(); }
                stack.push(b']');
            }
            b'}' | b']' => {
                if stack.last().copied() == Some(b) {
                    stack.pop();
                    if stack.is_empty() {
                        let rest = &s[i + 1..];
                        let rtrim = rest.trim_start();
                        // Only strip genuine prose after a balanced root; keep extra `}`/`]` so validation fails loudly!
                        if !rtrim.is_empty() && !rtrim.starts_with(['}', ']', ',']) {
                            return s[..=i].to_string();
                        }
                        return s.to_string();
                    }
                } else {
                    return s.to_string();
                }
            }
            _ => {}
        }
        i += 1;
    }
    s.to_string()
}

/// Repair common LLM-malformed JSON artifacts and strictly validate via RFC 8259 parser.
pub fn json_repair(raw: &str) -> Result<Json, String> {
    if let Ok(v) = parse_json(raw.trim()) {
        return Ok(v);
    }
    let had_struct_punct = raw.contains(['{', '[', ':', '“', '”']);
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

    // Extract starting at outermost '{' or '[' if surrounded by prose
    let start_pos = match (s.find('{'), s.find('[')) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if let Some(start) = start_pos {
        if start > 0 {
            s = s[start..].to_string();
        }
    }

    // 2. Normalize smart quotes (both open & close!) & single-quoted strings + strip // comments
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
            if matches!(c, '"' | '”' | '“') {
                in_dq = false;
                norm.push('"');
            } else {
                norm.push(c);
            }
            i += 1;
            continue;
        }
        match c {
            '"' | '“' | '”' => {
                in_dq = true;
                norm.push('"');
                i += 1;
            }
            '‘' | '’' | '\'' => {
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
            if c == '"' { in_dq = false; }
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

    // 5. Trim trailing non-JSON prose after balanced root (preserves extra closing braces!)
    let mut cleaned = trim_trailing_prose(cleaned.trim());

    // 6. Close any truncated '{' or '[' brackets (respecting max depth 256)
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

    let parsed = parse_json(&cleaned).map_err(|e| format!("json_repair failed strict validation: {}", e))?;
    if had_struct_punct && matches!(parsed, Json::Str(_)) {
        return Err("json_repair rejected malformed structural input that collapsed to a bare string".into());
    }
    Ok(parsed)
}

// ---------------------------------------------------------------------------
// 2. Recursive Schema Validation (strict against untrusted schemas & payloads)
// ---------------------------------------------------------------------------

/// Validate a JSON value against a compact JSON schema object (`type`, `required`, `properties`,
/// `additionalProperties`/`additional`, `min`, `max`, `min_len`, `max_len`, `items`).
pub fn validate_schema(val: &Json, schema: &Json) -> Result<(), String> {
    validate_at(val, schema, "$", 0)
}

pub const JSON_SCHEMA_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

fn validate_at(val: &Json, schema: &Json, path: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(format!("{}: schema validation depth exceeds {}", path, MAX_SCHEMA_DEPTH));
    }
    let schema_entries = match schema {
        Json::Obj(es) => es,
        _ => return Err(format!("{}: invalid schema (expected object)", path)),
    };
    for (k, v) in schema_entries {
        match k.as_str() {
            "$schema" => {
                let uri = v.as_str().ok_or_else(|| format!("{}: schema '$schema' must be a string", path))?;
                if uri != JSON_SCHEMA_2020_12 {
                    return Err(format!(
                        "{}: unsupported JSON Schema dialect '{}' (expected '{}' or omitted)",
                        path, uri, JSON_SCHEMA_2020_12
                    ));
                }
            }
            "type" | "min" | "max" | "minimum" | "maximum" | "min_len" | "max_len"
            | "minLength" | "maxLength" | "minItems" | "maxItems" | "items"
            | "required" | "properties" | "additionalProperties" | "additional"
            | "enum" | "const"
            // Safe non-validating annotation keywords (2020-12)
            | "$id" | "$comment" | "title" | "description" | "default"
            | "examples" | "deprecated" | "readOnly" | "writeOnly" => {}
            other => {
                return Err(format!(
                    "{}: unsupported JSON Schema keyword '{}' (rejected to prevent fail-open validation)",
                    path, other
                ));
            }
        }
    }

    if let Some(ty_v) = schema.get("type") {
        let ty = ty_v.as_str().ok_or_else(|| format!("{}: schema 'type' must be a string", path))?;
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

    if let Some(cv) = schema.get("const") {
        if val != cv {
            return Err(format!("{}: value {} does not equal const {}", path, val.stringify(), cv.stringify()));
        }
    }

    if let Some(ev) = schema.get("enum") {
        let arr = ev.as_arr().ok_or_else(|| format!("{}: schema 'enum' must be an array", path))?;
        if !arr.iter().any(|cand| cand == val) {
            return Err(format!("{}: value {} not in enum", path, val.stringify()));
        }
    }

    for key in ["min", "minimum"] {
        if let Some(min_v) = schema.get(key) {
            let lo = min_v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{}: schema '{}' must be a finite number", path, key))?;
            if let Json::Num(n) = val {
                if *n < lo {
                    return Err(format!("{}: value {} < {} {}", path, n, key, lo));
                }
            }
        }
    }
    for key in ["max", "maximum"] {
        if let Some(max_v) = schema.get(key) {
            let hi = max_v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{}: schema '{}' must be a finite number", path, key))?;
            if let Json::Num(n) = val {
                if *n > hi {
                    return Err(format!("{}: value {} > {} {}", path, n, key, hi));
                }
            }
        }
    }

    for key in ["min_len", "minLength"] {
        if let Some(minl_v) = schema.get(key) {
            let lo = minl_v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema '{}' must be a non-negative number", path, key))?;
            if let Json::Str(s) = val {
                let len = s.chars().count() as f64;
                if len < lo {
                    return Err(format!("{}: string length {} < {} {}", path, len, key, lo));
                }
            }
        }
    }
    for key in ["max_len", "maxLength"] {
        if let Some(maxl_v) = schema.get(key) {
            let hi = maxl_v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema '{}' must be a non-negative number", path, key))?;
            if let Json::Str(s) = val {
                let len = s.chars().count() as f64;
                if len > hi {
                    return Err(format!("{}: string length {} > {} {}", path, len, key, hi));
                }
            }
        }
    }

    if let Some(min_i) = schema.get("minItems") {
        let lo = min_i.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema 'minItems' must be a non-negative number", path))?;
        if let Json::Arr(xs) = val {
            if (xs.len() as f64) < lo {
                return Err(format!("{}: array length {} < minItems {}", path, xs.len(), lo));
            }
        }
    }
    if let Some(max_i) = schema.get("maxItems") {
        let hi = max_i.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema 'maxItems' must be a non-negative number", path))?;
        if let Json::Arr(xs) = val {
            if (xs.len() as f64) > hi {
                return Err(format!("{}: array length {} > maxItems {}", path, xs.len(), hi));
            }
        }
    }

    if let Some(item_schema) = schema.get("items") {
        if !matches!(item_schema, Json::Obj(_)) {
            return Err(format!("{}: schema 'items' must be an object", path));
        }
        if let Json::Arr(xs) = val {
            for (i, x) in xs.iter().enumerate() {
                validate_at(x, item_schema, &format!("{}[{}]", path, i), depth + 1)?;
            }
        }
    }

    if let Some(req_v) = schema.get("required") {
        let req = req_v.as_arr().ok_or_else(|| format!("{}: schema 'required' must be an array", path))?;
        for r in req {
            let k = r.as_str().ok_or_else(|| format!("{}: schema 'required' entries must be strings", path))?;
            if matches!(val, Json::Obj(_)) && val.get(k).is_none() {
                return Err(format!("{}: missing required field '{}'", path, k));
            }
        }
    }

    let props_opt = match schema.get("properties") {
        None => None,
        Some(Json::Obj(props)) => Some(props),
        Some(_) => return Err(format!("{}: schema 'properties' must be an object", path)),
    };
    let disallow_extra = schema
        .get("additionalProperties")
        .or_else(|| schema.get("additional"))
        .map(|v| match v {
            Json::Bool(b) => Ok(!*b),
            _ => Err(format!("{}: schema 'additionalProperties'/'additional' must be a boolean", path)),
        })
        .transpose()?
        .unwrap_or(false);

    if let Json::Obj(obj_entries) = val {
        if let Some(props) = props_opt {
            for (k, prop_schema) in props {
                if let Some(fv) = val.get(k) {
                    validate_at(fv, prop_schema, &format!("{}.{}", path, k), depth + 1)?;
                }
            }
            if disallow_extra {
                for (k, _) in obj_entries {
                    if !props.iter().any(|(pk, _)| pk == k) {
                        return Err(format!("{}: unexpected additional field '{}'", path, k));
                    }
                }
            }
        } else if disallow_extra && !obj_entries.is_empty() {
            return Err(format!("{}: unexpected additional field '{}'", path, obj_entries[0].0));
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
    total_bytes: usize,
    next_seq: u64,
}

impl AgentContext {
    pub fn new(max_tokens: usize) -> Self {
        Self {
            max_tokens: max_tokens.max(1),
            entries: BTreeMap::new(),
            total_bytes: 0,
            next_seq: 0,
        }
    }

    pub fn put(&mut self, key: String, text: String) -> Result<(), String> {
        let old_bytes = self.entries.get(&key).map(|(_, s)| key.len() + s.len()).unwrap_or(0);
        let new_entry_bytes = key.len().saturating_add(text.len());
        let replacing = self.entries.contains_key(&key);
        if !replacing && self.entries.len() >= MAX_CTX_ENTRIES {
            return Err(format!("context entry limit ({}) exceeded", MAX_CTX_ENTRIES));
        }
        let next_total = self.total_bytes.saturating_sub(old_bytes).saturating_add(new_entry_bytes);
        if next_total > MAX_CTX_BYTES {
            return Err(format!("context byte limit ({}) exceeded", MAX_CTX_BYTES));
        }
        self.next_seq += 1;
        self.entries.insert(key, (self.next_seq, text));
        self.total_bytes = next_total;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|(_, s)| s.as_str())
    }

    pub fn tokens(&self) -> usize {
        self.entries
            .iter()
            .map(|(k, (_, s))| estimate_tokens(k) + estimate_tokens(s))
            .sum()
    }

    /// Evict oldest entries until total estimated tokens (keys + values) <= max_tokens.
    pub fn compact(&mut self) -> usize {
        let mut evicted = 0usize;
        while self.tokens() > self.max_tokens && !self.entries.is_empty() {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (seq, _))| *seq)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                if let Some((_, v)) = self.entries.remove(&k) {
                    self.total_bytes = self.total_bytes.saturating_sub(k.len() + v.len());
                }
                evicted += 1;
            } else {
                break;
            }
        }
        evicted
    }
}

// ---------------------------------------------------------------------------
// 4. Closed-Loop Typed Hole Fill (strict single-expression isolation!)
// ---------------------------------------------------------------------------

fn validate_hole_replacement_expr(replacement: &str) -> Result<(), String> {
    let trimmed = replacement.trim();
    if trimmed.is_empty() {
        return Err("hole replacement expression must not be empty".into());
    }
    // Check delimiter balance outside strings so `a } fn evil() {` cannot escape the expression slot.
    let mut stack = Vec::new();
    let mut in_str = false;
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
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
            b'(' => stack.push(b')'),
            b'{' => stack.push(b'}'),
            b'[' => stack.push(b']'),
            b')' | b'}' | b']' => {
                if stack.pop() != Some(b) {
                    return Err("hole replacement rejected: unbalanced delimiters (possible code injection)".into());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if in_str || !stack.is_empty() {
        return Err("hole replacement rejected: unclosed string or delimiter".into());
    }
    let probe = format!("fn __hole_probe__() {{\n  let __r = ({})\n}}\n", trimmed);
    let parsed = parse(&probe).map_err(|d| format!("hole replacement is not a valid single expression: {}", d))?;
    if parsed.items.len() != 1 {
        return Err("hole replacement rejected: must not declare additional items".into());
    }
    match &parsed.items[0] {
        Item::Fn(f) if f.body.stmts.len() == 1 && f.body.tail.is_none() => Ok(()),
        _ => Err("hole replacement rejected: must be a single expression".into()),
    }
}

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

/// Fill a named `hole("name")` expression, ensuring replacement is an isolated expression,
/// then re-parse, re-verify, and return updated code + proof delta.
pub fn fill_hole_in_source(src: &str, hole_name: &str, replacement: &str) -> Result<Json, String> {
    validate_hole_replacement_expr(replacement)?;
    let prog = parse(src).map_err(|d| d.to_string())?;
    let (start, end) = find_hole_call_span(src, &prog, hole_name)
        .ok_or_else(|| format!("hole '{}' not found in source", hole_name))?;
    let mut updated = String::with_capacity(src.len() + replacement.len());
    updated.push_str(&src[..start]);
    updated.push_str(replacement.trim());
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
// 6. Self-Verifying Portable Proof Bundle (`@ALEPH-BUNDLE-1`, hardened)
// ---------------------------------------------------------------------------

fn bundle_digest(src: &str, alc1: &str, ir1: &str, eff_s: &str, inf_s: &str, cert_bundle: &str) -> String {
    let payload = format!(
        "@ALEPH-BUNDLE-1|{}:{}|{}:{}|{}:{}|{}:{}|{}:{}|{}:{}",
        src.len(), src,
        alc1.len(), alc1,
        ir1.len(), ir1,
        eff_s.len(), eff_s,
        inf_s.len(), inf_s,
        cert_bundle.len(), cert_bundle
    );
    sha256_hex(payload.as_bytes())
}

fn inferred_contracts_json(prog: &Program) -> Json {
    let inferred = infer_contracts(prog);
    Json::Arr(
        inferred
            .iter()
            .map(|ic| Json::obj(vec![
                ("target", Json::s(&ic.target)),
                ("kind", Json::s(ic.kind)),
                ("formula", Json::s(&ic.formula)),
                ("method", Json::s(ic.method)),
            ]))
            .collect(),
    )
}

/// Emit a portable `@ALEPH-BUNDLE-1` JSON binding `source`, `@ALC1`, `@IR1`, `effects`,
/// `inferred_contracts`, and `@ALEPH-CERT-1` with length-prefixed SHA-256 framing.
pub fn emit_portable_bundle(src: &str) -> Result<Json, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    let report = verify_program_parallel(&prog);
    let cert = emit_proof_certificate(src, &report);
    let alc1 = pack_ai(&prog);
    let ir1 = ir::emit_compact(&ir::optimize_and_validate(&ir::lower_program(&prog)).optimized);
    let effs = effects::effects_to_json(&prog);
    let inf_json = inferred_contracts_json(&prog);
    let cert_bundle = cert.get("bundle_sha256").and_then(|v| v.as_str()).unwrap_or("");
    let bundle_hash = bundle_digest(src, &alc1, &ir1, &effs.stringify(), &inf_json.stringify(), cert_bundle);
    Ok(Json::obj(vec![
        ("format", Json::s("@ALEPH-BUNDLE-1")),
        ("source", Json::s(src)),
        ("alc1", Json::s(alc1)),
        ("ir1", Json::s(ir1)),
        ("effects", effs),
        ("inferred_contracts", inf_json),
        ("certificate", cert),
        ("bundle_sha256", Json::s(bundle_hash)),
    ]))
}

/// Independently verify a `@ALEPH-BUNDLE-1` artifact: checks certificate integrity,
/// recomputes `effects`/`alc1`/`ir1`/`inferred_contracts` directly from `source`, checks
/// length-prefixed `bundle_sha256`, and rejects refuted/unproved/erroring bundles.
pub fn verify_portable_bundle(bundle_json: &str) -> Result<String, String> {
    let doc = parse_json(bundle_json).map_err(|e| format!("invalid bundle JSON: {}", e))?;
    if doc.get("format").and_then(|v| v.as_str()) != Some("@ALEPH-BUNDLE-1") {
        return Err("expected format @ALEPH-BUNDLE-1".into());
    }
    let src = doc.get("source").and_then(|v| v.as_str()).ok_or("missing source")?;
    let alc1 = doc.get("alc1").and_then(|v| v.as_str()).ok_or("missing alc1")?;
    let ir1 = doc.get("ir1").and_then(|v| v.as_str()).ok_or("missing ir1")?;
    let effs = doc.get("effects").ok_or("missing effects")?;
    let infs = doc.get("inferred_contracts").ok_or("missing inferred_contracts")?;
    let cert = doc.get("certificate").ok_or("missing certificate")?;
    let cert_status = verify_proof_certificate(&cert.stringify(), Some(src))?;

    // Independently re-derive metadata from `source` so spoofed effects/IR1/ALC1/contracts cannot pass!
    let prog = parse(src).map_err(|d| format!("bundle source failed to parse: {}", d))?;
    let actual_effs = effects::effects_to_json(&prog).stringify();
    if effs.stringify() != actual_effs {
        return Err("tampered @ALEPH-BUNDLE-1: effects mismatch against source".into());
    }
    let actual_alc1 = pack_ai(&prog);
    if alc1 != actual_alc1 {
        return Err("tampered @ALEPH-BUNDLE-1: alc1 mismatch against source".into());
    }
    let actual_ir1 = ir::emit_compact(&ir::optimize_and_validate(&ir::lower_program(&prog)).optimized);
    if ir1 != actual_ir1 {
        return Err("tampered @ALEPH-BUNDLE-1: ir1 mismatch against source".into());
    }
    let actual_infs = inferred_contracts_json(&prog).stringify();
    if infs.stringify() != actual_infs {
        return Err("tampered @ALEPH-BUNDLE-1: inferred_contracts mismatch against source".into());
    }

    let cert_bundle = cert.get("bundle_sha256").and_then(|v| v.as_str()).ok_or("missing certificate.bundle_sha256")?;
    let expected = doc.get("bundle_sha256").and_then(|v| v.as_str()).ok_or("missing bundle_sha256")?;
    let actual = bundle_digest(src, alc1, ir1, &actual_effs, &actual_infs, cert_bundle);
    if actual != expected {
        return Err("tampered @ALEPH-BUNDLE-1: bundle_sha256 mismatch".into());
    }

    // Refuse execution trust for bundles carrying refuted/unproved obligations or diagnostics
    let refuted = cert.get("refuted").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    let unproved = cert.get("unproved").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    let diags = cert.get("diagnostics_count").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    if refuted > 0 || unproved > 0 || diags > 0 {
        return Err(format!(
            "BUNDLE_REJECTED @ALEPH-BUNDLE-1: integrity ok but verification incomplete (refuted={} unproved={} diagnostics={})",
            refuted, unproved, diags
        ));
    }

    Ok(format!("BUNDLE_VALID @ALEPH-BUNDLE-1 | {} | digest={}", cert_status, &actual[..16]))
}
