pub mod cad_export;
pub mod game;
pub mod mesh3d;
pub mod video;
pub mod web;

use crate::ast::*;
use crate::sym::as_num;

pub fn get_prop_str(entries: &[DomainEntry], key: &str) -> Option<String> {
    for e in entries {
        if let DomainEntry::Prop { key: k, value, .. } = e {
            if k == key {
                return match &value.kind {
                    ExprKind::Str(s) => Some(s.clone()),
                    ExprKind::Var(s) => Some(s.clone()),
                    _ => Some(crate::printer::format_expr_str(value)),
                };
            }
        }
    }
    None
}

pub fn get_prop_num(entries: &[DomainEntry], key: &str) -> Option<f64> {
    for e in entries {
        if let DomainEntry::Prop { key: k, value, .. } = e {
            if k == key {
                return as_num(value);
            }
        }
    }
    None
}

pub fn get_arg_str(args: &[NodeArg], key: &str, pos: usize) -> Option<String> {
    for a in args {
        if a.key.as_deref() == Some(key) {
            return Some(match &a.value.kind {
                ExprKind::Str(s) => s.clone(),
                ExprKind::Var(s) => s.clone(),
                _ => crate::printer::format_expr_str(&a.value),
            });
        }
    }
    args.get(pos).filter(|a| a.key.is_none()).map(|a| match &a.value.kind {
        ExprKind::Str(s) => s.clone(),
        ExprKind::Var(s) => s.clone(),
        _ => crate::printer::format_expr_str(&a.value),
    })
}

pub fn get_arg_num(args: &[NodeArg], key: &str, pos: usize) -> Option<f64> {
    for a in args {
        if a.key.as_deref() == Some(key) {
            return as_num(&a.value);
        }
    }
    args.get(pos).filter(|a| a.key.is_none()).and_then(|a| as_num(&a.value))
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Escape a string as a safe double-quoted JS literal that cannot break out of `<script>`.
pub fn js_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\'' => out.push_str("\\u0027"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub fn is_safe_ident(s: &str) -> bool {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            cs.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        }
        _ => false,
    }
}

/// Validate a CSS color value against strict hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`)
/// or an allowlisted ASCII named color; otherwise return `fallback`.
pub fn sanitize_css_color(s: &str, fallback: &str) -> String {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return format!("#{}", hex);
        }
    }
    const NAMED: &[&str] = &[
        "black", "white", "red", "green", "blue", "cyan", "magenta", "yellow",
        "orange", "purple", "pink", "teal", "navy", "slate", "gray", "grey",
        "silver", "gold", "lime", "aqua", "indigo", "violet", "emerald", "sky",
    ];
    let lower = t.to_ascii_lowercase();
    if NAMED.contains(&lower.as_str()) {
        return lower;
    }
    fallback.to_string()
}

pub fn parse_hex_color(s: &str) -> [u8; 3] {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(128);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(128);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(128);
        [r, g, b]
    } else if h.len() == 3 {
        let r = u8::from_str_radix(&h[0..1], 16).unwrap_or(8) * 17;
        let g = u8::from_str_radix(&h[1..2], 16).unwrap_or(8) * 17;
        let b = u8::from_str_radix(&h[2..3], 16).unwrap_or(8) * 17;
        [r, g, b]
    } else {
        [100, 140, 255]
    }
}
