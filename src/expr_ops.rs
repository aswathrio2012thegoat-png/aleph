use crate::ast::*;
use crate::units::Unit;

/// Logically negate a boolean condition expression, flipping comparison operators directly when possible.
pub fn negate_cond(c: &Expr) -> Expr {
    match &c.kind {
        ExprKind::Unary { op: UnOp::Not, expr } => (**expr).clone(),
        ExprKind::Binary { op, lhs, rhs } => {
            let flipped = match op {
                BinOp::Lt => Some(BinOp::Ge),
                BinOp::Le => Some(BinOp::Gt),
                BinOp::Gt => Some(BinOp::Le),
                BinOp::Ge => Some(BinOp::Lt),
                BinOp::Eq => Some(BinOp::Ne),
                BinOp::Ne => Some(BinOp::Eq),
                _ => None,
            };
            if let Some(f) = flipped {
                Expr::new(ExprKind::Binary { op: f, lhs: lhs.clone(), rhs: rhs.clone() }, c.span)
            } else {
                Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(c.clone()) }, c.span)
            }
        }
        _ => Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(c.clone()) }, c.span),
    }
}

/// Substitute free occurrences of `var` in `e` with `replacement`.
pub fn subst_expr(e: &Expr, var: &str, replacement: &Expr) -> Expr {
    let sp = e.span;
    match &e.kind {
        ExprKind::Var(n) if n == var => replacement.clone(),
        ExprKind::Unary { op, expr } => Expr::new(
            ExprKind::Unary { op: *op, expr: Box::new(subst_expr(expr, var, replacement)) },
            sp,
        ),
        ExprKind::Binary { op, lhs, rhs } => Expr::new(
            ExprKind::Binary {
                op: *op,
                lhs: Box::new(subst_expr(lhs, var, replacement)),
                rhs: Box::new(subst_expr(rhs, var, replacement)),
            },
            sp,
        ),
        ExprKind::NamedCall { name, args } => Expr::new(
            ExprKind::NamedCall {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| NodeArg { key: a.key.clone(), value: subst_expr(&a.value, var, replacement), span: a.span })
                    .collect(),
            },
            sp,
        ),
        ExprKind::Index { target, index } => Expr::new(
            ExprKind::Index {
                target: Box::new(subst_expr(target, var, replacement)),
                index: Box::new(subst_expr(index, var, replacement)),
            },
            sp,
        ),
        ExprKind::If { cond, then_br, else_br } => Expr::new(
            ExprKind::If {
                cond: Box::new(subst_expr(cond, var, replacement)),
                then_br: subst_block(then_br, var, replacement),
                else_br: else_br.as_ref().map(|b| subst_block(b, var, replacement)),
            },
            sp,
        ),
        ExprKind::Block(b) => Expr::new(ExprKind::Block(subst_block(b, var, replacement)), sp),
        _ => e.clone(),
    }
}

fn subst_block(b: &Block, var: &str, replacement: &Expr) -> Block {
    let stmts = b.stmts.iter().map(|s| match s {
        Stmt::Expr { expr, span } => Stmt::Expr { expr: subst_expr(expr, var, replacement), span: *span },
        Stmt::Return { value, span } => Stmt::Return { value: value.as_ref().map(|v| subst_expr(v, var, replacement)), span: *span },
        other => other.clone(),
    }).collect();
    let tail = b.tail.as_ref().map(|t| Box::new(subst_expr(t, var, replacement)));
    Block { stmts, tail, span: b.span }
}

/// Format a `TypeExpr` for display, matching the canonical LSP/agent representation.
pub fn format_type_expr(t: &TypeExpr) -> String {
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
            Refine::Range(lo, hi) => s.push_str(&format!("[{}..{}]", format_expr_inline(lo), format_expr_inline(hi))),
            Refine::Pred(vn, pred) => s.push_str(&format!(" {{ {}: {} }}", vn, format_expr_inline(pred))),
        }
    }
    if t.owned {
        s = format!("own {}", s);
    }
    s
}

fn format_expr_inline(e: &Expr) -> String {
    let mut out = String::new();
    format_expr_buf(e, &mut out, 0);
    out
}

fn format_block_buf(b: &Block, out: &mut String, indent: usize) {
    if b.stmts.is_empty() && b.tail.is_none() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    for s in &b.stmts {
        push_indent(out, indent + 1);
        format_stmt_buf(s, out, indent + 1);
        out.push('\n');
    }
    if let Some(t) = &b.tail {
        push_indent(out, indent + 1);
        format_expr_buf(t, out, indent + 1);
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
}

fn format_let_buf(l: &LetStmt, out: &mut String, indent: usize) {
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
        out.push_str(&format_type_expr(t));
    }
    out.push_str(" = ");
    format_expr_buf(&l.init, out, indent);
}

fn format_stmt_buf(s: &Stmt, out: &mut String, indent: usize) {
    match s {
        Stmt::Let(l) => format_let_buf(l, out, indent),
        Stmt::Assign { name, index, value, .. } => {
            out.push_str(name);
            if let Some(idx) = index {
                out.push('[');
                format_expr_buf(idx, out, 0);
                out.push(']');
            }
            out.push_str(" = ");
            format_expr_buf(value, out, indent);
        }
        Stmt::Assert { cond, msg, .. } => {
            out.push_str("assert ");
            format_expr_buf(cond, out, 0);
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
                format_expr_buf(v, out, indent);
            }
        }
        Stmt::Out { value, .. } => {
            out.push_str("out ");
            format_expr_buf(value, out, indent);
        }
        Stmt::For { var, start, end, inclusive, inv, body, .. } => {
            out.push_str("for ");
            out.push_str(var);
            out.push_str(" in ");
            format_expr_buf(start, out, 0);
            out.push_str(if *inclusive { "..=" } else { ".." });
            format_expr_buf(end, out, 0);
            if let Some(i) = inv {
                out.push_str(" inv ");
                format_expr_buf(i, out, 0);
            }
            out.push(' ');
            format_block_buf(body, out, indent);
        }
        Stmt::While { cond, inv, body, .. } => {
            out.push_str("while ");
            format_expr_buf(cond, out, 0);
            if let Some(i) = inv {
                out.push_str(" inv ");
                format_expr_buf(i, out, 0);
            }
            out.push(' ');
            format_block_buf(body, out, indent);
        }
        Stmt::Expr { expr, .. } => format_expr_buf(expr, out, indent),
    }
}

fn format_expr_buf(e: &Expr, out: &mut String, indent: usize) {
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
                if i > 0 { out.push_str(", "); }
                format_expr_buf(x, out, 0);
            }
            out.push(']');
        }
        ExprKind::Tuple(es) => {
            out.push('(');
            for (i, x) in es.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_expr_buf(x, out, 0);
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
                    format_expr_buf(k, out, 0);
                    out.push_str(": ");
                    format_expr_buf(v, out, 0);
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
                format_expr_buf(v, out, 0);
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
                    format_expr_buf(a, out, 0);
                }
                out.push(')');
            }
        }
        ExprKind::Field { target, name } => {
            format_expr_buf(target, out, 0);
            out.push('.');
            out.push_str(name);
        }
        ExprKind::Try(inner) => {
            format_expr_buf(inner, out, 0);
            out.push('?');
        }
        ExprKind::Match { scrutinee, arms } => {
            out.push_str("match ");
            format_expr_buf(scrutinee, out, 0);
            out.push_str(" { ");
            for (i, arm) in arms.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                format_pattern_buf(&arm.pat, out);
                out.push_str(" => ");
                format_expr_buf(&arm.body, out, indent + 2);
            }
            out.push_str(" }");
        }
        ExprKind::NamedCall { name, args } => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                if let Some(k) = &a.key {
                    out.push_str(k);
                    out.push_str(": ");
                }
                format_expr_buf(&a.value, out, 0);
            }
            out.push(')');
        }
        ExprKind::Index { target, index } => {
            format_expr_buf(target, out, 0);
            out.push('[');
            format_expr_buf(index, out, 0);
            out.push(']');
        }
        ExprKind::Unary { op, expr } => {
            match op {
                UnOp::Neg => out.push('-'),
                UnOp::Not => out.push('!'),
            }
            let need_p = matches!(expr.kind, ExprKind::Binary { .. });
            if need_p { out.push('('); }
            format_expr_buf(expr, out, 0);
            if need_p { out.push(')'); }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let p = op.precedence();
            let l_wrap = matches!(&lhs.kind, ExprKind::Binary { op: lo, .. } if lo.precedence() < p);
            let r_wrap = matches!(&rhs.kind, ExprKind::Binary { op: ro, .. } if ro.precedence() < p || (ro.precedence() == p && !op.is_right_assoc()));
            if l_wrap { out.push('('); }
            format_expr_buf(lhs, out, 0);
            if l_wrap { out.push(')'); }
            out.push(' ');
            out.push_str(op.as_str());
            out.push(' ');
            if r_wrap { out.push('('); }
            format_expr_buf(rhs, out, 0);
            if r_wrap { out.push(')'); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            out.push_str("if ");
            format_expr_buf(cond, out, 0);
            out.push(' ');
            format_block_buf(then_br, out, indent);
            if let Some(el) = else_br {
                out.push_str(" else ");
                format_block_buf(el, out, indent);
            }
        }
        ExprKind::Block(b) => format_block_buf(b, out, indent),
        ExprKind::Range(a, b) => {
            format_expr_buf(a, out, 0);
            out.push_str("..");
            format_expr_buf(b, out, 0);
        }
        ExprKind::RangeInclusive(a, b) => {
            format_expr_buf(a, out, 0);
            out.push_str("..=");
            format_expr_buf(b, out, 0);
        }
    }
}

fn format_pattern_buf(p: &Pattern, out: &mut String) {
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
                format_pattern_buf(q, out);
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
                    format_pattern_buf(a, out);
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
                format_pattern_buf(fp, out);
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
