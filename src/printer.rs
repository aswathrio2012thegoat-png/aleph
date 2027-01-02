use crate::ast::*;
use crate::units::Unit;

/// Pretty human-readable Aleph formatter (`.al`).
pub fn format_program(prog: &Program) -> String {
    let mut out = String::new();
    for (i, item) in prog.items.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        format_item(item, &mut out);
        out.push('\n');
    }
    out
}

/// Compact AI wire format (`.alc`). Lossless over the AST (comments dropped by lexer).
/// Drops optional whitespace, encodes frequent keywords & multi-char ops
/// as single-char glyphs, and interns repeated long identifiers (len>=6, count>=2).
pub fn pack_ai(prog: &Program) -> String {
    let human = format_program(prog);
    // Pass 1: count long identifier occurrences
    let mut freq: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let chars: Vec<char> = human.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() { i += 2; continue; }
                if chars[i] == '"' { i += 1; break; }
                i += 1;
            }
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') { i += 1; }
            let word: String = chars[start..i].iter().collect();
            if kw_to_glyph(&word).is_none() && word.len() >= 6 {
                *freq.entry(word).or_insert(0) += 1;
            }
            continue;
        }
        i += 1;
    }

    let mut table: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (w, cnt) in &freq {
        if *cnt >= 2 {
            let id = table.len();
            table.push(w.clone());
            map.insert(w.clone(), id);
        }
    }
    table.sort();
    for (idx, w) in table.iter().enumerate() {
        map.insert(w.clone(), idx);
    }

    let mut encoded = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() { i += 2; continue; }
                if chars[i] == '"' { i += 1; break; }
                i += 1;
            }
            let lit: String = chars[start..i].iter().collect();
            encoded.push_str(&lit);
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') { i += 1; }
            let word: String = chars[start..i].iter().collect();
            if let Some(g) = kw_to_glyph(&word) {
                encoded.push(g);
            } else if let Some(&id) = map.get(&word) {
                encoded.push('§');
                encoded.push_str(&to_base36(id));
            } else {
                encoded.push_str(&word);
            }
            continue;
        }
        // Two-char operator compaction
        if i + 1 < chars.len() {
            let g2 = match (c, chars[i + 1]) {
                ('-', '>') => Some('→'),
                ('=', '>') => Some('⇒'),
                ('<', '=') => Some('≤'),
                ('>', '=') => Some('≥'),
                ('!', '=') => Some('≠'),
                ('&', '&') => Some('∧'),
                ('|', '|') => Some('∨'),
                ('.', '.') => Some('‥'),
                _ => None,
            };
            if let Some(g) = g2 {
                encoded.push(g);
                i += 2;
                continue;
            }
        }
        if c == '\n' {
            if !encoded.ends_with('\n') {
                encoded.push('\n');
            }
            i += 1;
            while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') { i += 1; }
            continue;
        }
        if c == ' ' {
            let prev = encoded.chars().last();
            let next = chars.get(i + 1).copied();
            if needs_space(prev, next) {
                encoded.push(' ');
            }
            i += 1;
            continue;
        }
        encoded.push(c);
        i += 1;
    }

    let mut out = String::from("@ALC1\n");
    if !table.is_empty() {
        out.push_str(&table.join(","));
    }
    out.push('\n');
    out.push_str(encoded.trim());
    out.push('\n');
    out
}

fn is_valid_sym_table_line(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split(',').all(|tok| {
        let mut cs = tok.chars();
        match cs.next() {
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                cs.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            }
            _ => false,
        }
    })
}

/// Decode an `@ALC1` wire payload into Aleph source text without invoking the parser.
pub fn unpack_ai_source(packed: &str) -> Result<String, String> {
    decode_ai_source(packed).map(|(_, src)| src)
}

/// Decode an `@ALC1` wire payload and parse it with a caller-supplied parser function.
pub fn unpack_ai_with<F, E>(packed: &str, parse_fn: F) -> Result<Program, String>
where
    F: FnOnce(&str) -> Result<Program, E>,
    E: std::fmt::Display,
{
    let (body_non_empty, out) = decode_ai_source(packed)?;
    if !body_non_empty && out.is_empty() {
        return Ok(Program { items: Vec::new() });
    }
    let prog = parse_fn(&out).map_err(|d| d.to_string())?;
    if body_non_empty && prog.items.is_empty() {
        return Err("ALC1 body was non-empty but decoded to 0 items".to_string());
    }
    Ok(prog)
}

pub fn unpack_ai(packed: &str) -> Result<Program, String> {
    unpack_ai_with(packed, crate::parser::parse)
}

fn decode_ai_source(packed: &str) -> Result<(bool, String), String> {
    let normalized = packed.replace("\r\n", "\n");
    let Some((header, rest)) = normalized.split_once('\n') else {
        if normalized.trim() == "@ALC1" {
            return Ok((false, String::new()));
        }
        return Err("missing @ALC1 header".to_string());
    };
    if header.trim() != "@ALC1" {
        return Err("missing @ALC1 header".to_string());
    }
    let (table, body): (Vec<&str>, &str) = if let Some((second, third)) = rest.split_once('\n') {
        if is_valid_sym_table_line(second) {
            let tbl = if second.trim().is_empty() {
                Vec::new()
            } else {
                second.split(',').collect()
            };
            (tbl, third)
        } else {
            (Vec::new(), rest)
        }
    } else if is_valid_sym_table_line(rest) && rest.trim().is_empty() {
        (Vec::new(), "")
    } else if is_valid_sym_table_line(rest) {
        return Err("missing @ALC1 program body after symbol table".to_string());
    } else {
        (Vec::new(), rest)
    };

    let mut out = String::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() { i += 2; continue; }
                if chars[i] == '"' { i += 1; break; }
                i += 1;
            }
            let lit: String = chars[start..i].iter().collect();
            out.push_str(&lit);
            continue;
        }
        if c == '§' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() { i += 1; }
            let code: String = chars[start..i].iter().collect();
            let id = from_base36(&code).ok_or_else(|| format!("bad symbol id §{}", code))?;
            let word = table.get(id).ok_or_else(|| format!("unknown symbol §{}", code))?;
            if let Some(prev) = out.chars().last() {
                if prev.is_ascii_alphanumeric() || prev == '_' { out.push(' '); }
            }
            out.push_str(word);
            if let Some(&next) = chars.get(i) {
                if next.is_ascii_alphanumeric() || next == '_' || next == '§' || glyph_to_kw(next).is_some() {
                    out.push(' ');
                }
            }
            continue;
        }
        if let Some(kw) = glyph_to_kw(c) {
            if let Some(prev) = out.chars().last() {
                if prev.is_ascii_alphanumeric() || prev == '_' { out.push(' '); }
            }
            out.push_str(kw);
            if let Some(&next) = chars.get(i + 1) {
                if next.is_ascii_alphanumeric() || next == '_' || next == '§' || glyph_to_kw(next).is_some() {
                    out.push(' ');
                }
            }
            i += 1;
            continue;
        }
        if let Some(op) = glyph_to_op(c) {
            out.push_str(op);
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }

    Ok((!body.trim().is_empty(), out))
}

fn kw_to_glyph(w: &str) -> Option<char> {
    match w {
        "fn" => Some('λ'),
        "let" => Some('ℓ'),
        "mut" => Some('μ'),
        "return" => Some('↩'),
        "prove" => Some('⊨'),
        "assert" => Some('⊢'),
        "decreases" => Some('↓'),
        "pre" => Some('⟨'),
        "post" => Some('⟩'),
        "inv" => Some('◇'),
        "state" => Some('σ'),
        "action" => Some('α'),
        "float" => Some('ℝ'),
        "int" => Some('ℤ'),
        "bool" => Some('𝔹'),
        "else" => Some('⫶'),
        "while" => Some('↻'),
        "true" => Some('⊤'),
        "false" => Some('⊥'),
        "pub" => Some('⊕'),
        "out" => Some('⊳'),
        "own" => Some('◈'),
        "video" => Some('▶'),
        "mesh" => Some('△'),
        "game" => Some('◎'),
        "app" => Some('▣'),
        "web" => Some('⊞'),
        _ => None,
    }
}

fn glyph_to_kw(c: char) -> Option<&'static str> {
    match c {
        'λ' => Some("fn"),
        'ℓ' => Some("let"),
        'μ' => Some("mut"),
        '↩' => Some("return"),
        '⊨' => Some("prove"),
        '⊢' => Some("assert"),
        '↓' => Some("decreases"),
        '⟨' => Some("pre"),
        '⟩' => Some("post"),
        '◇' => Some("inv"),
        'σ' => Some("state"),
        'α' => Some("action"),
        'ℝ' => Some("float"),
        'ℤ' => Some("int"),
        '𝔹' => Some("bool"),
        '⫶' => Some("else"),
        '↻' => Some("while"),
        '⊤' => Some("true"),
        '⊥' => Some("false"),
        '⊕' => Some("pub"),
        '⊳' => Some("out"),
        '◈' => Some("own"),
        '▶' => Some("video"),
        '△' => Some("mesh"),
        '◎' => Some("game"),
        '▣' => Some("app"),
        '⊞' => Some("web"),
        _ => None,
    }
}

fn glyph_to_op(c: char) -> Option<&'static str> {
    match c {
        '→' => Some("->"),
        '⇒' => Some("=>"),
        '≤' => Some("<="),
        '≥' => Some(">="),
        '≠' => Some("!="),
        '∧' => Some("&&"),
        '∨' => Some("||"),
        '‥' => Some(".."),
        _ => None,
    }
}

fn needs_space(prev: Option<char>, next: Option<char>) -> bool {
    let (Some(p), Some(n)) = (prev, next) else { return false };
    let is_w = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if is_w(p) && is_w(n) {
        return true;
    }
    if (p == '-' && n == '>') || (p == '=' && n == '>') || (p == '/' && n == '/') {
        return true;
    }
    if p == ' ' || n == ' ' || n == '\n' {
        return false;
    }
    if p == '"' && is_w(n) {
        return true;
    }
    if is_w(p) && n == '"' {
        return true;
    }
    if is_w(p) && n == '~' {
        return true;
    }
    if is_w(p) && n == '$' {
        return true;
    }
    false
}

fn to_base36(mut n: usize) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let alphabet = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    while n > 0 {
        s.push(alphabet[n % 36] as char);
        n /= 36;
    }
    s.into_iter().rev().collect()
}

fn from_base36(s: &str) -> Option<usize> {
    if s.is_empty() {
        return None;
    }
    let mut v = 0usize;
    for b in s.bytes() {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as usize,
            b'a'..=b'z' => (b - b'a' + 10) as usize,
            _ => return None,
        };
        v = v.checked_mul(36)?.checked_add(d)?;
    }
    Some(v)
}

/// Rough token estimate matching BPE tokenization heuristics (~3.8 chars/token + punct splits).
pub fn estimate_tokens(src: &str) -> usize {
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

fn format_item(item: &Item, out: &mut String) {
    match item {
        Item::Fn(f) => {
            if f.is_pub {
                out.push_str("pub ");
            }
            if f.is_out {
                out.push_str("out ");
            }
            out.push_str("fn ");
            out.push_str(&f.name);
            format_params(&f.params, out);
            if let Some(r) = &f.ret {
                out.push_str(" -> ");
                format_type(r, out);
            }
            for p in &f.pres {
                out.push_str(" pre ");
                format_expr(p, out, 0);
            }
            for p in &f.posts {
                out.push_str(" post ");
                format_expr(p, out, 0);
            }
            if let Some(d) = &f.decreases {
                out.push_str(" decreases ");
                format_expr(d, out, 0);
            }
            out.push(' ');
            format_block(&f.body, out, 0);
        }
        Item::Prove(p) => {
            out.push_str("prove ");
            out.push_str(&p.name);
            if !p.params.is_empty() {
                format_params(&p.params, out);
            }
            for pre in &p.pres {
                out.push_str(" pre ");
                format_expr(pre, out, 0);
            }
            out.push_str(" { ");
            format_expr(&p.goal, out, 0);
            out.push_str(" }");
        }
        Item::Struct(st) => {
            if st.is_pub { out.push_str("pub "); }
            out.push_str("struct ");
            out.push_str(&st.name);
            out.push_str(" { ");
            for (i, f) in st.fields.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                out.push_str(&f.name);
                out.push_str(": ");
                format_type(&f.ty, out);
            }
            out.push_str(" }");
        }
        Item::Enum(en) => {
            if en.is_pub { out.push_str("pub "); }
            out.push_str("enum ");
            out.push_str(&en.name);
            out.push_str(" { ");
            for (i, v) in en.variants.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                out.push_str(&v.name);
                if !v.payload.is_empty() {
                    out.push('(');
                    for (j, ty) in v.payload.iter().enumerate() {
                        if j > 0 { out.push_str(", "); }
                        format_type(ty, out);
                    }
                    out.push(')');
                }
            }
            out.push_str(" }");
        }
        Item::Import(imp) => {
            out.push_str("import \"");
            out.push_str(&escape_str(&imp.path));
            out.push('"');
            if let Some(a) = &imp.alias {
                out.push_str(" as ");
                out.push_str(a);
            }
        }
        Item::TypeAlias(t) => {
            out.push_str("type ");
            out.push_str(&t.name);
            out.push_str(" = ");
            format_type(&t.ty, out);
        }
        Item::GlobalLet(l) => format_let(l, out, 0),
        Item::Domain(d) => {
            out.push_str(d.kind.as_str());
            out.push_str(" \"");
            out.push_str(&escape_str(&d.name));
            out.push_str("\" {\n");
            for e in &d.entries {
                format_domain_entry(e, out, 1);
            }
            out.push('}');
        }
    }
}

fn format_domain_entry(e: &DomainEntry, out: &mut String, indent: usize) {
    push_indent(out, indent);
    match e {
        DomainEntry::State { name, ty, init, .. } => {
            out.push_str("state ");
            out.push_str(name);
            if let Some(t) = ty {
                out.push_str(": ");
                format_type(t, out);
            }
            out.push_str(" = ");
            format_expr(init, out, 0);
            out.push('\n');
        }
        DomainEntry::Invariant { cond, .. } => {
            out.push_str("inv ");
            format_expr(cond, out, 0);
            out.push('\n');
        }
        DomainEntry::Action { name, params, body, .. } => {
            out.push_str("action ");
            out.push_str(name);
            format_params(params, out);
            out.push(' ');
            format_block(body, out, indent);
            out.push('\n');
        }
        DomainEntry::Handler { event, params, body, .. } => {
            out.push_str("on ");
            out.push_str(event);
            if !params.is_empty() {
                format_params(params, out);
            }
            out.push(' ');
            format_block(body, out, indent);
            out.push('\n');
        }
        DomainEntry::Prop { key, value, .. } => {
            out.push_str(key);
            out.push_str(": ");
            format_expr(value, out, 0);
            out.push('\n');
        }
        DomainEntry::Node { name, label, args, children, .. } => {
            out.push_str(name);
            if let Some(l) = label {
                if name == "track" || name == "entity" || name == "layer" {
                    out.push(' ');
                    out.push_str(l);
                } else {
                    out.push_str(" \"");
                    out.push_str(&escape_str(l));
                    out.push('"');
                }
            }
            if !args.is_empty() {
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if let Some(k) = &a.key {
                        out.push_str(k);
                        out.push_str(": ");
                    }
                    format_expr(&a.value, out, 0);
                }
                out.push(')');
            }
            if !children.is_empty() {
                out.push_str(" {\n");
                for c in children {
                    format_domain_entry(c, out, indent + 1);
                }
                push_indent(out, indent);
                out.push('}');
            }
            out.push('\n');
        }
    }
}

fn format_params(params: &[Param], out: &mut String) {
    out.push('(');
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&p.name);
        if !matches!(p.ty.kind, TypeKind::Any) || p.ty.refine.is_some() || p.ty.unit.is_some() || p.ty.owned {
            out.push_str(": ");
            format_type(&p.ty, out);
        }
    }
    out.push(')');
}

fn format_type(t: &TypeExpr, out: &mut String) {
    if t.owned {
        out.push_str("own ");
    }
    match &t.kind {
        TypeKind::Int => out.push_str("int"),
        TypeKind::Float => out.push_str("float"),
        TypeKind::Bool => out.push_str("bool"),
        TypeKind::Str => out.push_str("str"),
        TypeKind::UnitVoid => out.push_str("void"),
        TypeKind::Any => out.push_str("any"),
        TypeKind::List(inner) => {
            out.push_str("list<");
            format_type(inner, out);
            out.push('>');
        }
        TypeKind::Map(k, v) => {
            out.push_str("map<");
            format_type(k, out);
            out.push_str(", ");
            format_type(v, out);
            out.push('>');
        }
        TypeKind::Option(inner) => {
            out.push_str("Option<");
            format_type(inner, out);
            out.push('>');
        }
        TypeKind::Result(ok, err) => {
            out.push_str("Result<");
            format_type(ok, out);
            out.push_str(", ");
            format_type(err, out);
            out.push('>');
        }
        TypeKind::Tuple(ts) => {
            out.push('(');
            for (i, ty) in ts.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_type(ty, out);
            }
            out.push(')');
        }
        TypeKind::Named(n) => out.push_str(n),
    }
    if let Some(r) = &t.refine {
        match r {
            Refine::Range(a, b) => {
                out.push('[');
                format_expr(a, out, 0);
                out.push_str("..");
                format_expr(b, out, 0);
                out.push(']');
            }
            Refine::Pred(_, p) => {
                out.push_str(" { ");
                format_expr(p, out, 0);
                out.push_str(" }");
            }
        }
    }
    if let Some(u) = &t.unit {
        if !u.is_dimensionless() {
            out.push(' ');
            out.push_str(&u.format_short());
        }
    }
}

fn format_block(b: &Block, out: &mut String, indent: usize) {
    if b.stmts.is_empty() && b.tail.is_none() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    for s in &b.stmts {
        push_indent(out, indent + 1);
        format_stmt(s, out, indent + 1);
        out.push('\n');
    }
    if let Some(t) = &b.tail {
        push_indent(out, indent + 1);
        format_expr(t, out, indent + 1);
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
}

fn format_let(l: &LetStmt, out: &mut String, indent: usize) {
    if l.is_out {
        out.push_str("out ");
    }
    if l.mutable {
        out.push_str("mut ");
    } else {
        out.push_str("let ");
    }
    out.push_str(&l.name);
    if let Some(t) = &l.ty {
        out.push_str(": ");
        format_type(t, out);
    }
    out.push_str(" = ");
    format_expr(&l.init, out, indent);
}

fn format_stmt(s: &Stmt, out: &mut String, indent: usize) {
    match s {
        Stmt::Let(l) => format_let(l, out, indent),
        Stmt::Assign { name, index, value, .. } => {
            out.push_str(name);
            if let Some(idx) = index {
                out.push('[');
                format_expr(idx, out, 0);
                out.push(']');
            }
            out.push_str(" = ");
            format_expr(value, out, indent);
        }
        Stmt::Assert { cond, msg, .. } => {
            out.push_str("assert ");
            format_expr(cond, out, 0);
            if let Some(m) = msg {
                out.push_str(", \"");
                out.push_str(&escape_str(m));
                out.push('"');
            }
        }
        Stmt::Return { value, .. } => {
            out.push_str("return");
            if let Some(v) = value {
                out.push(' ');
                format_expr(v, out, indent);
            }
        }
        Stmt::Out { value, .. } => {
            out.push_str("out ");
            format_expr(value, out, indent);
        }
        Stmt::For { var, start, end, inclusive, inv, body, .. } => {
            out.push_str("for ");
            out.push_str(var);
            out.push_str(" in ");
            format_expr(start, out, 0);
            out.push_str(if *inclusive { "..=" } else { ".." });
            format_expr(end, out, 0);
            if let Some(i) = inv {
                out.push_str(" inv ");
                format_expr(i, out, 0);
            }
            out.push(' ');
            format_block(body, out, indent);
        }
        Stmt::While { cond, inv, body, .. } => {
            out.push_str("while ");
            format_expr(cond, out, 0);
            if let Some(i) = inv {
                out.push_str(" inv ");
                format_expr(i, out, 0);
            }
            out.push(' ');
            format_block(body, out, indent);
        }
        Stmt::Expr { expr, .. } => format_expr(expr, out, indent),
    }
}

pub fn format_expr_str(e: &Expr) -> String {
    let mut s = String::new();
    format_expr(e, &mut s, 0);
    s
}

fn format_expr(e: &Expr, out: &mut String, indent: usize) {
    match &e.kind {
        ExprKind::Int(v, u) => {
            out.push_str(&v.to_string());
            if let Some((unit, _)) = u {
                out.push_str(&unit_suffix_hint(*unit));
            }
        }
        ExprKind::Float(v, u) => {
            let s = if !v.is_finite() {
                format!("{}", v)
            } else if v.abs() >= 1e15 || (*v != 0.0 && v.abs() < 1e-4) {
                format!("{:e}", v)
            } else {
                let mut t = format!("{}", v);
                if !t.contains('.') && !t.contains('e') && !t.contains('E') {
                    t.push_str(".0");
                }
                t
            };
            out.push_str(&s);
            if let Some((unit, _)) = u {
                out.push_str(&unit_suffix_hint(*unit));
            }
        }
        ExprKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Str(s) => {
            out.push('"');
            out.push_str(&escape_str(s));
            out.push('"');
        }
        ExprKind::Var(n) => out.push_str(n),
        ExprKind::List(es) => {
            out.push('[');
            for (i, x) in es.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_expr(x, out, 0);
            }
            out.push(']');
        }
        ExprKind::Tuple(es) => {
            out.push('(');
            for (i, x) in es.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_expr(x, out, 0);
            }
            if es.len() == 1 { out.push(','); }
            out.push(')');
        }
        ExprKind::Map(entries) => {
            if entries.is_empty() {
                out.push_str("map{}");
            } else {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 { out.push_str(", "); }
                    format_expr(k, out, 0);
                    out.push_str(": ");
                    format_expr(v, out, 0);
                }
                out.push('}');
            }
        }
        ExprKind::StructInit { name, fields } => {
            out.push_str(name);
            out.push_str(" { ");
            for (i, (k, v)) in fields.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                out.push_str(k);
                out.push_str(": ");
                format_expr(v, out, 0);
            }
            out.push_str(" }");
        }
        ExprKind::VariantInit { enum_name, variant, args } => {
            out.push_str(enum_name);
            out.push_str("::");
            out.push_str(variant);
            if !args.is_empty() {
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 { out.push_str(", "); }
                    format_expr(a, out, 0);
                }
                out.push(')');
            }
        }
        ExprKind::Field { target, name } => {
            format_expr(target, out, 0);
            out.push('.');
            out.push_str(name);
        }
        ExprKind::Try(inner) => {
            format_expr(inner, out, 0);
            out.push('?');
        }
        ExprKind::Match { scrutinee, arms } => {
            out.push_str("match ");
            format_expr(scrutinee, out, 0);
            out.push_str(" { ");
            for (i, arm) in arms.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_pattern(&arm.pat, out);
                out.push_str(" => ");
                format_expr(&arm.body, out, indent + 2);
            }
            out.push_str(" }");
        }
        ExprKind::NamedCall { name, args } => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if let Some(k) = &a.key {
                    out.push_str(k);
                    out.push_str(": ");
                }
                format_expr(&a.value, out, 0);
            }
            out.push(')');
        }
        ExprKind::Index { target, index } => {
            format_expr(target, out, 0);
            out.push('[');
            format_expr(index, out, 0);
            out.push(']');
        }
        ExprKind::Unary { op, expr } => {
            match op {
                UnOp::Neg => out.push('-'),
                UnOp::Not => out.push('!'),
            }
            let need_p = matches!(expr.kind, ExprKind::Binary { .. });
            if need_p {
                out.push('(');
            }
            format_expr(expr, out, 0);
            if need_p {
                out.push(')');
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let p = op.precedence();
            let l_wrap = matches!(&lhs.kind, ExprKind::Binary { op: lo, .. } if lo.precedence() < p);
            let r_wrap = matches!(&rhs.kind, ExprKind::Binary { op: ro, .. } if ro.precedence() < p || (ro.precedence() == p && !op.is_right_assoc()));
            if l_wrap { out.push('('); }
            format_expr(lhs, out, 0);
            if l_wrap { out.push(')'); }
            out.push(' ');
            out.push_str(op.as_str());
            out.push(' ');
            if r_wrap { out.push('('); }
            format_expr(rhs, out, 0);
            if r_wrap { out.push(')'); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            out.push_str("if ");
            format_expr(cond, out, 0);
            out.push(' ');
            format_block(then_br, out, indent);
            if let Some(el) = else_br {
                out.push_str(" else ");
                format_block(el, out, indent);
            }
        }
        ExprKind::Block(b) => format_block(b, out, indent),
        ExprKind::Range(a, b) => {
            format_expr(a, out, 0);
            out.push_str("..");
            format_expr(b, out, 0);
        }
        ExprKind::RangeInclusive(a, b) => {
            format_expr(a, out, 0);
            out.push_str("..=");
            format_expr(b, out, 0);
        }
    }
}

pub fn format_pattern_str(p: &Pattern) -> String {
    let mut s = String::new();
    format_pattern(p, &mut s);
    s
}

fn format_pattern(p: &Pattern, out: &mut String) {
    match p {
        Pattern::Wildcard => out.push('_'),
        Pattern::Bind(n) => out.push_str(n),
        Pattern::Int(v) => out.push_str(&v.to_string()),
        Pattern::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Pattern::Str(s) => {
            out.push('"');
            out.push_str(&escape_str(s));
            out.push('"');
        }
        Pattern::Tuple(ps) => {
            out.push('(');
            for (i, q) in ps.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_pattern(q, out);
            }
            out.push(')');
        }
        Pattern::Variant { enum_name, variant, args } => {
            if let Some(en) = enum_name {
                out.push_str(en);
                out.push_str("::");
            }
            out.push_str(variant);
            if !args.is_empty() {
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 { out.push_str(", "); }
                    format_pattern(a, out);
                }
                out.push(')');
            }
        }
        Pattern::Struct { name, fields } => {
            out.push_str(name);
            out.push_str(" { ");
            for (i, (k, fp)) in fields.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                out.push_str(k);
                out.push_str(": ");
                format_pattern(fp, out);
            }
            out.push_str(" }");
        }
    }
}

fn unit_suffix_hint(u: Unit) -> String {
    if u == Unit::M { "m".into() }
    else if u == Unit::S { "s".into() }
    else if u == Unit::KG { "kg".into() }
    else if u == Unit::RAD { "rad".into() }
    else if u == Unit::PX { "px".into() }
    else if u == Unit::HZ { "Hz".into() }
    else if u == Unit::U { "norm".into() }
    else { String::new() }
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

fn escape_str(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => r.push_str("\\\\"),
            '"' => r.push_str("\\\""),
            '\n' => r.push_str("\\n"),
            '\t' => r.push_str("\\t"),
            '\r' => r.push_str("\\r"),
            other => r.push(other),
        }
    }
    r
}
