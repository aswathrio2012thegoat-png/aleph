//! ALEPH L0/L1 Agent Runtime Primitives (zero compiler/VM/agent dependencies).
//!
//! Imports ONLY `crate::json` and `std` so the VM stdlib bridge (`vm_stdlib`)
//! can execute `json_repair`, `validate_schema`, `tool_call`, and `ctx_*`
//! without pulling in `ai_runtime`, `agent`, or `vm`.
//!
//! Preserves exact Phase 9 hardening invariants:
//! - `json_repair`: handles smart quotes (`“ ”`/`‘ ’`) in both states, trims trailing prose
//!   after balanced top-level `{...}`/`[...]`, keeps duplicate-closer rejection strict,
//!   and rejects bare-scalar corruption of malformed structural inputs.
//! - `validate_schema`: enforces schema object shape, strict `required`/`min`/`max`/`min_len`/`max_len`
//!   types, `additionalProperties: false` / `additional: false`, and recursion depth <= 64.
//! - `AgentContext`: bounded entry count (1024), bounded byte size (1 MiB), includes key tokens,
//!   and honors exact `max_tokens.max(1)` without silently inflating small budgets.

use crate::json::{parse_json, Json};
use std::collections::BTreeMap;

pub const MAX_SCHEMA_DEPTH: usize = 64;
pub const MAX_CTX_ENTRIES: usize = 1024;
pub const MAX_CTX_BYTES: usize = 1_048_576;

/// Local pure copy of `printer::estimate_tokens` so `agent_primitives` depends only on
/// `crate::json` and `std` (keeps token accounting identical without a `crate::printer` edge).
fn estimate_tokens(src: &str) -> usize {
    let mut tokens = 0usize;
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let len = i - start;
            tokens += (len + 4) / 5;
        } else if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            let len = i.saturating_sub(start);
            tokens += (len + 3) / 4;
        } else {
            tokens += 1;
            i += 1;
        }
    }
    tokens
}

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

fn validate_at(val: &Json, schema: &Json, path: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(format!("{}: schema validation depth exceeds {}", path, MAX_SCHEMA_DEPTH));
    }
    if !matches!(schema, Json::Obj(_)) {
        return Err(format!("{}: invalid schema (expected object)", path));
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

    if let Some(min_v) = schema.get("min") {
        let lo = min_v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{}: schema 'min' must be a finite number", path))?;
        if let Json::Num(n) = val {
            if *n < lo {
                return Err(format!("{}: value {} < min {}", path, n, lo));
            }
        }
    }
    if let Some(max_v) = schema.get("max") {
        let hi = max_v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{}: schema 'max' must be a finite number", path))?;
        if let Json::Num(n) = val {
            if *n > hi {
                return Err(format!("{}: value {} > max {}", path, n, hi));
            }
        }
    }

    if let Some(minl_v) = schema.get("min_len") {
        let lo = minl_v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema 'min_len' must be a non-negative number", path))?;
        if let Json::Str(s) = val {
            let len = s.chars().count() as f64;
            if len < lo {
                return Err(format!("{}: string length {} < min_len {}", path, len, lo));
            }
        }
    }
    if let Some(maxl_v) = schema.get("max_len") {
        let hi = maxl_v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("{}: schema 'max_len' must be a non-negative number", path))?;
        if let Json::Str(s) = val {
            let len = s.chars().count() as f64;
            if len > hi {
                return Err(format!("{}: string length {} > max_len {}", path, len, hi));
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
