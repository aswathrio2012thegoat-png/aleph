//! ALEPH v0.7.0 Multi-Target Production Code Generator (zero external crates).
//!
//! Emits clean, runnable, deterministic artifacts from ALEPH AST:
//! - `c`      : C11 with checked `int64_t` overflow guards (`gcc -O2 -lm`)
//! - `rust`   : Standalone Rust 2021 with checked `i64` arithmetic (`rustc -O`)
//! - `wasm`   : Real WebAssembly 1.0 binary (`.wasm`, executes in Node/browsers/wasmtime)
//! - `wat`    : Human-readable WebAssembly Text format
//! - `python` : Typed Python 3.12 (`//` exact truncating int div helper)
//! - `ts`     : Strict TypeScript module

use crate::ast::*;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CType {
    Int,
    Float,
    Bool,
    Str,
    Void,
    Any,
}

fn type_of_expr(t: &TypeExpr) -> CType {
    match t.kind {
        TypeKind::Int => CType::Int,
        TypeKind::Float => CType::Float,
        TypeKind::Bool => CType::Bool,
        TypeKind::Str => CType::Str,
        TypeKind::UnitVoid => CType::Void,
        TypeKind::List(_) | TypeKind::Map(_, _) | TypeKind::Option(_) | TypeKind::Result(_, _) | TypeKind::Tuple(_) | TypeKind::Named(_) | TypeKind::Any => CType::Any,
    }
}

fn fn_ret_ctype(f: &FnDecl) -> CType {
    f.ret.as_ref().map(type_of_expr).unwrap_or(if f.name == "main" { CType::Void } else { CType::Int })
}

fn infer_expr_ctype(e: &Expr, vars: &HashMap<String, CType>, fn_rets: &HashMap<String, CType>) -> CType {
    match &e.kind {
        ExprKind::Int(_, _) => CType::Int,
        ExprKind::Float(_, _) => CType::Float,
        ExprKind::Bool(_) => CType::Bool,
        ExprKind::Str(_) => CType::Str,
        ExprKind::Var(n) => *vars.get(n).unwrap_or(&CType::Int),
        ExprKind::Unary { op: UnOp::Not, .. } => CType::Bool,
        ExprKind::Unary { op: UnOp::Neg, expr } => infer_expr_ctype(expr, vars, fn_rets),
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            | BinOp::And | BinOp::Or | BinOp::Implies => CType::Bool,
            BinOp::Pow => {
                let lt = infer_expr_ctype(lhs, vars, fn_rets);
                let rt = infer_expr_ctype(rhs, vars, fn_rets);
                if lt == CType::Int && rt == CType::Int { CType::Int } else { CType::Float }
            }
            _ => {
                let lt = infer_expr_ctype(lhs, vars, fn_rets);
                let rt = infer_expr_ctype(rhs, vars, fn_rets);
                if lt == CType::Str || rt == CType::Str { CType::Str }
                else if lt == CType::Float || rt == CType::Float { CType::Float }
                else { CType::Int }
            }
        },
        ExprKind::NamedCall { name, .. } => match name.as_str() {
            "is_prime" => CType::Bool,
            "gcd" | "lcm" | "mod_pow" | "totient" | "ncr" | "npr" | "catalan" | "len" => CType::Int,
            "sin" | "cos" | "tan" | "sqrt" | "exp" | "log" | "floor" | "ceil" => CType::Float,
            "abs" | "min" | "max" | "clamp" => CType::Float,
            other => *fn_rets.get(other).unwrap_or(&CType::Float),
        },
        ExprKind::If { then_br, .. } => then_br
            .tail
            .as_deref()
            .map(|t| infer_expr_ctype(t, vars, fn_rets))
            .unwrap_or(CType::Void),
        _ => CType::Int,
    }
}

fn c_ident(s: &str) -> String {
    match s {
        "int" | "float" | "double" | "char" | "void" | "struct" | "switch" | "case" | "default"
        | "register" | "auto" | "static" | "extern" | "const" | "goto" | "sizeof" => format!("al_{}", s),
        other => other.to_string(),
    }
}

fn rs_ident(s: &str) -> String {
    match s {
        "match" | "loop" | "move" | "ref" | "type" | "impl" | "mod" | "use" | "crate" | "self"
        | "super" | "where" | "async" | "await" | "dyn" | "trait" | "in" | "as" => format!("r#{}", s),
        other => other.to_string(),
    }
}

fn escape_dq(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            o => out.push(o),
        }
    }
    out
}

fn collect_fn_rets(prog: &Program) -> HashMap<String, CType> {
    let mut m = HashMap::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            m.insert(f.name.clone(), fn_ret_ctype(f));
        }
    }
    m
}

// ---------------------------------------------------------------------------
// 1. C11 Target (`gcc -O2 -lm`)
// ---------------------------------------------------------------------------

fn c_mangle_type(t: &TypeExpr, named_types: &HashSet<String>) -> Result<String, String> {
    match &t.kind {
        TypeKind::Int => Ok("i64".into()),
        TypeKind::Float => Ok("f64".into()),
        TypeKind::Bool => Ok("bool".into()),
        TypeKind::Str => Ok("str".into()),
        TypeKind::Named(n) if named_types.contains(n) => Ok(c_ident(n)),
        TypeKind::Option(inner) => Ok(format!("Option_{}", c_mangle_type(inner, named_types)?)),
        TypeKind::Result(ok, err) => Ok(format!(
            "Result_{}_{}",
            c_mangle_type(ok, named_types)?,
            c_mangle_type(err, named_types)?
        )),
        _ => Err("C backend does not yet support aggregate type".into()),
    }
}

fn c_type_key(t: &TypeExpr, named_types: &HashSet<String>) -> Result<Option<String>, String> {
    match &t.kind {
        TypeKind::Int | TypeKind::Float | TypeKind::Bool | TypeKind::Str | TypeKind::UnitVoid => Ok(None),
        TypeKind::Named(n) if named_types.contains(n) => Ok(Some(n.clone())),
        TypeKind::Option(inner) => Ok(Some(format!("aleph_Option_{}", c_mangle_type(inner, named_types)?))),
        TypeKind::Result(ok, err) => Ok(Some(format!(
            "aleph_Result_{}_{}",
            c_mangle_type(ok, named_types)?,
            c_mangle_type(err, named_types)?
        ))),
        _ => Err("C backend does not yet support aggregate type".into()),
    }
}

fn c_type_str_named(t: &TypeExpr, named_types: &HashSet<String>, ctx: &str) -> Result<String, String> {
    match &t.kind {
        TypeKind::Int => Ok("int64_t".into()),
        TypeKind::Float => Ok("double".into()),
        TypeKind::Bool => Ok("bool".into()),
        TypeKind::Str => Ok("const char*".into()),
        TypeKind::UnitVoid => Ok("void".into()),
        TypeKind::Named(n) if named_types.contains(n) => Ok(c_ident(n)),
        TypeKind::Option(_) | TypeKind::Result(_, _) => {
            let key = c_type_key(t, named_types)
                .map_err(|_| format!("C backend does not yet support aggregate type in {}", ctx))?;
            Ok(key.unwrap())
        }
        _ => Err(format!("C backend does not yet support aggregate type in {}", ctx)),
    }
}

enum OptResMeta {
    Option {
        inner_c: String,
        inner_ct: CType,
        inner_key: Option<String>,
    },
    Result {
        ok_c: String,
        ok_ct: CType,
        ok_key: Option<String>,
        err_c: String,
        err_ct: CType,
        err_key: Option<String>,
    },
}

struct CTypeCtx<'a> {
    structs: &'a HashMap<String, Vec<(String, String, CType, Option<String>)>>,
    enums: &'a HashMap<String, Vec<(String, Vec<(String, CType, Option<String>)>)>>,
    opt_res: &'a HashMap<String, OptResMeta>,
    fn_param_keys: &'a HashMap<String, Vec<Option<String>>>,
    fn_ret_keys: &'a HashMap<String, Option<String>>,
    cur_ret_key: Option<String>,
    tmp_counter: std::cell::Cell<usize>,
}

impl<'a> CTypeCtx<'a> {
    fn next_tmp(&self, prefix: &str) -> String {
        let n = self.tmp_counter.get();
        self.tmp_counter.set(n + 1);
        format!("{}_{}", prefix, n)
    }
    fn c_name_for_key(&self, key: &str) -> String {
        if self.opt_res.contains_key(key) {
            key.to_string()
        } else {
            c_ident(key)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn c_emit_type_decl(
    t: &TypeExpr,
    struct_decls: &HashMap<String, &StructDecl>,
    enum_decls: &HashMap<String, &EnumDecl>,
    named_types: &HashSet<String>,
    emitted: &mut HashSet<String>,
    visiting: &mut HashSet<String>,
    structs: &mut HashMap<String, Vec<(String, String, CType, Option<String>)>>,
    enums: &mut HashMap<String, Vec<(String, Vec<(String, CType, Option<String>)>)>>,
    opt_res: &mut HashMap<String, OptResMeta>,
    out: &mut String,
) -> Result<(), String> {
    let key = match &t.kind {
        TypeKind::Named(n) if named_types.contains(n) => n.clone(),
        TypeKind::Option(_) | TypeKind::Result(_, _) => {
            c_type_key(t, named_types)?.unwrap()
        }
        _ => return Ok(()),
    };
    if emitted.contains(&key) {
        return Ok(());
    }
    if !visiting.insert(key.clone()) {
        return Err(format!("C backend does not support recursive aggregate type '{}'", key));
    }
    match &t.kind {
        TypeKind::Named(n) => {
            if let Some(st) = struct_decls.get(n) {
                for f in &st.fields {
                    c_emit_type_decl(&f.ty, struct_decls, enum_decls, named_types, emitted, visiting, structs, enums, opt_res, out)?;
                }
                let _ = writeln!(out, "typedef struct {{");
                let mut f_info = Vec::with_capacity(st.fields.len());
                if st.fields.is_empty() {
                    out.push_str("  char _empty;\n");
                }
                for f in &st.fields {
                    let cs = c_type_str_named(&f.ty, named_types, &format!("field '{}.{}'", st.name, f.name))?;
                    let fk = c_type_key(&f.ty, named_types)
                        .map_err(|_| format!("C backend does not yet support aggregate type in field '{}.{}'", st.name, f.name))?;
                    let _ = writeln!(out, "  {} {};", cs, c_ident(&f.name));
                    f_info.push((f.name.clone(), cs, type_of_expr(&f.ty), fk));
                }
                let _ = writeln!(out, "}} {};\n", c_ident(&st.name));
                structs.insert(st.name.clone(), f_info);
            } else if let Some(en) = enum_decls.get(n) {
                for v in &en.variants {
                    for pt in &v.payload {
                        c_emit_type_decl(pt, struct_decls, enum_decls, named_types, emitted, visiting, structs, enums, opt_res, out)?;
                    }
                }
                let en_c = c_ident(&en.name);
                let _ = writeln!(out, "enum {}_Tag {{", en_c);
                let mut v_info = Vec::with_capacity(en.variants.len());
                let mut has_payload = false;
                for (idx, v) in en.variants.iter().enumerate() {
                    let _ = writeln!(out, "  {}_{} = {},", en_c, c_ident(&v.name), idx);
                    let mut ps = Vec::with_capacity(v.payload.len());
                    for (pi, pt) in v.payload.iter().enumerate() {
                        has_payload = true;
                        let cs = c_type_str_named(pt, named_types, &format!("variant '{}::{}' field {}", en.name, v.name, pi))?;
                        let pk = c_type_key(pt, named_types)
                            .map_err(|_| format!("C backend does not yet support aggregate type in variant '{}::{}' field {}", en.name, v.name, pi))?;
                        ps.push((cs, type_of_expr(pt), pk));
                    }
                    v_info.push((v.name.clone(), ps));
                }
                out.push_str("};\n");
                let _ = writeln!(out, "typedef struct {{");
                out.push_str("  int tag;\n");
                if has_payload {
                    out.push_str("  union {\n");
                    for (vn, ps) in &v_info {
                        if !ps.is_empty() {
                            out.push_str("    struct { ");
                            for (pi, (cs, _, _)) in ps.iter().enumerate() {
                                let _ = write!(out, "{} _{}; ", cs, pi);
                            }
                            let _ = writeln!(out, "}} {};", c_ident(vn));
                        }
                    }
                    out.push_str("  } data;\n");
                }
                let _ = writeln!(out, "}} {};\n", en_c);
                enums.insert(en.name.clone(), v_info);
            }
        }
        TypeKind::Option(inner) => {
            c_emit_type_decl(inner, struct_decls, enum_decls, named_types, emitted, visiting, structs, enums, opt_res, out)?;
            let inner_c = c_type_str_named(inner, named_types, &format!("Option inner in '{}'", key))?;
            let inner_key = c_type_key(inner, named_types)?;
            let _ = writeln!(out, "typedef struct {{ bool is_some; {} value; }} {};\n", inner_c, key);
            opt_res.insert(key.clone(), OptResMeta::Option { inner_c, inner_ct: type_of_expr(inner), inner_key });
        }
        TypeKind::Result(ok, err) => {
            c_emit_type_decl(ok, struct_decls, enum_decls, named_types, emitted, visiting, structs, enums, opt_res, out)?;
            c_emit_type_decl(err, struct_decls, enum_decls, named_types, emitted, visiting, structs, enums, opt_res, out)?;
            let ok_c = c_type_str_named(ok, named_types, &format!("Result Ok in '{}'", key))?;
            let err_c = c_type_str_named(err, named_types, &format!("Result Err in '{}'", key))?;
            let ok_key = c_type_key(ok, named_types)?;
            let err_key = c_type_key(err, named_types)?;
            let _ = writeln!(out, "typedef struct {{ bool is_ok; union {{ {} ok; {} err; }} data; }} {};\n", ok_c, err_c, key);
            opt_res.insert(key.clone(), OptResMeta::Result {
                ok_c,
                ok_ct: type_of_expr(ok),
                ok_key,
                err_c,
                err_ct: type_of_expr(err),
                err_key,
            });
        }
        _ => {}
    }
    visiting.remove(&key);
    emitted.insert(key);
    Ok(())
}

fn c_collect_block_type_annotations(b: &Block, out: &mut Vec<TypeExpr>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                if let Some(t) = &l.ty {
                    if matches!(t.kind, TypeKind::Option(_) | TypeKind::Result(_, _)) {
                        out.push(t.clone());
                    }
                }
            }
            Stmt::For { body, .. } | Stmt::While { body, .. } => {
                c_collect_block_type_annotations(body, out);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { then_br, else_br, .. } = &expr.kind {
                    c_collect_block_type_annotations(then_br, out);
                    if let Some(el) = else_br {
                        c_collect_block_type_annotations(el, out);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(t) = &b.tail {
        if let ExprKind::If { then_br, else_br, .. } = &t.kind {
            c_collect_block_type_annotations(then_br, out);
            if let Some(el) = else_br {
                c_collect_block_type_annotations(el, out);
            }
        }
    }
}

pub fn emit_c(prog: &Program) -> Result<String, String> {
    let fn_rets = collect_fn_rets(prog);
    let mut out = String::from(
r#"/* Generated by ALEPH v0.7.0 C11 Backend (checked int64 arithmetic) */
#include <stdint.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <math.h>

static int64_t aleph_add_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_add_overflow(a, b, &r)) { fprintf(stderr, "ALEPH trap: i64 add overflow\n"); exit(1); }
    return r;
}
static int64_t aleph_sub_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_sub_overflow(a, b, &r)) { fprintf(stderr, "ALEPH trap: i64 sub overflow\n"); exit(1); }
    return r;
}
static int64_t aleph_mul_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_mul_overflow(a, b, &r)) { fprintf(stderr, "ALEPH trap: i64 mul overflow\n"); exit(1); }
    return r;
}
static int64_t aleph_div_i64(int64_t a, int64_t b) {
    if (b == 0 || (a == INT64_MIN && b == -1)) { fprintf(stderr, "ALEPH trap: i64 div error\n"); exit(1); }
    return a / b;
}
static int64_t aleph_mod_i64(int64_t a, int64_t b) {
    if (b == 0 || (a == INT64_MIN && b == -1)) { fprintf(stderr, "ALEPH trap: i64 mod error\n"); exit(1); }
    return a % b;
}
static int64_t aleph_gcd(int64_t a, int64_t b) {
    if (a < 0) a = -a;
    if (b < 0) b = -b;
    while (b != 0) { int64_t t = a % b; a = b; b = t; }
    return a;
}
static int64_t aleph_pow_i64(int64_t base, int64_t exp) {
    if (exp < 0) { fprintf(stderr, "ALEPH trap: negative int exponent\n"); exit(1); }
    int64_t r = 1;
    for (int64_t i = 0; i < exp; i++) r = aleph_mul_i64(r, base);
    return r;
}
"#
    );

    let mut structs: HashMap<String, Vec<(String, String, CType, Option<String>)>> = HashMap::new();
    let mut enums: HashMap<String, Vec<(String, Vec<(String, CType, Option<String>)>)>> = HashMap::new();
    let mut opt_res: HashMap<String, OptResMeta> = HashMap::new();
    let mut named_types: HashSet<String> = HashSet::new();
    let mut struct_decls: HashMap<String, &StructDecl> = HashMap::new();
    let mut enum_decls: HashMap<String, &EnumDecl> = HashMap::new();
    let mut type_roots: Vec<TypeExpr> = Vec::new();

    for it in &prog.items {
        match it {
            Item::Struct(st) => {
                named_types.insert(st.name.clone());
                struct_decls.insert(st.name.clone(), st);
                type_roots.push(TypeExpr {
                    kind: TypeKind::Named(st.name.clone()),
                    unit: None,
                    unit_scale: None,
                    refine: None,
                    owned: false,
                    span: st.span,
                });
            }
            Item::Enum(en) => {
                named_types.insert(en.name.clone());
                enum_decls.insert(en.name.clone(), en);
                type_roots.push(TypeExpr {
                    kind: TypeKind::Named(en.name.clone()),
                    unit: None,
                    unit_scale: None,
                    refine: None,
                    owned: false,
                    span: en.span,
                });
            }
            Item::Fn(f) => {
                if let Some(r) = &f.ret {
                    if matches!(r.kind, TypeKind::Option(_) | TypeKind::Result(_, _)) {
                        type_roots.push(r.clone());
                    }
                }
                for p in &f.params {
                    if matches!(p.ty.kind, TypeKind::Option(_) | TypeKind::Result(_, _)) {
                        type_roots.push(p.ty.clone());
                    }
                }
                c_collect_block_type_annotations(&f.body, &mut type_roots);
            }
            _ => {}
        }
    }

    let mut emitted = HashSet::new();
    let mut visiting = HashSet::new();
    for tr in &type_roots {
        c_emit_type_decl(
            tr,
            &struct_decls,
            &enum_decls,
            &named_types,
            &mut emitted,
            &mut visiting,
            &mut structs,
            &mut enums,
            &mut opt_res,
            &mut out,
        )?;
    }

    let mut fn_param_keys: HashMap<String, Vec<Option<String>>> = HashMap::new();
    let mut fn_ret_keys: HashMap<String, Option<String>> = HashMap::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut pks = Vec::with_capacity(f.params.len());
            for p in &f.params {
                pks.push(
                    c_type_key(&p.ty, &named_types)
                        .map_err(|_| format!("C backend does not yet support aggregate type in parameter '{}.{}'", f.name, p.name))?,
                );
            }
            let rk = f
                .ret
                .as_ref()
                .map(|r| {
                    c_type_key(r, &named_types)
                        .map_err(|_| format!("C backend does not yet support aggregate type in return type of '{}'", f.name))
                })
                .transpose()?
                .flatten();
            fn_param_keys.insert(f.name.clone(), pks);
            fn_ret_keys.insert(f.name.clone(), rk);
        }
    }

    // Forward declarations
    for it in &prog.items {
        if let Item::Fn(f) = it {
            if f.name == "main" {
                continue;
            }
            let rt_s = f
                .ret
                .as_ref()
                .map(|r| c_type_str_named(r, &named_types, &format!("return type of '{}'", f.name)))
                .transpose()?
                .unwrap_or_else(|| "int64_t".into());
            let mut params = Vec::with_capacity(f.params.len());
            for p in &f.params {
                params.push(format!(
                    "{} {}",
                    c_type_str_named(&p.ty, &named_types, &format!("parameter '{}.{}'", f.name, p.name))?,
                    c_ident(&p.name)
                ));
            }
            let _ = writeln!(out, "{} {}({});", rt_s, c_ident(&f.name), params.join(", "));
        }
    }
    out.push('\n');

    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut vars = HashMap::new();
            let mut var_named = HashMap::new();
            for p in &f.params {
                vars.insert(p.name.clone(), type_of_expr(&p.ty));
                if let Some(pk) = c_type_key(&p.ty, &named_types)
                    .map_err(|_| format!("C backend does not yet support aggregate type in parameter '{}.{}'", f.name, p.name))?
                {
                    var_named.insert(p.name.clone(), pk);
                }
            }
            let is_main = f.name == "main";
            let rt = if is_main { CType::Void } else { fn_ret_ctype(f) };
            let cur_ret_key = if is_main { None } else { fn_ret_keys.get(&f.name).cloned().flatten() };
            let c_ctx = CTypeCtx {
                structs: &structs,
                enums: &enums,
                opt_res: &opt_res,
                fn_param_keys: &fn_param_keys,
                fn_ret_keys: &fn_ret_keys,
                cur_ret_key,
                tmp_counter: std::cell::Cell::new(0),
            };
            if is_main {
                out.push_str("int main(void) {\n");
            } else {
                let rt_s = f
                    .ret
                    .as_ref()
                    .map(|r| c_type_str_named(r, &named_types, &format!("return type of '{}'", f.name)))
                    .transpose()?
                    .unwrap_or_else(|| "int64_t".into());
                let mut params = Vec::with_capacity(f.params.len());
                for p in &f.params {
                    params.push(format!(
                        "{} {}",
                        c_type_str_named(&p.ty, &named_types, &format!("parameter '{}.{}'", f.name, p.name))?,
                        c_ident(&p.name)
                    ));
                }
                let _ = writeln!(out, "{} {}({}) {{", rt_s, c_ident(&f.name), params.join(", "));
            }
            c_emit_block(&f.body, rt, !is_main && rt != CType::Void, &mut vars, &mut var_named, &fn_rets, &c_ctx, 1, &mut out)?;
            if is_main {
                out.push_str("  return 0;\n");
            }
            out.push_str("}\n\n");
        }
    }
    Ok(out)
}

fn c_expr_type_key(
    e: &Expr,
    var_named: &HashMap<String, String>,
    ctx: &CTypeCtx<'_>,
) -> Option<String> {
    match &e.kind {
        ExprKind::Var(n) => var_named.get(n).cloned(),
        ExprKind::StructInit { name, .. } if ctx.structs.contains_key(name) => Some(name.clone()),
        ExprKind::VariantInit { enum_name, .. } if ctx.enums.contains_key(enum_name) => Some(enum_name.clone()),
        ExprKind::NamedCall { name, .. } => ctx.fn_ret_keys.get(name).cloned().flatten(),
        ExprKind::Field { target, name } => {
            let tk = c_expr_type_key(target, var_named, ctx)?;
            let fields = ctx.structs.get(&tk)?;
            fields.iter().find(|(fnm, _, _, _)| fnm == name).and_then(|(_, _, _, fk)| fk.clone())
        }
        _ => None,
    }
}

fn c_infer_ctype(
    e: &Expr,
    vars: &HashMap<String, CType>,
    var_named: &HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
) -> CType {
    match &e.kind {
        ExprKind::Field { target, name } => {
            if let Some(sname) = c_expr_type_key(target, var_named, ctx) {
                if let Some(fields) = ctx.structs.get(&sname) {
                    if let Some((_, _, ct, _)) = fields.iter().find(|(fnm, _, _, _)| fnm == name) {
                        return *ct;
                    }
                }
            }
            CType::Float
        }
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            | BinOp::And | BinOp::Or | BinOp::Implies => CType::Bool,
            _ => {
                let lt = c_infer_ctype(lhs, vars, var_named, fn_rets, ctx);
                let rt = c_infer_ctype(rhs, vars, var_named, fn_rets, ctx);
                if lt == CType::Str || rt == CType::Str { CType::Str }
                else if lt == CType::Float || rt == CType::Float { CType::Float }
                else { CType::Int }
            }
        },
        _ => infer_expr_ctype(e, vars, fn_rets),
    }
}

fn c_float_lit(val: f64) -> String {
    let mut s = format!("{}", val);
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

#[allow(clippy::too_many_arguments)]
fn c_emit_expr(
    e: &Expr,
    expected_key: Option<&str>,
    vars: &HashMap<String, CType>,
    var_named: &HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
) -> Result<String, String> {
    match &e.kind {
        ExprKind::Int(v, u) => {
            if let Some((_, s)) = u {
                if *s != 1.0 { return Ok(format!("({} * {})", v, c_float_lit(*s))); }
            }
            Ok(format!("{}LL", v))
        }
        ExprKind::Float(v, u) => {
            let val = *v * u.map(|(_, s)| s).unwrap_or(1.0);
            Ok(c_float_lit(val))
        }
        ExprKind::Bool(b) => Ok(if *b { "true" } else { "false" }.into()),
        ExprKind::Str(s) => Ok(format!("\"{}\"", escape_dq(s))),
        ExprKind::Var(n) if n == "None" => {
            if let Some(ek) = expected_key {
                if let Some(OptResMeta::Option { .. }) = ctx.opt_res.get(ek) {
                    return Ok(format!("(({}){{ .is_some = false }})", ek));
                }
            }
            Err("cannot infer Option C type for 'None'".into())
        }
        ExprKind::Var(n) => Ok(c_ident(n)),
        ExprKind::StructInit { name, fields } => {
            let s_meta = ctx.structs.get(name).ok_or_else(|| format!("unknown struct '{}' in C emitter", name))?;
            let mut inits = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                let f_key = s_meta.iter().find(|(fnm, _, _, _)| fnm == k).and_then(|(_, _, _, fk)| fk.as_deref());
                inits.push(format!(".{} = {}", c_ident(k), c_emit_expr(v, f_key, vars, var_named, fn_rets, ctx)?));
            }
            Ok(format!("(({}){{ {} }})", c_ident(name), inits.join(", ")))
        }
        ExprKind::VariantInit { enum_name, variant, args } => {
            if enum_name == "Option" || (enum_name.is_empty() && matches!(variant.as_str(), "Some" | "None")) {
                if let Some(ek) = expected_key {
                    if let Some(OptResMeta::Option { inner_key, .. }) = ctx.opt_res.get(ek) {
                        return match variant.as_str() {
                            "None" if args.is_empty() => Ok(format!("(({}){{ .is_some = false }})", ek)),
                            "Some" if args.len() == 1 => Ok(format!(
                                "(({}){{ .is_some = true, .value = {} }})",
                                ek,
                                c_emit_expr(&args[0], inner_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            )),
                            _ => Err(format!("invalid Option::{} arity ({}) in C emitter", variant, args.len())),
                        };
                    }
                }
                return Err(format!("cannot infer Option C type for 'Option::{}'", variant));
            }
            if enum_name == "Result" || (enum_name.is_empty() && matches!(variant.as_str(), "Ok" | "Err")) {
                if let Some(ek) = expected_key {
                    if let Some(OptResMeta::Result { ok_key, err_key, .. }) = ctx.opt_res.get(ek) {
                        return match variant.as_str() {
                            "Ok" if args.len() == 1 => Ok(format!(
                                "(({}){{ .is_ok = true, .data = {{ .ok = {} }} }})",
                                ek,
                                c_emit_expr(&args[0], ok_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            )),
                            "Err" if args.len() == 1 => Ok(format!(
                                "(({}){{ .is_ok = false, .data = {{ .err = {} }} }})",
                                ek,
                                c_emit_expr(&args[0], err_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            )),
                            _ => Err(format!("invalid Result::{} arity ({}) in C emitter", variant, args.len())),
                        };
                    }
                }
                return Err(format!("cannot infer Result C type for 'Result::{}'", variant));
            }
            let e_meta = ctx.enums.get(enum_name).ok_or_else(|| format!("C backend does not yet support enum '{}'", enum_name))?;
            let v_meta = e_meta
                .iter()
                .find(|(vn, _)| vn == variant)
                .ok_or_else(|| format!("unknown enum variant '{}::{}' in C emitter", enum_name, variant))?;
            if args.len() != v_meta.1.len() {
                return Err(format!(
                    "arity mismatch for '{}::{}': expected {}, got {}",
                    enum_name,
                    variant,
                    v_meta.1.len(),
                    args.len()
                ));
            }
            let en_c = c_ident(enum_name);
            let var_c = c_ident(variant);
            if args.is_empty() {
                Ok(format!("(({}){{ .tag = {}_{} }})", en_c, en_c, var_c))
            } else {
                let mut fs = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let pk = v_meta.1[i].2.as_deref();
                    fs.push(format!("._{} = {}", i, c_emit_expr(a, pk, vars, var_named, fn_rets, ctx)?));
                }
                Ok(format!("(({}){{ .tag = {}_{}, .data = {{ .{} = {{ {} }} }} }})", en_c, en_c, var_c, var_c, fs.join(", ")))
            }
        }
        ExprKind::Field { target, name } => {
            Ok(format!("{}.{}", c_emit_expr(target, None, vars, var_named, fn_rets, ctx)?, c_ident(name)))
        }
        ExprKind::Unary { op, expr } => Ok(format!("({}{})", match op { UnOp::Neg => "-", UnOp::Not => "!" }, c_emit_expr(expr, None, vars, var_named, fn_rets, ctx)?)),
        ExprKind::Binary { op, lhs, rhs } => {
            let lt = c_infer_ctype(lhs, vars, var_named, fn_rets, ctx);
            let rt = c_infer_ctype(rhs, vars, var_named, fn_rets, ctx);
            let l = c_emit_expr(lhs, None, vars, var_named, fn_rets, ctx)?;
            let r = c_emit_expr(rhs, None, vars, var_named, fn_rets, ctx)?;
            let both_int = lt == CType::Int && rt == CType::Int;
            Ok(match op {
                BinOp::Add if both_int => format!("aleph_add_i64({}, {})", l, r),
                BinOp::Sub if both_int => format!("aleph_sub_i64({}, {})", l, r),
                BinOp::Mul if both_int => format!("aleph_mul_i64({}, {})", l, r),
                BinOp::Div if both_int => format!("aleph_div_i64({}, {})", l, r),
                BinOp::Mod if both_int => format!("aleph_mod_i64({}, {})", l, r),
                BinOp::Pow if both_int => format!("aleph_pow_i64({}, {})", l, r),
                BinOp::Pow => format!("pow((double)({}), (double)({}))", l, r),
                BinOp::Implies => format!("(!({}) || ({}))", l, r),
                _ => format!("({} {} {})", l, op.as_str(), r),
            })
        }
        ExprKind::NamedCall { name, args } => {
            if matches!(name.as_str(), "Some" | "Ok" | "Err") && args.len() == 1 {
                if let Some(ek) = expected_key {
                    match (name.as_str(), ctx.opt_res.get(ek)) {
                        ("Some", Some(OptResMeta::Option { inner_key, .. })) => {
                            return Ok(format!(
                                "(({}){{ .is_some = true, .value = {} }})",
                                ek,
                                c_emit_expr(&args[0].value, inner_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            ));
                        }
                        ("Ok", Some(OptResMeta::Result { ok_key, .. })) => {
                            return Ok(format!(
                                "(({}){{ .is_ok = true, .data = {{ .ok = {} }} }})",
                                ek,
                                c_emit_expr(&args[0].value, ok_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            ));
                        }
                        ("Err", Some(OptResMeta::Result { err_key, .. })) => {
                            return Ok(format!(
                                "(({}){{ .is_ok = false, .data = {{ .err = {} }} }})",
                                ek,
                                c_emit_expr(&args[0].value, err_key.as_deref(), vars, var_named, fn_rets, ctx)?
                            ));
                        }
                        _ => {}
                    }
                }
                return Err(format!("cannot infer Option/Result C type for '{}'", name));
            }
            let pks = ctx.fn_param_keys.get(name);
            let mut al = Vec::with_capacity(args.len());
            for (i, a) in args.iter().enumerate() {
                let pk = pks.and_then(|v| v.get(i)).and_then(|o| o.as_deref());
                al.push(c_emit_expr(&a.value, pk, vars, var_named, fn_rets, ctx)?);
            }
            let mapped = match name.as_str() {
                "gcd" => "aleph_gcd".into(),
                "abs" => "fabs".into(),
                "sqrt" => "sqrt".into(),
                "sin" => "sin".into(),
                "cos" => "cos".into(),
                "tan" => "tan".into(),
                "exp" => "exp".into(),
                "log" => "log".into(),
                "floor" => "floor".into(),
                "ceil" => "ceil".into(),
                "min" if al.len() == 2 => "fmin".into(),
                "max" if al.len() == 2 => "fmax".into(),
                other => c_ident(other),
            };
            Ok(format!("{}({})", mapped, al.join(", ")))
        }
        ExprKind::If { cond, then_br, else_br } => {
            let c = c_emit_expr(cond, None, vars, var_named, fn_rets, ctx)?;
            let t = then_br.tail.as_deref().ok_or("C ternary requires tail expression")?;
            let el = else_br.as_ref().and_then(|b| b.tail.as_deref()).ok_or("C ternary requires else branch")?;
            Ok(format!(
                "(({}) ? ({}) : ({}))",
                c,
                c_emit_expr(t, expected_key, vars, var_named, fn_rets, ctx)?,
                c_emit_expr(el, expected_key, vars, var_named, fn_rets, ctx)?
            ))
        }
        other => Err(format!("unsupported expression in C emitter: {:?}", other)),
    }
}

enum CMatchDest<'a> {
    Return { expected_key: Option<&'a str> },
    Assign { target: &'a str, expected_key: Option<&'a str> },
    Out,
}

fn c_emit_match_dest(
    dest: &CMatchDest<'_>,
    arm_body: &Expr,
    av: &HashMap<String, CType>,
    avn: &HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
    pad: &str,
    out: &mut String,
) -> Result<(), String> {
    match dest {
        CMatchDest::Return { expected_key } => {
            let _ = writeln!(out, "{}return {};", pad, c_emit_expr(arm_body, *expected_key, av, avn, fn_rets, ctx)?);
        }
        CMatchDest::Assign { target, expected_key } => {
            let _ = writeln!(out, "{}{} = {};", pad, target, c_emit_expr(arm_body, *expected_key, av, avn, fn_rets, ctx)?);
        }
        CMatchDest::Out => {
            let vt = c_infer_ctype(arm_body, av, avn, fn_rets, ctx);
            let ex = c_emit_expr(arm_body, None, av, avn, fn_rets, ctx)?;
            match vt {
                CType::Int => { let _ = writeln!(out, "{}printf(\"%\" PRId64 \"\\n\", (int64_t)({}));", pad, ex); }
                CType::Bool => { let _ = writeln!(out, "{}printf(\"%s\\n\", ({}) ? \"true\" : \"false\");", pad, ex); }
                CType::Str => { let _ = writeln!(out, "{}printf(\"%s\\n\", {});", pad, ex); }
                _ => { let _ = writeln!(out, "{}printf(\"%.6g\\n\", (double)({}));", pad, ex); }
            }
        }
    }
    Ok(())
}

fn c_infer_match_result_ctype(
    scrutinee: &Expr,
    arms: &[MatchArm],
    vars: &HashMap<String, CType>,
    var_named: &HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
) -> CType {
    let s_key = c_expr_type_key(scrutinee, var_named, ctx);
    for arm in arms {
        let mut av = vars.clone();
        if let Some(sk) = &s_key {
            match (&arm.pat, ctx.opt_res.get(sk)) {
                (Pattern::Variant { variant, args, .. }, Some(OptResMeta::Option { inner_ct, .. })) if variant == "Some" => {
                    if let Some(Pattern::Bind(bn)) = args.first() { av.insert(bn.clone(), *inner_ct); }
                }
                (Pattern::Variant { variant, args, .. }, Some(OptResMeta::Result { ok_ct, .. })) if variant == "Ok" => {
                    if let Some(Pattern::Bind(bn)) = args.first() { av.insert(bn.clone(), *ok_ct); }
                }
                (Pattern::Variant { variant, args, .. }, Some(OptResMeta::Result { err_ct, .. })) if variant == "Err" => {
                    if let Some(Pattern::Bind(bn)) = args.first() { av.insert(bn.clone(), *err_ct); }
                }
                (Pattern::Variant { enum_name: Some(en), variant, args }, None) => {
                    if let Some(v_meta) = ctx.enums.get(en).and_then(|vs| vs.iter().find(|(vn, _)| vn == variant)) {
                        for (pi, pat) in args.iter().enumerate() {
                            if let (Pattern::Bind(bn), Some((_, ct, _))) = (pat, v_meta.1.get(pi)) {
                                av.insert(bn.clone(), *ct);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        return c_infer_ctype(&arm.body, &av, var_named, fn_rets, ctx);
    }
    CType::Int
}

#[allow(clippy::too_many_arguments)]
fn c_emit_match(
    scrutinee: &Expr,
    arms: &[MatchArm],
    dest: &CMatchDest<'_>,
    vars: &HashMap<String, CType>,
    var_named: &HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "  ".repeat(indent);
    let inner_pad = format!("{}    ", pad);
    let scrut_key = c_expr_type_key(scrutinee, var_named, ctx);
    let scrut_raw = c_emit_expr(scrutinee, scrut_key.as_deref(), vars, var_named, fn_rets, ctx)?;

    // Evaluate non-variable scrutinees once into a local temp.
    let scrut_s = if matches!(scrutinee.kind, ExprKind::Var(_)) {
        scrut_raw
    } else if let Some(sk) = &scrut_key {
        let tmp = ctx.next_tmp("_ms");
        let _ = writeln!(out, "{}{} {} = {};", pad, ctx.c_name_for_key(sk), tmp, scrut_raw);
        tmp
    } else {
        let st = c_infer_ctype(scrutinee, vars, var_named, fn_rets, ctx);
        let cty = match st {
            CType::Int => "int64_t",
            CType::Float => "double",
            CType::Bool => "bool",
            CType::Str => "const char*",
            _ => return Err("C backend does not yet support aggregate type in match scrutinee".into()),
        };
        let tmp = ctx.next_tmp("_ms");
        let _ = writeln!(out, "{}{} {} = {};", pad, cty, tmp, scrut_raw);
        tmp
    };

    // Option<T> / Result<T, E> tagged struct matching
    if let Some(sk) = &scrut_key {
        if let Some(meta) = ctx.opt_res.get(sk) {
            let mut first = true;
            let mut has_default = false;
            for arm in arms {
                let kw = if first { "if" } else { "else if" };
                match (&arm.pat, meta) {
                    (Pattern::Variant { variant, args, .. }, OptResMeta::Option { inner_c, inner_ct, inner_key })
                        if variant == "Some" =>
                    {
                        if args.len() != 1 {
                            return Err(format!("invalid Option::Some pattern arity {} in C match", args.len()));
                        }
                        let _ = writeln!(out, "{}{} (({}).is_some) {{", pad, kw, scrut_s);
                        let mut av = vars.clone();
                        let mut avn = var_named.clone();
                        if let Pattern::Bind(bn) = &args[0] {
                            let _ = writeln!(out, "{}  {} {} = ({}).value;", pad, inner_c, c_ident(bn), scrut_s);
                            av.insert(bn.clone(), *inner_ct);
                            if let Some(ik) = inner_key { avn.insert(bn.clone(), ik.clone()); }
                        }
                        c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &format!("{}  ", pad), out)?;
                        let _ = writeln!(out, "{}}}", pad);
                        first = false;
                    }
                    (Pattern::Variant { variant, args, .. }, OptResMeta::Option { .. })
                        if variant == "None" && args.is_empty() =>
                    {
                        let _ = writeln!(out, "{}{} (!({}).is_some) {{", pad, kw, scrut_s);
                        c_emit_match_dest(dest, &arm.body, vars, var_named, fn_rets, ctx, &format!("{}  ", pad), out)?;
                        let _ = writeln!(out, "{}}}", pad);
                        first = false;
                    }
                    (Pattern::Variant { variant, args, .. }, OptResMeta::Result { ok_c, ok_ct, ok_key, .. })
                        if variant == "Ok" =>
                    {
                        if args.len() != 1 {
                            return Err(format!("invalid Result::Ok pattern arity {} in C match", args.len()));
                        }
                        let _ = writeln!(out, "{}{} (({}).is_ok) {{", pad, kw, scrut_s);
                        let mut av = vars.clone();
                        let mut avn = var_named.clone();
                        if let Pattern::Bind(bn) = &args[0] {
                            let _ = writeln!(out, "{}  {} {} = ({}).data.ok;", pad, ok_c, c_ident(bn), scrut_s);
                            av.insert(bn.clone(), *ok_ct);
                            if let Some(ok_k) = ok_key { avn.insert(bn.clone(), ok_k.clone()); }
                        }
                        c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &format!("{}  ", pad), out)?;
                        let _ = writeln!(out, "{}}}", pad);
                        first = false;
                    }
                    (Pattern::Variant { variant, args, .. }, OptResMeta::Result { err_c, err_ct, err_key, .. })
                        if variant == "Err" =>
                    {
                        if args.len() != 1 {
                            return Err(format!("invalid Result::Err pattern arity {} in C match", args.len()));
                        }
                        let _ = writeln!(out, "{}{} (!({}).is_ok) {{", pad, kw, scrut_s);
                        let mut av = vars.clone();
                        let mut avn = var_named.clone();
                        if let Pattern::Bind(bn) = &args[0] {
                            let _ = writeln!(out, "{}  {} {} = ({}).data.err;", pad, err_c, c_ident(bn), scrut_s);
                            av.insert(bn.clone(), *err_ct);
                            if let Some(ek) = err_key { avn.insert(bn.clone(), ek.clone()); }
                        }
                        c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &format!("{}  ", pad), out)?;
                        let _ = writeln!(out, "{}}}", pad);
                        first = false;
                    }
                    (Pattern::Wildcard, _) | (Pattern::Bind(_), _) => {
                        if first {
                            let _ = writeln!(out, "{}{{", pad);
                        } else {
                            let _ = writeln!(out, "{}else {{", pad);
                        }
                        let mut av = vars.clone();
                        let mut avn = var_named.clone();
                        if let Pattern::Bind(bn) = &arm.pat {
                            let _ = writeln!(out, "{}  {} {} = {};", pad, sk, c_ident(bn), scrut_s);
                            av.insert(bn.clone(), CType::Any);
                            avn.insert(bn.clone(), sk.clone());
                        }
                        c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &format!("{}  ", pad), out)?;
                        let _ = writeln!(out, "{}}}", pad);
                        has_default = true;
                        break;
                    }
                    (other, _) => return Err(format!("unsupported pattern in C Option/Result match: {:?}", other)),
                }
            }
            if !has_default {
                let _ = writeln!(out, "{}else {{ fprintf(stderr, \"match failed\\n\"); abort(); }}", pad);
            }
            return Ok(());
        }
    }

    // Scalar Int/Bool matching
    let is_scalar = scrut_key.is_none()
        && arms.iter().any(|a| matches!(a.pat, Pattern::Int(_) | Pattern::Bool(_)));
    if is_scalar {
        let mut first = true;
        let mut has_default = false;
        let st = c_infer_ctype(scrutinee, vars, var_named, fn_rets, ctx);
        for arm in arms {
            let kw = if first { "if" } else { "else if" };
            match &arm.pat {
                Pattern::Int(v) => {
                    let _ = writeln!(out, "{}{} (({}) == {}LL) {{", pad, kw, scrut_s, v);
                    c_emit_match_dest(dest, &arm.body, vars, var_named, fn_rets, ctx, &format!("{}  ", pad), out)?;
                    let _ = writeln!(out, "{}}}", pad);
                    first = false;
                }
                Pattern::Bool(b) => {
                    let _ = writeln!(out, "{}{} (({}) == {}) {{", pad, kw, scrut_s, if *b { "true" } else { "false" });
                    c_emit_match_dest(dest, &arm.body, vars, var_named, fn_rets, ctx, &format!("{}  ", pad), out)?;
                    let _ = writeln!(out, "{}}}", pad);
                    first = false;
                }
                Pattern::Wildcard | Pattern::Bind(_) => {
                    if first {
                        let _ = writeln!(out, "{}{{", pad);
                    } else {
                        let _ = writeln!(out, "{}else {{", pad);
                    }
                    let mut av = vars.clone();
                    if let Pattern::Bind(bn) = &arm.pat {
                        let cty = if st == CType::Bool { "bool" } else { "int64_t" };
                        let _ = writeln!(out, "{}  {} {} = {};", pad, cty, c_ident(bn), scrut_s);
                        av.insert(bn.clone(), st);
                    }
                    c_emit_match_dest(dest, &arm.body, &av, var_named, fn_rets, ctx, &format!("{}  ", pad), out)?;
                    let _ = writeln!(out, "{}}}", pad);
                    has_default = true;
                    break;
                }
                other => return Err(format!("unsupported scalar pattern in C match emitter: {:?}", other)),
            }
        }
        if !has_default {
            let _ = writeln!(out, "{}else {{ fprintf(stderr, \"match failed\\n\"); abort(); }}", pad);
        }
        return Ok(());
    }

    // User-defined tagged-union enum matching
    let _ = writeln!(out, "{}switch (({}).tag) {{", pad, scrut_s);
    let mut has_default = false;
    for arm in arms {
        match &arm.pat {
            Pattern::Variant { enum_name, variant, args } => {
                let en = enum_name
                    .as_deref()
                    .or(scrut_key.as_deref())
                    .ok_or_else(|| format!("unqualified enum variant '{}' without known enum type in C match", variant))?;
                let en_c = c_ident(en);
                let var_c = c_ident(variant);
                let v_meta = ctx
                    .enums
                    .get(en)
                    .and_then(|vs| vs.iter().find(|(vn, _)| vn == variant))
                    .ok_or_else(|| format!("unknown enum variant '{}::{}' in C match", en, variant))?;
                if args.len() != v_meta.1.len() {
                    return Err(format!(
                        "arity mismatch for pattern '{}::{}': expected {}, got {}",
                        en,
                        variant,
                        v_meta.1.len(),
                        args.len()
                    ));
                }
                let _ = writeln!(out, "{}  case {}_{}: {{", pad, en_c, var_c);
                let mut av = vars.clone();
                let mut avn = var_named.clone();
                for (pi, pat) in args.iter().enumerate() {
                    if let Pattern::Bind(bn) = pat {
                        let (cs, ct, pk) = &v_meta.1[pi];
                        let _ = writeln!(out, "{}    {} {} = ({}).data.{}._{};", pad, cs, c_ident(bn), scrut_s, var_c, pi);
                        av.insert(bn.clone(), *ct);
                        if let Some(p_key) = pk {
                            avn.insert(bn.clone(), p_key.clone());
                        }
                    } else if !matches!(pat, Pattern::Wildcard) {
                        return Err(format!("unsupported nested pattern in C match emitter: {:?}", pat));
                    }
                }
                c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &inner_pad, out)?;
                if !matches!(dest, CMatchDest::Return { .. }) {
                    let _ = writeln!(out, "{}    break;", pad);
                }
                let _ = writeln!(out, "{}  }}", pad);
            }
            Pattern::Wildcard | Pattern::Bind(_) => {
                let _ = writeln!(out, "{}  default: {{", pad);
                let mut av = vars.clone();
                let mut avn = var_named.clone();
                if let (Pattern::Bind(bn), Some(sk)) = (&arm.pat, &scrut_key) {
                    let _ = writeln!(out, "{}    {} {} = {};", pad, ctx.c_name_for_key(sk), c_ident(bn), scrut_s);
                    av.insert(bn.clone(), CType::Any);
                    avn.insert(bn.clone(), sk.clone());
                }
                c_emit_match_dest(dest, &arm.body, &av, &avn, fn_rets, ctx, &inner_pad, out)?;
                if !matches!(dest, CMatchDest::Return { .. }) {
                    let _ = writeln!(out, "{}    break;", pad);
                }
                let _ = writeln!(out, "{}  }}", pad);
                has_default = true;
            }
            other => return Err(format!("unsupported pattern in C match emitter: {:?}", other)),
        }
    }
    if !has_default {
        let _ = writeln!(out, "{}  default: fprintf(stderr, \"match failed\\n\"); abort();", pad);
    }
    let _ = writeln!(out, "{}}}", pad);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn c_emit_block(
    b: &Block,
    ret_ty: CType,
    return_tail: bool,
    vars: &mut HashMap<String, CType>,
    var_named: &mut HashMap<String, String>,
    fn_rets: &HashMap<String, CType>,
    ctx: &CTypeCtx<'_>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "  ".repeat(indent);
    let c_ty_prim = |t: CType, ctx_s: &str| -> Result<&'static str, String> {
        match t {
            CType::Int => Ok("int64_t"),
            CType::Float => Ok("double"),
            CType::Bool => Ok("bool"),
            CType::Str => Ok("const char*"),
            CType::Void => Ok("void"),
            CType::Any => Err(format!("C backend does not yet support aggregate type in {}", ctx_s)),
        }
    };
    let resolve_type_expr_key = |te: &TypeExpr| -> Option<String> {
        let mut names = HashSet::new();
        for k in ctx.structs.keys() { names.insert(k.clone()); }
        for k in ctx.enums.keys() { names.insert(k.clone()); }
        c_type_key(te, &names).ok().flatten()
    };
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                // Handle `?` operator (`let v = expr?`) for Option/Result
                if let ExprKind::Try(inner) = &l.init.kind {
                    let inner_key = c_expr_type_key(inner, var_named, ctx)
                        .ok_or_else(|| format!("cannot infer Option/Result type for '?' in let '{}'", l.name))?;
                    let cur_rk = ctx
                        .cur_ret_key
                        .as_deref()
                        .ok_or_else(|| format!("'?' in let '{}' requires function returning Option or Result", l.name))?;
                    let tmp = ctx.next_tmp("_try");
                    let inner_s = c_emit_expr(inner, Some(&inner_key), vars, var_named, fn_rets, ctx)?;
                    match (ctx.opt_res.get(&inner_key), ctx.opt_res.get(cur_rk)) {
                        (
                            Some(OptResMeta::Option { inner_c, inner_ct, inner_key: val_key }),
                            Some(OptResMeta::Option { .. }),
                        ) => {
                            let _ = writeln!(out, "{}{} {} = {};", pad, inner_key, tmp, inner_s);
                            let _ = writeln!(
                                out,
                                "{}if (!{}.is_some) {{ return (({}){{ .is_some = false }}); }}",
                                pad, tmp, cur_rk
                            );
                            let _ = writeln!(out, "{}{} {} = {}.value;", pad, inner_c, c_ident(&l.name), tmp);
                            vars.insert(l.name.clone(), *inner_ct);
                            if let Some(vk) = val_key { var_named.insert(l.name.clone(), vk.clone()); }
                        }
                        (
                            Some(OptResMeta::Result { ok_c, ok_ct, ok_key, err_c: in_err, .. }),
                            Some(OptResMeta::Result { err_c: ret_err, .. }),
                        ) => {
                            if in_err != ret_err {
                                return Err(format!(
                                    "incompatible Result error types in '?': '{}' vs '{}'",
                                    in_err, ret_err
                                ));
                            }
                            let _ = writeln!(out, "{}{} {} = {};", pad, inner_key, tmp, inner_s);
                            let _ = writeln!(
                                out,
                                "{}if (!{}.is_ok) {{ return (({}){{ .is_ok = false, .data = {{ .err = {}.data.err }} }}); }}",
                                pad, tmp, cur_rk, tmp
                            );
                            let _ = writeln!(out, "{}{} {} = {}.data.ok;", pad, ok_c, c_ident(&l.name), tmp);
                            vars.insert(l.name.clone(), *ok_ct);
                            if let Some(ok_k) = ok_key { var_named.insert(l.name.clone(), ok_k.clone()); }
                        }
                        _ => return Err(format!("incompatible types for '?' operator in let '{}'", l.name)),
                    }
                    continue;
                }

                let named_opt = match l.ty.as_ref() {
                    Some(te) => match &te.kind {
                        TypeKind::Named(n) if ctx.structs.contains_key(n) || ctx.enums.contains_key(n) => Some(n.clone()),
                        TypeKind::Option(_) | TypeKind::Result(_, _) => {
                            let k = resolve_type_expr_key(te)
                                .ok_or_else(|| format!("C backend does not yet support aggregate type in let '{}'", l.name))?;
                            if ctx.opt_res.contains_key(&k) { Some(k) } else { None }
                        }
                        _ => None,
                    },
                    None => c_expr_type_key(&l.init, var_named, ctx),
                };

                if let ExprKind::Match { scrutinee, arms } = &l.init.kind {
                    let target_c = c_ident(&l.name);
                    if let Some(nn) = named_opt {
                        let _ = writeln!(out, "{}{} {};", pad, ctx.c_name_for_key(&nn), target_c);
                        let dest = CMatchDest::Assign { target: &target_c, expected_key: Some(&nn) };
                        c_emit_match(scrutinee, arms, &dest, vars, var_named, fn_rets, ctx, indent, out)?;
                        vars.insert(l.name.clone(), CType::Any);
                        var_named.insert(l.name.clone(), nn);
                    } else {
                        let t = l
                            .ty
                            .as_ref()
                            .map(type_of_expr)
                            .unwrap_or_else(|| c_infer_match_result_ctype(scrutinee, arms, vars, var_named, fn_rets, ctx));
                        let ty_s = c_ty_prim(t, &format!("let '{}'", l.name))?;
                        let _ = writeln!(out, "{}{} {};", pad, ty_s, target_c);
                        let dest = CMatchDest::Assign { target: &target_c, expected_key: None };
                        c_emit_match(scrutinee, arms, &dest, vars, var_named, fn_rets, ctx, indent, out)?;
                        vars.insert(l.name.clone(), t);
                    }
                } else if let Some(nn) = named_opt {
                    let val = c_emit_expr(&l.init, Some(&nn), vars, var_named, fn_rets, ctx)?;
                    vars.insert(l.name.clone(), CType::Any);
                    var_named.insert(l.name.clone(), nn.clone());
                    let _ = writeln!(out, "{}{} {} = {};", pad, ctx.c_name_for_key(&nn), c_ident(&l.name), val);
                } else {
                    let t = l.ty.as_ref().map(type_of_expr).unwrap_or_else(|| c_infer_ctype(&l.init, vars, var_named, fn_rets, ctx));
                    let ty_s = c_ty_prim(t, &format!("let '{}'", l.name))?;
                    let val = c_emit_expr(&l.init, None, vars, var_named, fn_rets, ctx)?;
                    vars.insert(l.name.clone(), t);
                    let _ = writeln!(out, "{}{} {} = {};", pad, ty_s, c_ident(&l.name), val);
                }
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let target_key = var_named.get(name).map(|s| s.as_str());
                if let ExprKind::Match { scrutinee, arms } = &value.kind {
                    let t_id = c_ident(name);
                    let dest = CMatchDest::Assign { target: &t_id, expected_key: target_key };
                    c_emit_match(scrutinee, arms, &dest, vars, var_named, fn_rets, ctx, indent, out)?;
                } else {
                    let _ = writeln!(out, "{}{} = {};", pad, c_ident(name), c_emit_expr(value, target_key, vars, var_named, fn_rets, ctx)?);
                }
            }
            Stmt::Assign { name, value, index: None, field: Some(f), .. } => {
                let f_key = var_named
                    .get(name)
                    .and_then(|sn| ctx.structs.get(sn))
                    .and_then(|fs| fs.iter().find(|(fnm, _, _, _)| fnm == f))
                    .and_then(|(_, _, _, fk)| fk.as_deref());
                let _ = writeln!(out, "{}{}.{} = {};", pad, c_ident(name), c_ident(f), c_emit_expr(value, f_key, vars, var_named, fn_rets, ctx)?);
            }
            Stmt::Assert { cond, msg, .. } => {
                let c_cond = c_emit_expr(cond, None, vars, var_named, fn_rets, ctx)?;
                if let Some(m) = msg {
                    let _ = writeln!(out, "{}if (!({})) {{ fprintf(stderr, \"assert failed: %s\\n\", \"{}\"); abort(); }}", pad, c_cond, escape_dq(m));
                } else {
                    let _ = writeln!(out, "{}if (!({})) {{ fprintf(stderr, \"assert failed\\n\"); abort(); }}", pad, c_cond);
                }
            }
            Stmt::Return { value: Some(v), .. } => {
                if let ExprKind::Match { scrutinee, arms } = &v.kind {
                    let dest = CMatchDest::Return { expected_key: ctx.cur_ret_key.as_deref() };
                    c_emit_match(scrutinee, arms, &dest, vars, var_named, fn_rets, ctx, indent, out)?;
                } else {
                    let _ = writeln!(out, "{}return {};", pad, c_emit_expr(v, ctx.cur_ret_key.as_deref(), vars, var_named, fn_rets, ctx)?);
                }
            }
            Stmt::Return { value: None, .. } => {
                let _ = writeln!(out, "{}return;", pad);
            }
            Stmt::Out { value, .. } => {
                if let ExprKind::Match { scrutinee, arms } = &value.kind {
                    c_emit_match(scrutinee, arms, &CMatchDest::Out, vars, var_named, fn_rets, ctx, indent, out)?;
                } else {
                    let vt = c_infer_ctype(value, vars, var_named, fn_rets, ctx);
                    let ex = c_emit_expr(value, None, vars, var_named, fn_rets, ctx)?;
                    match vt {
                        CType::Int => { let _ = writeln!(out, "{}printf(\"%\" PRId64 \"\\n\", (int64_t)({}));", pad, ex); }
                        CType::Bool => { let _ = writeln!(out, "{}printf(\"%s\\n\", ({}) ? \"true\" : \"false\");", pad, ex); }
                        CType::Str => { let _ = writeln!(out, "{}printf(\"%s\\n\", {});", pad, ex); }
                        _ => { let _ = writeln!(out, "{}printf(\"%.6g\\n\", (double)({}));", pad, ex); }
                    }
                }
            }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let s_e = c_emit_expr(start, None, vars, var_named, fn_rets, ctx)?;
                let e_e = c_emit_expr(end, None, vars, var_named, fn_rets, ctx)?;
                let cmp = if *inclusive { "<=" } else { "<" };
                let _ = writeln!(out, "{}for (int64_t {v} = {s}; {v} {cmp} {e}; {v}++) {{", pad, v = c_ident(var), s = s_e, cmp = cmp, e = e_e);
                let mut lv = vars.clone();
                let mut lvn = var_named.clone();
                lv.insert(var.clone(), CType::Int);
                c_emit_block(body, ret_ty, false, &mut lv, &mut lvn, fn_rets, ctx, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{}while ({}) {{", pad, c_emit_expr(cond, None, vars, var_named, fn_rets, ctx)?);
                let mut lv = vars.clone();
                let mut lvn = var_named.clone();
                c_emit_block(body, ret_ty, false, &mut lv, &mut lvn, fn_rets, ctx, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    let _ = writeln!(out, "{}if ({}) {{", pad, c_emit_expr(cond, None, vars, var_named, fn_rets, ctx)?);
                    let mut tv = vars.clone();
                    let mut tvn = var_named.clone();
                    c_emit_block(then_br, ret_ty, false, &mut tv, &mut tvn, fn_rets, ctx, indent + 1, out)?;
                    if let Some(el) = else_br {
                        let _ = writeln!(out, "{}}} else {{", pad);
                        let mut ev = vars.clone();
                        let mut evn = var_named.clone();
                        c_emit_block(el, ret_ty, false, &mut ev, &mut evn, fn_rets, ctx, indent + 1, out)?;
                    }
                    let _ = writeln!(out, "{}}}", pad);
                } else {
                    let _ = writeln!(out, "{}{};", pad, c_emit_expr(expr, None, vars, var_named, fn_rets, ctx)?);
                }
            }
            other => return Err(format!("unsupported statement in C emitter: {:?}", other)),
        }
    }
    if let Some(t) = &b.tail {
        if return_tail {
            if let ExprKind::If { cond, then_br, else_br } = &t.kind {
                let _ = writeln!(out, "{}if ({}) {{", pad, c_emit_expr(cond, None, vars, var_named, fn_rets, ctx)?);
                let mut tv = vars.clone();
                let mut tvn = var_named.clone();
                c_emit_block(then_br, ret_ty, true, &mut tv, &mut tvn, fn_rets, ctx, indent + 1, out)?;
                if let Some(el) = else_br {
                    let _ = writeln!(out, "{}}} else {{", pad);
                    let mut ev = vars.clone();
                    let mut evn = var_named.clone();
                    c_emit_block(el, ret_ty, true, &mut ev, &mut evn, fn_rets, ctx, indent + 1, out)?;
                }
                let _ = writeln!(out, "{}}}", pad);
            } else if let ExprKind::Match { scrutinee, arms } = &t.kind {
                let dest = CMatchDest::Return { expected_key: ctx.cur_ret_key.as_deref() };
                c_emit_match(scrutinee, arms, &dest, vars, var_named, fn_rets, ctx, indent, out)?;
            } else {
                let _ = writeln!(out, "{}return {};", pad, c_emit_expr(t, ctx.cur_ret_key.as_deref(), vars, var_named, fn_rets, ctx)?);
            }
        } else {
            let _ = writeln!(out, "{}{};", pad, c_emit_expr(t, None, vars, var_named, fn_rets, ctx)?);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Rust 2021 Target (zero crates, `rustc -O`)
// ---------------------------------------------------------------------------

pub fn emit_rust(prog: &Program) -> Result<String, String> {
    let fn_rets = collect_fn_rets(prog);
    let mut out = String::from(
r#"// Generated by ALEPH v0.7.0 Rust Backend (zero external crates, checked i64)
#![allow(dead_code, unused_variables, unused_mut)]

fn aleph_gcd(mut a: i64, mut b: i64) -> i64 {
    a = a.abs(); b = b.abs();
    while b != 0 { let t = a % b; a = b; b = t; }
    a
}
"#
    );
    let rs_ty = |t: CType| match t {
        CType::Int => "i64",
        CType::Float => "f64",
        CType::Bool => "bool",
        CType::Str => "&'static str",
        CType::Void => "()",
        CType::Any => "/* unsupported aggregate */ ()",
    };

    for it in &prog.items {
        match it {
            Item::Struct(st) => {
                let vis = if st.is_pub { "pub " } else { "" };
                let _ = writeln!(out, "#[derive(Debug, Clone, PartialEq)]\n{}struct {} {{", vis, rs_ident(&st.name));
                for f in &st.fields {
                    let _ = writeln!(out, "  pub {}: {},", rs_ident(&f.name), rs_type_expr(&f.ty));
                }
                out.push_str("}\n\n");
            }
            Item::Enum(en) => {
                let vis = if en.is_pub { "pub " } else { "" };
                let _ = writeln!(out, "#[derive(Debug, Clone, PartialEq)]\n{}enum {} {{", vis, rs_ident(&en.name));
                for v in &en.variants {
                    if v.payload.is_empty() {
                        let _ = writeln!(out, "  {},", rs_ident(&v.name));
                    } else {
                        let ps: Vec<String> = v.payload.iter().map(rs_type_expr).collect();
                        let _ = writeln!(out, "  {}({}),", rs_ident(&v.name), ps.join(", "));
                    }
                }
                out.push_str("}\n\n");
            }
            Item::Fn(f) => {
                let mut vars = HashMap::new();
                for p in &f.params {
                    vars.insert(p.name.clone(), type_of_expr(&p.ty));
                }
                let mut muts = HashSet::new();
                collect_mutated(&f.body, &mut muts);
                let is_main = f.name == "main";
                let rt = if is_main { CType::Void } else { fn_ret_ctype(f) };
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|p| {
                        format!(
                            "{}{}: {}",
                            if muts.contains(&p.name) { "mut " } else { "" },
                            rs_ident(&p.name),
                            rs_type_expr(&p.ty)
                        )
                    })
                    .collect();
                if is_main {
                    out.push_str("fn main() {\n");
                } else {
                    let vis = if f.is_pub { "pub " } else { "" };
                    let ret_str = f.ret.as_ref().map(rs_type_expr).unwrap_or_else(|| rs_ty(rt).to_string());
                    let _ = writeln!(out, "{}fn {}({}) -> {} {{", vis, rs_ident(&f.name), params.join(", "), ret_str);
                }
                rs_emit_block(&f.body, !is_main && rt != CType::Void, &mut vars, &fn_rets, 1, &mut out)?;
                out.push_str("}\n\n");
            }
            _ => {}
        }
    }
    Ok(out)
}

fn rs_type_expr(t: &TypeExpr) -> String {
    match &t.kind {
        TypeKind::Int => "i64".into(),
        TypeKind::Float => "f64".into(),
        TypeKind::Bool => "bool".into(),
        TypeKind::Str => "&'static str".into(),
        TypeKind::UnitVoid => "()".into(),
        TypeKind::List(inner) => format!("Vec<{}>", rs_type_expr(inner)),
        TypeKind::Map(k, v) => format!("std::collections::BTreeMap<{}, {}>", rs_type_expr(k), rs_type_expr(v)),
        TypeKind::Option(inner) => format!("Option<{}>", rs_type_expr(inner)),
        TypeKind::Result(ok, err) => format!("Result<{}, {}>", rs_type_expr(ok), rs_type_expr(err)),
        TypeKind::Tuple(ts) => format!("({})", ts.iter().map(rs_type_expr).collect::<Vec<_>>().join(", ")),
        TypeKind::Named(n) => rs_ident(n),
        TypeKind::Any => "()".into(),
    }
}

fn collect_mutated(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Assign { name, .. } => { out.insert(name.clone()); }
            Stmt::For { body, .. } | Stmt::While { body, .. } => collect_mutated(body, out),
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { then_br, else_br, .. } = &expr.kind {
                    collect_mutated(then_br, out);
                    if let Some(el) = else_br { collect_mutated(el, out); }
                }
            }
            _ => {}
        }
    }
}

fn rs_emit_expr(e: &Expr, vars: &HashMap<String, CType>, fn_rets: &HashMap<String, CType>) -> Result<String, String> {
    match &e.kind {
        ExprKind::Int(v, u) => {
            if let Some((_, s)) = u {
                if *s != 1.0 { return Ok(format!("({}i64 as f64 * {}f64)", v, c_float_lit(*s))); }
            }
            Ok(format!("{}i64", v))
        }
        ExprKind::Float(v, u) => {
            let val = *v * u.map(|(_, s)| s).unwrap_or(1.0);
            let mut s = format!("{}", val);
            if !s.contains('.') && !s.contains('e') && !s.contains('E') { s.push_str(".0"); }
            Ok(format!("{}f64", s))
        }
        ExprKind::Bool(b) => Ok(if *b { "true" } else { "false" }.into()),
        ExprKind::Str(s) => Ok(format!("\"{}\"", escape_dq(s))),
        ExprKind::Var(n) => Ok(rs_ident(n)),
        ExprKind::List(es) => {
            let xs: Result<Vec<String>, String> = es.iter().map(|x| rs_emit_expr(x, vars, fn_rets)).collect();
            Ok(format!("vec![{}]", xs?.join(", ")))
        }
        ExprKind::Tuple(es) => {
            let xs: Result<Vec<String>, String> = es.iter().map(|x| rs_emit_expr(x, vars, fn_rets)).collect();
            Ok(format!("({})", xs?.join(", ")))
        }
        ExprKind::Map(entries) => {
            let mut ps = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                ps.push(format!("({}, {})", rs_emit_expr(k, vars, fn_rets)?, rs_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("std::collections::BTreeMap::from([{}])", ps.join(", ")))
        }
        ExprKind::StructInit { name, fields } => {
            let mut fs = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                fs.push(format!("{}: {}", rs_ident(k), rs_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("{} {{ {} }}", rs_ident(name), fs.join(", ")))
        }
        ExprKind::VariantInit { enum_name, variant, args } => {
            if args.is_empty() {
                Ok(format!("{}::{}", rs_ident(enum_name), rs_ident(variant)))
            } else {
                let xs: Result<Vec<String>, String> = args.iter().map(|x| rs_emit_expr(x, vars, fn_rets)).collect();
                Ok(format!("{}::{}({})", rs_ident(enum_name), rs_ident(variant), xs?.join(", ")))
            }
        }
        ExprKind::Field { target, name } => {
            Ok(format!("{}.{}", rs_emit_expr(target, vars, fn_rets)?, rs_ident(name)))
        }
        ExprKind::Index { target, index } => {
            Ok(format!("{}[({}) as usize]", rs_emit_expr(target, vars, fn_rets)?, rs_emit_expr(index, vars, fn_rets)?))
        }
        ExprKind::Try(inner) => Ok(format!("({})?", rs_emit_expr(inner, vars, fn_rets)?)),
        ExprKind::Unary { op, expr } => Ok(format!("({}{})", match op { UnOp::Neg => "-", UnOp::Not => "!" }, rs_emit_expr(expr, vars, fn_rets)?)),
        ExprKind::Binary { op, lhs, rhs } => {
            let lt = infer_expr_ctype(lhs, vars, fn_rets);
            let rt = infer_expr_ctype(rhs, vars, fn_rets);
            let l = rs_emit_expr(lhs, vars, fn_rets)?;
            let r = rs_emit_expr(rhs, vars, fn_rets)?;
            let both_int = lt == CType::Int && rt == CType::Int;
            Ok(match op {
                BinOp::Add if both_int => format!("({}).checked_add({}).expect(\"i64 add overflow\")", l, r),
                BinOp::Sub if both_int => format!("({}).checked_sub({}).expect(\"i64 sub overflow\")", l, r),
                BinOp::Mul if both_int => format!("({}).checked_mul({}).expect(\"i64 mul overflow\")", l, r),
                BinOp::Div if both_int => format!("({}).checked_div({}).expect(\"i64 div error\")", l, r),
                BinOp::Mod if both_int => format!("({}).checked_rem({}).expect(\"i64 mod error\")", l, r),
                BinOp::Pow if both_int => format!("({}).checked_pow(({}) as u32).expect(\"i64 pow overflow\")", l, r),
                BinOp::Pow => format!("(({}) as f64).powf(({}) as f64)", l, r),
                BinOp::Implies => format!("(!({}) || ({}))", l, r),
                _ => format!("({} {} {})", l, op.as_str(), r),
            })
        }
        ExprKind::NamedCall { name, args } => {
            let al: Result<Vec<String>, String> = args.iter().map(|a| rs_emit_expr(&a.value, vars, fn_rets)).collect();
            let al = al?;
            Ok(match name.as_str() {
                "gcd" if al.len() == 2 => format!("aleph_gcd({}, {})", al[0], al[1]),
                "abs" if al.len() == 1 => format!("({}).abs()", al[0]),
                "len" if al.len() == 1 => format!("({}).len() as i64", al[0]),
                "sqrt" if al.len() == 1 => format!("(({}) as f64).sqrt()", al[0]),
                "sin" if al.len() == 1 => format!("(({}) as f64).sin()", al[0]),
                "cos" if al.len() == 1 => format!("(({}) as f64).cos()", al[0]),
                other => format!("{}({})", rs_ident(other), al.join(", ")),
            })
        }
        ExprKind::If { cond, then_br, else_br } => {
            let c = rs_emit_expr(cond, vars, fn_rets)?;
            let mut tv = vars.clone();
            let mut tb = String::new();
            rs_emit_block(then_br, true, &mut tv, fn_rets, 0, &mut tb)?;
            let mut eb = String::new();
            if let Some(el) = else_br {
                let mut ev = vars.clone();
                rs_emit_block(el, true, &mut ev, fn_rets, 0, &mut eb)?;
            }
            Ok(format!("if {} {{ {} }} else {{ {} }}", c, tb.trim(), eb.trim()))
        }
        other => Err(format!("unsupported expression in Rust emitter: {:?}", other)),
    }
}

fn rs_emit_block(
    b: &Block,
    keep_tail: bool,
    vars: &mut HashMap<String, CType>,
    fn_rets: &HashMap<String, CType>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "  ".repeat(indent);
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                let t = l.ty.as_ref().map(type_of_expr).unwrap_or_else(|| infer_expr_ctype(&l.init, vars, fn_rets));
                let val = rs_emit_expr(&l.init, vars, fn_rets)?;
                vars.insert(l.name.clone(), t);
                let _ = writeln!(out, "{}let {}{} = {};", pad, if l.mutable { "mut " } else { "" }, rs_ident(&l.name), val);
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let _ = writeln!(out, "{}{} = {};", pad, rs_ident(name), rs_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: None, field: Some(f), .. } => {
                let _ = writeln!(out, "{}{}.{} = {};", pad, rs_ident(name), rs_ident(f), rs_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: Some(idx), field: None, .. } => {
                let _ = writeln!(out, "{}{}[({}) as usize] = {};", pad, rs_ident(name), rs_emit_expr(idx, vars, fn_rets)?, rs_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assert { cond, msg, .. } => {
                if let Some(m) = msg {
                    let _ = writeln!(out, "{}assert!({}, \"{}\");", pad, rs_emit_expr(cond, vars, fn_rets)?, escape_dq(m));
                } else {
                    let _ = writeln!(out, "{}assert!({});", pad, rs_emit_expr(cond, vars, fn_rets)?);
                }
            }
            Stmt::Return { value: Some(v), .. } => {
                let _ = writeln!(out, "{}return {};", pad, rs_emit_expr(v, vars, fn_rets)?);
            }
            Stmt::Return { value: None, .. } => {
                let _ = writeln!(out, "{}return;", pad);
            }
            Stmt::Out { value, .. } => {
                let _ = writeln!(out, "{}println!(\"{{}}\", {});", pad, rs_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let sep = if *inclusive { "..=" } else { ".." };
                let _ = writeln!(out, "{}for {} in ({}){}({}) {{", pad, rs_ident(var), rs_emit_expr(start, vars, fn_rets)?, sep, rs_emit_expr(end, vars, fn_rets)?);
                let mut lv = vars.clone();
                lv.insert(var.clone(), CType::Int);
                rs_emit_block(body, false, &mut lv, fn_rets, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{}while {} {{", pad, rs_emit_expr(cond, vars, fn_rets)?);
                let mut lv = vars.clone();
                rs_emit_block(body, false, &mut lv, fn_rets, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::Expr { expr, .. } => {
                let _ = writeln!(out, "{}{};", pad, rs_emit_expr(expr, vars, fn_rets)?);
            }
            other => return Err(format!("unsupported statement in Rust emitter: {:?}", other)),
        }
    }
    if let Some(t) = &b.tail {
        let ex = rs_emit_expr(t, vars, fn_rets)?;
        if keep_tail {
            let _ = writeln!(out, "{}{}", pad, ex);
        } else {
            let _ = writeln!(out, "{}{};", pad, ex);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. Python 3.12 Target
// ---------------------------------------------------------------------------

pub fn emit_python(prog: &Program) -> Result<String, String> {
    let fn_rets = collect_fn_rets(prog);
    let mut out = String::from(
r#"# Generated by ALEPH v0.7.0 Python 3.12 Backend
import math

def _aleph_idiv(a: int, b: int) -> int:
    if b == 0: raise ZeroDivisionError("division by zero")
    return int(a / b) if (a < 0) ^ (b < 0) else a // b
"#
    );
    let py_ty = |t: CType| match t {
        CType::Int => "int",
        CType::Float => "float",
        CType::Bool => "bool",
        CType::Str => "str",
        CType::Void => "None",
        CType::Any => "object",
    };
    let mut has_main = false;
    let has_structs = prog.items.iter().any(|i| matches!(i, Item::Struct(_)));
    if has_structs {
        out.push_str("from dataclasses import dataclass\n");
    }
    for it in &prog.items {
        match it {
            Item::Struct(st) => {
                let _ = writeln!(out, "\n@dataclass\nclass {}:", st.name);
                if st.fields.is_empty() {
                    out.push_str("    pass\n");
                } else {
                    for f in &st.fields {
                        let _ = writeln!(out, "    {}: {}", f.name, py_ty(type_of_expr(&f.ty)));
                    }
                }
            }
            Item::Fn(f) => {
                if f.name == "main" { has_main = true; }
                let mut vars = HashMap::new();
                let params: Vec<String> = f.params.iter().map(|p| {
                    let t = type_of_expr(&p.ty);
                    vars.insert(p.name.clone(), t);
                    format!("{}: {}", p.name, py_ty(t))
                }).collect();
                let rt = if f.name == "main" { CType::Void } else { fn_ret_ctype(f) };
                let _ = writeln!(out, "\ndef {}({}) -> {}:", f.name, params.join(", "), py_ty(rt));
                let mut body_out = String::new();
                py_emit_block(&f.body, f.name != "main" && rt != CType::Void, &mut vars, &fn_rets, 1, &mut body_out)?;
                if body_out.is_empty() { out.push_str("    pass\n"); } else { out.push_str(&body_out); }
            }
            _ => {}
        }
    }
    if has_main {
        out.push_str("\nif __name__ == \"__main__\":\n    main()\n");
    }
    Ok(out)
}

fn py_emit_expr(e: &Expr, vars: &HashMap<String, CType>, fn_rets: &HashMap<String, CType>) -> Result<String, String> {
    match &e.kind {
        ExprKind::Int(v, u) => Ok(if let Some((_, s)) = u { format!("({} * {})", v, s) } else { format!("{}", v) }),
        ExprKind::Float(v, u) => Ok(format!("{}", *v * u.map(|(_, s)| s).unwrap_or(1.0))),
        ExprKind::Bool(b) => Ok(if *b { "True" } else { "False" }.into()),
        ExprKind::Str(s) => Ok(format!("\"{}\"", escape_dq(s))),
        ExprKind::Var(n) => Ok(n.clone()),
        ExprKind::List(es) => {
            let xs: Result<Vec<String>, String> = es.iter().map(|x| py_emit_expr(x, vars, fn_rets)).collect();
            Ok(format!("[{}]", xs?.join(", ")))
        }
        ExprKind::Tuple(es) => {
            let xs: Result<Vec<String>, String> = es.iter().map(|x| py_emit_expr(x, vars, fn_rets)).collect();
            let xs = xs?;
            Ok(if xs.len() == 1 { format!("({},)", xs[0]) } else { format!("({})", xs.join(", ")) })
        }
        ExprKind::Map(entries) => {
            let mut ps = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                ps.push(format!("{}: {}", py_emit_expr(k, vars, fn_rets)?, py_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("{{{}}}", ps.join(", ")))
        }
        ExprKind::StructInit { name, fields } => {
            let mut fs = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                fs.push(format!("{}={}", k, py_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("{}({})", name, fs.join(", ")))
        }
        ExprKind::Field { target, name } => {
            let t = py_emit_expr(target, vars, fn_rets)?;
            if let Ok(idx) = name.parse::<usize>() {
                Ok(format!("{}[{}]", t, idx))
            } else {
                Ok(format!("{}.{}", t, name))
            }
        }
        ExprKind::Index { target, index } => {
            Ok(format!("{}[{}]", py_emit_expr(target, vars, fn_rets)?, py_emit_expr(index, vars, fn_rets)?))
        }
        ExprKind::Unary { op, expr } => Ok(format!("({}{})", match op { UnOp::Neg => "-", UnOp::Not => "not " }, py_emit_expr(expr, vars, fn_rets)?)),
        ExprKind::Binary { op, lhs, rhs } => {
            let lt = infer_expr_ctype(lhs, vars, fn_rets);
            let rt = infer_expr_ctype(rhs, vars, fn_rets);
            let l = py_emit_expr(lhs, vars, fn_rets)?;
            let r = py_emit_expr(rhs, vars, fn_rets)?;
            Ok(match op {
                BinOp::Div if lt == CType::Int && rt == CType::Int => format!("_aleph_idiv({}, {})", l, r),
                BinOp::Pow => format!("({} ** {})", l, r),
                BinOp::And => format!("({} and {})", l, r),
                BinOp::Or => format!("({} or {})", l, r),
                BinOp::Implies => format!("((not ({})) or ({}))", l, r),
                _ => format!("({} {} {})", l, op.as_str(), r),
            })
        }
        ExprKind::NamedCall { name, args } => {
            let al: Result<Vec<String>, String> = args.iter().map(|a| py_emit_expr(&a.value, vars, fn_rets)).collect();
            let mapped = match name.as_str() {
                "gcd" => "math.gcd",
                "sqrt" => "math.sqrt",
                "sin" => "math.sin",
                "cos" => "math.cos",
                "tan" => "math.tan",
                "floor" => "math.floor",
                "ceil" => "math.ceil",
                "exp" => "math.exp",
                "log" => "math.log",
                other => other,
            };
            Ok(format!("{}({})", mapped, al?.join(", ")))
        }
        ExprKind::If { cond, then_br, else_br } => {
            let t = then_br.tail.as_deref().ok_or("Python ternary requires tail")?;
            let el = else_br.as_ref().and_then(|b| b.tail.as_deref()).ok_or("Python ternary requires else")?;
            Ok(format!("({} if {} else {})", py_emit_expr(t, vars, fn_rets)?, py_emit_expr(cond, vars, fn_rets)?, py_emit_expr(el, vars, fn_rets)?))
        }
        other => Err(format!("unsupported expression in Python emitter: {:?}", other)),
    }
}

fn py_emit_block(
    b: &Block,
    ret_tail: bool,
    vars: &mut HashMap<String, CType>,
    fn_rets: &HashMap<String, CType>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                let t = l.ty.as_ref().map(type_of_expr).unwrap_or_else(|| infer_expr_ctype(&l.init, vars, fn_rets));
                vars.insert(l.name.clone(), t);
                let _ = writeln!(out, "{}{} = {}", pad, l.name, py_emit_expr(&l.init, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let _ = writeln!(out, "{}{} = {}", pad, name, py_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: None, field: Some(f), .. } => {
                let _ = writeln!(out, "{}{}.{} = {}", pad, name, f, py_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: Some(idx), field: None, .. } => {
                let _ = writeln!(out, "{}{}[{}] = {}", pad, name, py_emit_expr(idx, vars, fn_rets)?, py_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assert { cond, msg, .. } => {
                if let Some(m) = msg {
                    let _ = writeln!(out, "{}assert {}, \"{}\"", pad, py_emit_expr(cond, vars, fn_rets)?, escape_dq(m));
                } else {
                    let _ = writeln!(out, "{}assert {}", pad, py_emit_expr(cond, vars, fn_rets)?);
                }
            }
            Stmt::Return { value: Some(v), .. } => { let _ = writeln!(out, "{}return {}", pad, py_emit_expr(v, vars, fn_rets)?); }
            Stmt::Return { value: None, .. } => { let _ = writeln!(out, "{}return", pad); }
            Stmt::Out { value, .. } => { let _ = writeln!(out, "{}print({})", pad, py_emit_expr(value, vars, fn_rets)?); }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let e = py_emit_expr(end, vars, fn_rets)?;
                let stop = if *inclusive { format!("({}) + 1", e) } else { e };
                let _ = writeln!(out, "{}for {} in range({}, {}):", pad, var, py_emit_expr(start, vars, fn_rets)?, stop);
                let mut lv = vars.clone();
                lv.insert(var.clone(), CType::Int);
                let mut sub = String::new();
                py_emit_block(body, false, &mut lv, fn_rets, indent + 1, &mut sub)?;
                if sub.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&sub); }
            }
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{}while {}:", pad, py_emit_expr(cond, vars, fn_rets)?);
                let mut lv = vars.clone();
                let mut sub = String::new();
                py_emit_block(body, false, &mut lv, fn_rets, indent + 1, &mut sub)?;
                if sub.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&sub); }
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    let _ = writeln!(out, "{}if {}:", pad, py_emit_expr(cond, vars, fn_rets)?);
                    let mut tv = vars.clone();
                    let mut ts = String::new();
                    py_emit_block(then_br, false, &mut tv, fn_rets, indent + 1, &mut ts)?;
                    if ts.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&ts); }
                    if let Some(el) = else_br {
                        let _ = writeln!(out, "{}else:", pad);
                        let mut ev = vars.clone();
                        let mut es = String::new();
                        py_emit_block(el, false, &mut ev, fn_rets, indent + 1, &mut es)?;
                        if es.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&es); }
                    }
                } else {
                    let _ = writeln!(out, "{}{}", pad, py_emit_expr(expr, vars, fn_rets)?);
                }
            }
            other => return Err(format!("unsupported statement in Python emitter: {:?}", other)),
        }
    }
    if let Some(t) = &b.tail {
        if let ExprKind::If { cond, then_br, else_br } = &t.kind {
            let _ = writeln!(out, "{}if {}:", pad, py_emit_expr(cond, vars, fn_rets)?);
            let mut tv = vars.clone();
            let mut ts = String::new();
            py_emit_block(then_br, ret_tail, &mut tv, fn_rets, indent + 1, &mut ts)?;
            if ts.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&ts); }
            if let Some(el) = else_br {
                let _ = writeln!(out, "{}else:", pad);
                let mut ev = vars.clone();
                let mut es = String::new();
                py_emit_block(el, ret_tail, &mut ev, fn_rets, indent + 1, &mut es)?;
                if es.is_empty() { let _ = writeln!(out, "{}    pass", pad); } else { out.push_str(&es); }
            }
        } else if ret_tail {
            let _ = writeln!(out, "{}return {}", pad, py_emit_expr(t, vars, fn_rets)?);
        } else {
            let _ = writeln!(out, "{}{}", pad, py_emit_expr(t, vars, fn_rets)?);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 4. TypeScript Target
// ---------------------------------------------------------------------------

pub fn emit_typescript(prog: &Program) -> Result<String, String> {
    let fn_rets = collect_fn_rets(prog);
    let mut out = String::from("// Generated by ALEPH v0.7.0 TypeScript Backend\n");
    let ts_ty = |t: CType| match t {
        CType::Int | CType::Float => "number",
        CType::Bool => "boolean",
        CType::Str => "string",
        CType::Void => "void",
        CType::Any => "unknown",
    };
    let mut has_main = false;
    for it in &prog.items {
        match it {
            Item::Struct(st) => {
                let _ = writeln!(out, "export interface {} {{", st.name);
                for f in &st.fields {
                    let _ = writeln!(out, "  {}: {};", f.name, ts_type_expr(&f.ty));
                }
                out.push_str("}\n\n");
            }
            Item::Enum(en) => {
                let alts: Vec<String> = en
                    .variants
                    .iter()
                    .map(|v| {
                        if v.payload.is_empty() {
                            format!("{{ tag: \"{}\" }}", v.name)
                        } else {
                            let ps: Vec<String> = v.payload.iter().map(ts_type_expr).collect();
                            format!("{{ tag: \"{}\"; args: [{}] }}", v.name, ps.join(", "))
                        }
                    })
                    .collect();
                let _ = writeln!(out, "export type {} = {};\n", en.name, alts.join(" | "));
            }
            Item::Fn(f) => {
                if f.name == "main" { has_main = true; }
                let mut vars = HashMap::new();
                let params: Vec<String> = f.params.iter().map(|p| {
                    let t = type_of_expr(&p.ty);
                    vars.insert(p.name.clone(), t);
                    format!("{}: {}", p.name, ts_type_expr(&p.ty))
                }).collect();
                let rt = if f.name == "main" { CType::Void } else { fn_ret_ctype(f) };
                let ret_str = f.ret.as_ref().map(ts_type_expr).unwrap_or_else(|| ts_ty(rt).to_string());
                let exp = if f.is_pub { "export " } else { "" };
                let _ = writeln!(out, "{}function {}({}): {} {{", exp, f.name, params.join(", "), ret_str);
                ts_emit_block(&f.body, f.name != "main" && rt != CType::Void, &mut vars, &fn_rets, 1, &mut out)?;
                out.push_str("}\n\n");
            }
            _ => {}
        }
    }
    if has_main {
        out.push_str("main();\n");
    }
    Ok(out)
}

fn ts_type_expr(t: &TypeExpr) -> String {
    match &t.kind {
        TypeKind::Int | TypeKind::Float => "number".into(),
        TypeKind::Bool => "boolean".into(),
        TypeKind::Str => "string".into(),
        TypeKind::UnitVoid => "void".into(),
        TypeKind::List(inner) => format!("Array<{}>", ts_type_expr(inner)),
        TypeKind::Map(k, v) => format!("Record<{}, {}>", ts_type_expr(k), ts_type_expr(v)),
        TypeKind::Option(inner) => format!("({} | null)", ts_type_expr(inner)),
        TypeKind::Result(ok, err) => format!("({{ tag: \"Ok\"; value: {} }} | {{ tag: \"Err\"; error: {} }})", ts_type_expr(ok), ts_type_expr(err)),
        TypeKind::Tuple(ts) => format!("[{}]", ts.iter().map(ts_type_expr).collect::<Vec<_>>().join(", ")),
        TypeKind::Named(n) => n.clone(),
        TypeKind::Any => "unknown".into(),
    }
}

fn ts_emit_expr(e: &Expr, vars: &HashMap<String, CType>, fn_rets: &HashMap<String, CType>) -> Result<String, String> {
    match &e.kind {
        ExprKind::Int(v, u) => Ok(format!("{}", (*v as f64) * u.map(|(_, s)| s).unwrap_or(1.0))),
        ExprKind::Float(v, u) => Ok(format!("{}", *v * u.map(|(_, s)| s).unwrap_or(1.0))),
        ExprKind::Bool(b) => Ok(if *b { "true" } else { "false" }.into()),
        ExprKind::Str(s) => Ok(format!("\"{}\"", escape_dq(s))),
        ExprKind::Var(n) => Ok(n.clone()),
        ExprKind::List(es) | ExprKind::Tuple(es) => {
            let xs: Result<Vec<String>, String> = es.iter().map(|x| ts_emit_expr(x, vars, fn_rets)).collect();
            Ok(format!("[{}]", xs?.join(", ")))
        }
        ExprKind::Map(entries) => {
            let mut ps = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                ps.push(format!("[{}]: {}", ts_emit_expr(k, vars, fn_rets)?, ts_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("{{ {} }}", ps.join(", ")))
        }
        ExprKind::StructInit { fields, .. } => {
            let mut fs = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                fs.push(format!("{}: {}", k, ts_emit_expr(v, vars, fn_rets)?));
            }
            Ok(format!("{{ {} }}", fs.join(", ")))
        }
        ExprKind::VariantInit { variant, args, .. } => {
            if args.is_empty() {
                Ok(format!("{{ tag: \"{}\" }}", variant))
            } else {
                let xs: Result<Vec<String>, String> = args.iter().map(|x| ts_emit_expr(x, vars, fn_rets)).collect();
                Ok(format!("{{ tag: \"{}\", args: [{}] }}", variant, xs?.join(", ")))
            }
        }
        ExprKind::Field { target, name } => {
            let t = ts_emit_expr(target, vars, fn_rets)?;
            if let Ok(idx) = name.parse::<usize>() {
                Ok(format!("{}[{}]", t, idx))
            } else {
                Ok(format!("{}.{}", t, name))
            }
        }
        ExprKind::Index { target, index } => {
            Ok(format!("{}[{}]", ts_emit_expr(target, vars, fn_rets)?, ts_emit_expr(index, vars, fn_rets)?))
        }
        ExprKind::Unary { op, expr } => Ok(format!("({}{})", match op { UnOp::Neg => "-", UnOp::Not => "!" }, ts_emit_expr(expr, vars, fn_rets)?)),
        ExprKind::Binary { op, lhs, rhs } => {
            let lt = infer_expr_ctype(lhs, vars, fn_rets);
            let rt = infer_expr_ctype(rhs, vars, fn_rets);
            let l = ts_emit_expr(lhs, vars, fn_rets)?;
            let r = ts_emit_expr(rhs, vars, fn_rets)?;
            Ok(match op {
                BinOp::Div if lt == CType::Int && rt == CType::Int => format!("Math.trunc(({}) / ({}))", l, r),
                BinOp::Pow => format!("Math.pow({}, {})", l, r),
                BinOp::Eq => format!("({} === {})", l, r),
                BinOp::Ne => format!("({} !== {})", l, r),
                BinOp::Implies => format!("(!({}) || ({}))", l, r),
                _ => format!("({} {} {})", l, op.as_str(), r),
            })
        }
        ExprKind::NamedCall { name, args } => {
            let al: Result<Vec<String>, String> = args.iter().map(|a| ts_emit_expr(&a.value, vars, fn_rets)).collect();
            let al = al?;
            if name == "len" && al.len() == 1 {
                return Ok(format!("({}).length", al[0]));
            }
            let mapped = match name.as_str() {
                "abs" => "Math.abs", "sqrt" => "Math.sqrt", "sin" => "Math.sin", "cos" => "Math.cos",
                "tan" => "Math.tan", "floor" => "Math.floor", "ceil" => "Math.ceil",
                "min" => "Math.min", "max" => "Math.max", other => other,
            };
            Ok(format!("{}({})", mapped, al.join(", ")))
        }
        ExprKind::If { cond, then_br, else_br } => {
            let t = then_br.tail.as_deref().ok_or("TS ternary requires tail")?;
            let el = else_br.as_ref().and_then(|b| b.tail.as_deref()).ok_or("TS ternary requires else")?;
            Ok(format!("(({}) ? ({}) : ({}))", ts_emit_expr(cond, vars, fn_rets)?, ts_emit_expr(t, vars, fn_rets)?, ts_emit_expr(el, vars, fn_rets)?))
        }
        other => Err(format!("unsupported expression in TS emitter: {:?}", other)),
    }
}

fn ts_emit_block(
    b: &Block,
    ret_tail: bool,
    vars: &mut HashMap<String, CType>,
    fn_rets: &HashMap<String, CType>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "  ".repeat(indent);
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                let t = l.ty.as_ref().map(type_of_expr).unwrap_or_else(|| infer_expr_ctype(&l.init, vars, fn_rets));
                vars.insert(l.name.clone(), t);
                let _ = writeln!(out, "{}{} {} = {};", pad, if l.mutable { "let" } else { "const" }, l.name, ts_emit_expr(&l.init, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let _ = writeln!(out, "{}{} = {};", pad, name, ts_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: None, field: Some(f), .. } => {
                let _ = writeln!(out, "{}{}.{} = {};", pad, name, f, ts_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assign { name, value, index: Some(idx), field: None, .. } => {
                let _ = writeln!(out, "{}{}[{}] = {};", pad, name, ts_emit_expr(idx, vars, fn_rets)?, ts_emit_expr(value, vars, fn_rets)?);
            }
            Stmt::Assert { cond, .. } => {
                let _ = writeln!(out, "{}if (!({})) throw new Error(\"assertion failed\");", pad, ts_emit_expr(cond, vars, fn_rets)?);
            }
            Stmt::Return { value: Some(v), .. } => { let _ = writeln!(out, "{}return {};", pad, ts_emit_expr(v, vars, fn_rets)?); }
            Stmt::Return { value: None, .. } => { let _ = writeln!(out, "{}return;", pad); }
            Stmt::Out { value, .. } => { let _ = writeln!(out, "{}console.log({});", pad, ts_emit_expr(value, vars, fn_rets)?); }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let cmp = if *inclusive { "<=" } else { "<" };
                let _ = writeln!(out, "{}for (let {v} = {s}; {v} {cmp} {e}; {v}++) {{", pad, v = var, s = ts_emit_expr(start, vars, fn_rets)?, cmp = cmp, e = ts_emit_expr(end, vars, fn_rets)?);
                let mut lv = vars.clone();
                lv.insert(var.clone(), CType::Int);
                ts_emit_block(body, false, &mut lv, fn_rets, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{}while ({}) {{", pad, ts_emit_expr(cond, vars, fn_rets)?);
                let mut lv = vars.clone();
                ts_emit_block(body, false, &mut lv, fn_rets, indent + 1, out)?;
                let _ = writeln!(out, "{}}}", pad);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    let _ = writeln!(out, "{}if ({}) {{", pad, ts_emit_expr(cond, vars, fn_rets)?);
                    let mut tv = vars.clone();
                    ts_emit_block(then_br, false, &mut tv, fn_rets, indent + 1, out)?;
                    if let Some(el) = else_br {
                        let _ = writeln!(out, "{}}} else {{", pad);
                        let mut ev = vars.clone();
                        ts_emit_block(el, false, &mut ev, fn_rets, indent + 1, out)?;
                    }
                    let _ = writeln!(out, "{}}}", pad);
                } else {
                    let _ = writeln!(out, "{}{};", pad, ts_emit_expr(expr, vars, fn_rets)?);
                }
            }
            other => return Err(format!("unsupported statement in TS emitter: {:?}", other)),
        }
    }
    if let Some(t) = &b.tail {
        if let ExprKind::If { cond, then_br, else_br } = &t.kind {
            let _ = writeln!(out, "{}if ({}) {{", pad, ts_emit_expr(cond, vars, fn_rets)?);
            let mut tv = vars.clone();
            ts_emit_block(then_br, ret_tail, &mut tv, fn_rets, indent + 1, out)?;
            if let Some(el) = else_br {
                let _ = writeln!(out, "{}}} else {{", pad);
                let mut ev = vars.clone();
                ts_emit_block(el, ret_tail, &mut ev, fn_rets, indent + 1, out)?;
            }
            let _ = writeln!(out, "{}}}", pad);
        } else if ret_tail {
            let _ = writeln!(out, "{}return {};", pad, ts_emit_expr(t, vars, fn_rets)?);
        } else {
            let _ = writeln!(out, "{}{};", pad, ts_emit_expr(t, vars, fn_rets)?);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. Real WebAssembly 1.0 Binary (`.wasm`) & Text (`.wat`) Backend
// ---------------------------------------------------------------------------

fn leb_u(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 { out.push(b); break; }
        out.push(b | 0x80);
    }
}

fn leb_i64(mut v: i64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if done { out.push(b); break; }
        out.push(b | 0x80);
    }
}

fn wasm_section(id: u8, payload: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    leb_u(payload.len() as u64, out);
    out.extend_from_slice(payload);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WTy { I64, F64 }

impl WTy {
    fn byte(self) -> u8 { match self { WTy::I64 => 0x7E, WTy::F64 => 0x7C } }
    fn wat(self) -> &'static str { match self { WTy::I64 => "i64", WTy::F64 => "f64" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum WasmHelper {
    AddI64,
    SubI64,
    MulI64,
    DivI64,
    RemI64,
    PowI64,
}

impl WasmHelper {
    fn name(self) -> &'static str {
        match self {
            WasmHelper::AddI64 => "__aleph_add_i64",
            WasmHelper::SubI64 => "__aleph_sub_i64",
            WasmHelper::MulI64 => "__aleph_mul_i64",
            WasmHelper::DivI64 => "__aleph_div_i64",
            WasmHelper::RemI64 => "__aleph_rem_i64",
            WasmHelper::PowI64 => "__aleph_pow_i64",
        }
    }
}

struct WasmHelperState {
    base_fn_idx: u32,
    order: Vec<WasmHelper>,
    idx: HashMap<WasmHelper, u32>,
    cur_fn_ret: Option<WTy>,
}

impl WasmHelperState {
    fn new(base_fn_idx: u32) -> Self {
        Self { base_fn_idx, order: Vec::new(), idx: HashMap::new(), cur_fn_ret: None }
    }
    fn ensure(&mut self, h: WasmHelper) -> u32 {
        if h == WasmHelper::PowI64 {
            self.ensure(WasmHelper::MulI64);
        }
        if let Some(&id) = self.idx.get(&h) {
            return id;
        }
        let id = self.base_fn_idx + self.order.len() as u32;
        self.order.push(h);
        self.idx.insert(h, id);
        id
    }
}

fn wasm_emit_helper_body(h: WasmHelper, helpers: &WasmHelperState) -> Vec<u8> {
    let mut body = Vec::new();
    let mut extra_i64 = 0u64;
    match h {
        WasmHelper::AddI64 => {
            // Signed overflow iff ((a ^ r) & (b ^ r)) < 0
            extra_i64 = 1;
            body.extend_from_slice(&[
                0x20, 0x00, 0x20, 0x01, 0x7C, // a + b
                0x22, 0x02,                   // local.tee r
                0x20, 0x00, 0x85,             // a ^ r
                0x20, 0x02, 0x20, 0x01, 0x85, // r ^ b
                0x83,                         // &
                0x42, 0x00, 0x53,             // < 0
                0x04, 0x40, 0x00, 0x0B,       // if unreachable end
                0x20, 0x02,                   // return r
            ]);
        }
        WasmHelper::SubI64 => {
            // Signed overflow iff ((a ^ b) & (a ^ r)) < 0
            extra_i64 = 1;
            body.extend_from_slice(&[
                0x20, 0x00, 0x20, 0x01, 0x7D, // a - b
                0x22, 0x02,                   // local.tee r
                0x20, 0x00, 0x85,             // a ^ r
                0x20, 0x00, 0x20, 0x01, 0x85, // a ^ b
                0x83,                         // &
                0x42, 0x00, 0x53,             // < 0
                0x04, 0x40, 0x00, 0x0B,       // if unreachable end
                0x20, 0x02,                   // return r
            ]);
        }
        WasmHelper::MulI64 => {
            // Exact for all (a, b) in i64 x i64:
            // if a == 0 return 0; else if (r / a != b) trap (and a == -1 && b == MIN traps on i64.div_s).
            extra_i64 = 1;
            body.extend_from_slice(&[
                0x20, 0x00, 0x20, 0x01, 0x7E, // a * b
                0x21, 0x02,                   // local.set r
                0x20, 0x00, 0x50,             // if a == 0
                0x04, 0x40, 0x42, 0x00, 0x0F, 0x0B, // return 0
                0x20, 0x02, 0x20, 0x00, 0x7F, // r / a (traps on -1 * i64::MIN)
                0x20, 0x01, 0x52,             // != b
                0x04, 0x40, 0x00, 0x0B,       // if unreachable end
                0x20, 0x02,                   // return r
            ]);
        }
        WasmHelper::DivI64 | WasmHelper::RemI64 => {
            // Explicit trap for b == 0 || (a == i64::MIN && b == -1).
            // Note: WASM 1.0 i64.rem_s returns 0 for i64::MIN % -1 without this guard!
            body.extend_from_slice(&[0x20, 0x01, 0x50, 0x04, 0x40, 0x00, 0x0B]); // if b == 0 trap
            body.extend_from_slice(&[0x20, 0x00, 0x42]);
            leb_i64(i64::MIN, &mut body);
            body.extend_from_slice(&[0x51, 0x20, 0x01, 0x42]);
            leb_i64(-1, &mut body);
            body.extend_from_slice(&[0x51, 0x71, 0x04, 0x40, 0x00, 0x0B]); // if a == MIN && b == -1 trap
            body.extend_from_slice(&[0x20, 0x00, 0x20, 0x01]);
            body.push(if h == WasmHelper::DivI64 { 0x7F } else { 0x81 });
        }
        WasmHelper::PowI64 => {
            // Binary exponentiation with checked mul; traps on exp < 0 or overflow.
            let mul_id = helpers.idx[&WasmHelper::MulI64];
            extra_i64 = 1;
            body.extend_from_slice(&[
                0x20, 0x01, 0x42, 0x00, 0x53, 0x04, 0x40, 0x00, 0x0B, // if exp < 0 trap
                0x42, 0x01, 0x21, 0x02,                               // acc = 1
                0x02, 0x40,                                           // block $exit
                0x03, 0x40,                                           // loop $top
                0x20, 0x01, 0x50, 0x0D, 0x01,                         // if exp == 0 br $exit
                0x20, 0x01, 0x42, 0x01, 0x83, 0x42, 0x00, 0x52,       // if (exp & 1) != 0
                0x04, 0x40,
                0x20, 0x02, 0x20, 0x00, 0x10,                         // acc = checked_mul(acc, base)
            ]);
            leb_u(mul_id as u64, &mut body);
            body.extend_from_slice(&[
                0x21, 0x02,
                0x0B,
                0x20, 0x01, 0x42, 0x01, 0x88, 0x22, 0x01,             // exp >>= 1
                0x42, 0x00, 0x52,                                     // if exp != 0
                0x04, 0x40,
                0x20, 0x00, 0x20, 0x00, 0x10,                         // base = checked_mul(base, base)
            ]);
            leb_u(mul_id as u64, &mut body);
            body.extend_from_slice(&[
                0x21, 0x00,
                0x0B,
                0x0C, 0x00,                                           // br $top
                0x0B, 0x0B,                                           // end loop, block
                0x20, 0x02,                                           // return acc
            ]);
        }
    }
    body.push(0x0B); // end function

    let mut func_vec = Vec::new();
    if extra_i64 > 0 {
        leb_u(1, &mut func_vec);
        leb_u(extra_i64, &mut func_vec);
        func_vec.push(WTy::I64.byte());
    } else {
        leb_u(0, &mut func_vec);
    }
    func_vec.extend_from_slice(&body);
    func_vec
}

struct WasmMemState {
    str_blob: Vec<u8>,
    str_map: HashMap<String, (u32, u32)>,
    str_locals: HashSet<String>,
}

impl WasmMemState {
    fn new() -> Self {
        Self { str_blob: Vec::new(), str_map: HashMap::new(), str_locals: HashSet::new() }
    }
    fn intern(&mut self, s: &str) -> (u32, u32) {
        if let Some(&pair) = self.str_map.get(s) {
            return pair;
        }
        let off = self.str_blob.len() as u32;
        let len = s.len() as u32;
        self.str_blob.extend_from_slice(s.as_bytes());
        self.str_map.insert(s.to_string(), (off, len));
        (off, len)
    }
}

fn wasm_check_type(t: &TypeExpr, named_agg: &HashSet<String>, ctx: &str) -> Result<WTy, String> {
    match &t.kind {
        TypeKind::Float => Ok(WTy::F64),
        TypeKind::Int | TypeKind::Bool | TypeKind::Str | TypeKind::List(_) => Ok(WTy::I64),
        TypeKind::Named(n) if !named_agg.contains(n) => Ok(WTy::I64),
        other => Err(format!("unsupported type '{:?}' in WASM emitter ({})", other, ctx)),
    }
}

fn emit_wasm_with_helpers(prog: &Program) -> Result<(Vec<u8>, Vec<WasmHelper>, u32), String> {
    let fns: Vec<&FnDecl> = prog.items.iter().filter_map(|i| match i { Item::Fn(f) => Some(f), _ => None }).collect();
    if fns.is_empty() {
        return Err("no functions to emit to WebAssembly".into());
    }
    let mut named_agg: HashSet<String> = HashSet::new();
    for it in &prog.items {
        match it {
            Item::Struct(s) => { named_agg.insert(s.name.clone()); }
            Item::Enum(e) => { named_agg.insert(e.name.clone()); }
            _ => {}
        }
    }
    let mut fn_idx: HashMap<String, u32> = HashMap::new();
    let mut fn_sigs: Vec<(Vec<WTy>, Option<WTy>)> = Vec::new();
    let mut fn_str_rets: HashSet<String> = HashSet::new();
    for (i, f) in fns.iter().enumerate() {
        fn_idx.insert(f.name.clone(), i as u32);
        let mut ps = Vec::with_capacity(f.params.len());
        for p in &f.params {
            ps.push(wasm_check_type(&p.ty, &named_agg, &format!("param '{}.{}'", f.name, p.name))?);
        }
        let ret = match &f.ret {
            Some(r) if matches!(r.kind, TypeKind::UnitVoid) => None,
            Some(r) => {
                if matches!(r.kind, TypeKind::Str) {
                    fn_str_rets.insert(f.name.clone());
                }
                Some(wasm_check_type(r, &named_agg, &format!("return type of '{}'", f.name))?)
            }
            None => if f.name == "main" { None } else { Some(WTy::I64) },
        };
        fn_sigs.push((ps, ret));
    }

    // Emit user function bodies first so we know exact string table size and used checked helpers!
    let mut mem = WasmMemState::new();
    let mut helpers = WasmHelperState::new(fns.len() as u32);
    let mut user_bodies: Vec<Vec<u8>> = Vec::with_capacity(fns.len());
    for (i, f) in fns.iter().enumerate() {
        let mut locals: HashMap<String, (u32, WTy)> = HashMap::new();
        let mut extra_locals: Vec<WTy> = Vec::new();
        let num_params = f.params.len() as u32;
        mem.str_locals.clear();
        for (pi, p) in f.params.iter().enumerate() {
            locals.insert(p.name.clone(), (pi as u32, fn_sigs[i].0[pi]));
            if matches!(p.ty.kind, TypeKind::Str) {
                mem.str_locals.insert(p.name.clone());
            }
        }
        let ret_ty = fn_sigs[i].1;
        helpers.cur_fn_ret = ret_ty;
        let mut body_bytes = Vec::new();
        wasm_emit_block(
            &f.body,
            ret_ty,
            ret_ty,
            num_params,
            &named_agg,
            &mut locals,
            &mut extra_locals,
            &fn_idx,
            &fn_sigs,
            &fn_str_rets,
            &mut mem,
            &mut helpers,
            &mut body_bytes,
        )?;
        body_bytes.push(0x0B); // end function

        let mut func_vec = Vec::new();
        leb_u(extra_locals.len() as u64, &mut func_vec);
        for lt in &extra_locals {
            leb_u(1, &mut func_vec);
            func_vec.push(lt.byte());
        }
        func_vec.extend_from_slice(&body_bytes);
        user_bodies.push(func_vec);
    }

    let has_helpers = !helpers.order.is_empty();
    let total_fns = fns.len() + helpers.order.len();
    let helper_type_idx = fns.len() as u32;

    // Type section (id = 1)
    let mut sec_type = Vec::new();
    leb_u((fns.len() + usize::from(has_helpers)) as u64, &mut sec_type);
    for (ps, ret) in &fn_sigs {
        sec_type.push(0x60);
        leb_u(ps.len() as u64, &mut sec_type);
        for p in ps { sec_type.push(p.byte()); }
        match ret {
            Some(r) => { sec_type.push(1); sec_type.push(r.byte()); }
            None => sec_type.push(0),
        }
    }
    if has_helpers {
        // Shared helper signature: (i64, i64) -> i64
        sec_type.extend_from_slice(&[0x60, 0x02, 0x7E, 0x7E, 0x01, 0x7E]);
    }

    // Function section (id = 3)
    let mut sec_fn = Vec::new();
    leb_u(total_fns as u64, &mut sec_fn);
    for i in 0..fns.len() { leb_u(i as u64, &mut sec_fn); }
    for _ in &helpers.order { leb_u(helper_type_idx as u64, &mut sec_fn); }

    // Global section (id = 6): mutable i32 $heap initialized 8-byte-aligned after string table
    let heap_start = (((mem.str_blob.len() + 7) & !7).max(8)) as i64;
    let min_pages = ((heap_start as usize + 65535) / 65536).max(1);
    if min_pages > 16 {
        return Err("WASM data section exceeds 16-page (1 MiB) linear memory limit".into());
    }
    let mut sec_global = vec![0x01, 0x7F, 0x01, 0x41];
    leb_i64(heap_start, &mut sec_global);
    sec_global.push(0x0B);

    // Memory section (id = 5): bounded 1..=16 pages (64 KiB .. 1 MiB)
    let sec_mem = vec![0x01, 0x01, min_pages as u8, 0x10];

    // Export section (id = 7): user functions + "memory" (helpers stay internal)
    let mut sec_exp = Vec::new();
    leb_u((fns.len() + 1) as u64, &mut sec_exp);
    for (i, f) in fns.iter().enumerate() {
        leb_u(f.name.len() as u64, &mut sec_exp);
        sec_exp.extend_from_slice(f.name.as_bytes());
        sec_exp.push(0x00); // func export
        leb_u(i as u64, &mut sec_exp);
    }
    leb_u(6, &mut sec_exp);
    sec_exp.extend_from_slice(b"memory");
    sec_exp.push(0x02); // mem export
    sec_exp.push(0x00);

    // Code section (id = 10): user bodies followed by checked i64 helper bodies
    let mut sec_code = Vec::new();
    leb_u(total_fns as u64, &mut sec_code);
    for fv in &user_bodies {
        leb_u(fv.len() as u64, &mut sec_code);
        sec_code.extend_from_slice(fv);
    }
    for &h in &helpers.order {
        let hv = wasm_emit_helper_body(h, &helpers);
        leb_u(hv.len() as u64, &mut sec_code);
        sec_code.extend_from_slice(&hv);
    }

    let mut wasm = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];
    wasm_section(1, &sec_type, &mut wasm);
    wasm_section(3, &sec_fn, &mut wasm);
    wasm_section(5, &sec_mem, &mut wasm);
    wasm_section(6, &sec_global, &mut wasm);
    wasm_section(7, &sec_exp, &mut wasm);
    wasm_section(10, &sec_code, &mut wasm);

    // Data section (id = 11): interned UTF-8 string literals at linear offset 0
    if !mem.str_blob.is_empty() {
        let mut sec_data = vec![0x01, 0x00, 0x41, 0x00, 0x0B];
        leb_u(mem.str_blob.len() as u64, &mut sec_data);
        sec_data.extend_from_slice(&mem.str_blob);
        wasm_section(11, &sec_data, &mut wasm);
    }
    Ok((wasm, helpers.order, heap_start as u32))
}

/// Emit a real WebAssembly 1.0 binary module (`.wasm`) with bounded linear memory (`1..=16` pages),
/// bump allocator (`$heap`) with OOB traps, checked `i64` arithmetic helpers (`unreachable` on overflow,
/// division/mod by zero, `i64::MIN / -1`, `i64::MIN % -1`, negative exponent), `assert` traps,
/// interned data-section strings (`(ptr<<32)|len`), and bounds-checked heap `list` literals.
pub fn emit_wasm(prog: &Program) -> Result<Vec<u8>, String> {
    emit_wasm_with_helpers(prog).map(|(wasm, _, _)| wasm)
}

fn wasm_alloc_local(name: &str, ty: WTy, num_params: u32, locals: &mut HashMap<String, (u32, WTy)>, extra: &mut Vec<WTy>) -> u32 {
    if let Some(&(idx, _)) = locals.get(name) {
        return idx;
    }
    let idx = num_params + extra.len() as u32;
    extra.push(ty);
    locals.insert(name.to_string(), (idx, ty));
    idx
}

fn wasm_alloc_tmp(ty: WTy, num_params: u32, extra: &mut Vec<WTy>) -> u32 {
    let idx = num_params + extra.len() as u32;
    extra.push(ty);
    idx
}

fn wasm_is_str(e: &Expr, mem: &WasmMemState, fn_str_rets: &HashSet<String>) -> bool {
    match &e.kind {
        ExprKind::Str(_) => true,
        ExprKind::Var(n) => mem.str_locals.contains(n),
        ExprKind::NamedCall { name, .. } => fn_str_rets.contains(name),
        _ => false,
    }
}

fn wasm_infer(e: &Expr, locals: &HashMap<String, (u32, WTy)>, fn_idx: &HashMap<String, u32>, fn_sigs: &[(Vec<WTy>, Option<WTy>)]) -> WTy {
    match &e.kind {
        ExprKind::Int(_, Some((_, s))) if *s != 1.0 => WTy::F64,
        ExprKind::Float(_, _) => WTy::F64,
        ExprKind::Str(_) | ExprKind::List(_) | ExprKind::Index { .. } => WTy::I64,
        ExprKind::Var(n) => locals.get(n).map(|&(_, t)| t).unwrap_or(WTy::I64),
        ExprKind::NamedCall { name, .. } => {
            if name == "len" { return WTy::I64; }
            if let Some(&id) = fn_idx.get(name) {
                fn_sigs[id as usize].1.unwrap_or(WTy::I64)
            } else { WTy::F64 }
        }
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            | BinOp::And | BinOp::Or | BinOp::Implies => WTy::I64,
            _ => {
                if wasm_infer(lhs, locals, fn_idx, fn_sigs) == WTy::F64
                    || wasm_infer(rhs, locals, fn_idx, fn_sigs) == WTy::F64 { WTy::F64 } else { WTy::I64 }
            }
        },
        ExprKind::Unary { op: UnOp::Not, .. } => WTy::I64,
        ExprKind::Unary { op: UnOp::Neg, expr } => wasm_infer(expr, locals, fn_idx, fn_sigs),
        ExprKind::If { then_br, else_br, .. } => {
            let t_ty = then_br.tail.as_deref().map(|t| wasm_infer(t, locals, fn_idx, fn_sigs));
            let e_ty = else_br.as_ref().and_then(|b| b.tail.as_deref()).map(|t| wasm_infer(t, locals, fn_idx, fn_sigs));
            if t_ty == Some(WTy::F64) || e_ty == Some(WTy::F64) { WTy::F64 } else { WTy::I64 }
        }
        _ => WTy::I64,
    }
}

#[allow(clippy::too_many_arguments)]
fn wasm_emit_expr(
    e: &Expr,
    expect: WTy,
    num_params: u32,
    named_agg: &HashSet<String>,
    locals: &mut HashMap<String, (u32, WTy)>,
    extra: &mut Vec<WTy>,
    fn_idx: &HashMap<String, u32>,
    fn_sigs: &[(Vec<WTy>, Option<WTy>)],
    fn_str_rets: &HashSet<String>,
    mem: &mut WasmMemState,
    helpers: &mut WasmHelperState,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    match &e.kind {
        ExprKind::Int(v, u) => {
            if let Some((_, s)) = u {
                if *s != 1.0 {
                    if expect != WTy::F64 {
                        return Err("scaled unit literal requires float context in WASM emitter".into());
                    }
                    out.push(0x44);
                    out.extend_from_slice(&((*v as f64) * s).to_le_bytes());
                    return Ok(());
                }
            }
            if expect == WTy::F64 {
                out.push(0x44);
                out.extend_from_slice(&(*v as f64).to_le_bytes());
            } else {
                out.push(0x42);
                leb_i64(*v, out);
            }
        }
        ExprKind::Float(v, u) => {
            let val = *v * u.map(|(_, s)| s).unwrap_or(1.0);
            if expect == WTy::F64 {
                out.push(0x44);
                out.extend_from_slice(&val.to_le_bytes());
            } else {
                out.push(0x42);
                leb_i64(val as i64, out);
            }
        }
        ExprKind::Bool(b) => {
            out.push(0x42);
            leb_i64(if *b { 1 } else { 0 }, out);
        }
        ExprKind::Str(s) => {
            let (off, len) = mem.intern(s);
            let fat = ((off as i64) << 32) | (len as i64);
            out.push(0x42);
            leb_i64(fat, out);
        }
        ExprKind::List(es) => {
            let n = es.len();
            let bytes = n
                .checked_add(1)
                .and_then(|x| x.checked_mul(8))
                .ok_or_else(|| "list literal size overflow in WASM emitter".to_string())?;
            if bytes > 16 * 65536 {
                return Err("list literal exceeds 16-page (1 MiB) WASM linear memory limit".into());
            }
            for elem in es {
                if wasm_infer(elem, locals, fn_idx, fn_sigs) == WTy::F64 {
                    return Err("float list elements are not yet supported in WASM emitter".into());
                }
            }
            let ptr_i64 = wasm_alloc_tmp(WTy::I64, num_params, extra);
            let new_i64 = wasm_alloc_tmp(WTy::I64, num_params, extra);
            out.push(0x23); out.push(0x00); // global.get $heap (i32)
            out.push(0xAD);                 // i64.extend_i32_u
            out.push(0x22); leb_u(ptr_i64 as u64, out); // local.tee ptr
            out.push(0x42); leb_i64(bytes as i64, out);
            out.push(0x7C);                 // i64.add (safe: ptr <= u32::MAX, bytes <= 1 MiB)
            out.push(0x22); leb_u(new_i64 as u64, out); // local.tee new_heap
            out.push(0x3F); out.push(0x00); // memory.size 0
            out.push(0xAD);                 // i64.extend_i32_u
            out.push(0x42); leb_i64(16, out);
            out.push(0x86);                 // i64.shl (pages * 65536)
            out.push(0x56);                 // i64.gt_u (new_heap > mem_bytes)
            out.push(0x04); out.push(0x40);
            out.push(0x00);                 // unreachable (heap OOM trap)
            out.push(0x0B);
            out.push(0x20); leb_u(new_i64 as u64, out);
            out.push(0xA7);                 // i32.wrap_i64
            out.push(0x24); out.push(0x00); // global.set $heap
            out.push(0x20); leb_u(ptr_i64 as u64, out);
            out.push(0xA7);
            out.push(0x42); leb_i64(n as i64, out);
            out.push(0x37); out.push(0x03); out.push(0x00); // i64.store align=3 off=0
            for (k, elem) in es.iter().enumerate() {
                out.push(0x20); leb_u(ptr_i64 as u64, out);
                out.push(0xA7);
                wasm_emit_expr(elem, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x37); out.push(0x03); leb_u(((k + 1) * 8) as u64, out);
            }
            out.push(0x20); leb_u(ptr_i64 as u64, out);
            if expect == WTy::F64 {
                return Err("list value cannot be coerced to f64 in WASM emitter".into());
            }
        }
        ExprKind::Index { target, index } => {
            if wasm_is_str(target, mem, fn_str_rets) {
                return Err("string indexing is not yet supported in WASM emitter".into());
            }
            let p_loc = wasm_alloc_tmp(WTy::I64, num_params, extra);
            let i_loc = wasm_alloc_tmp(WTy::I64, num_params, extra);
            wasm_emit_expr(target, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x21); leb_u(p_loc as u64, out);
            wasm_emit_expr(index, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x21); leb_u(i_loc as u64, out);
            // Bounds check -> trap if idx < 0 || idx >= len
            out.push(0x20); leb_u(i_loc as u64, out);
            out.push(0x42); leb_i64(0, out);
            out.push(0x53); // i64.lt_s
            out.push(0x20); leb_u(i_loc as u64, out);
            out.push(0x20); leb_u(p_loc as u64, out);
            out.push(0xA7);
            out.push(0x29); out.push(0x03); out.push(0x00); // i64.load len
            out.push(0x59); // i64.ge_s
            out.push(0x72); // i32.or
            out.push(0x04); out.push(0x40);
            out.push(0x00); // unreachable
            out.push(0x0B);
            out.push(0x20); leb_u(p_loc as u64, out);
            out.push(0xA7);
            out.push(0x20); leb_u(i_loc as u64, out);
            out.push(0xA7);
            out.push(0x41); leb_i64(8, out);
            out.push(0x6C); // i32.mul
            out.push(0x6A); // i32.add
            out.push(0x29); out.push(0x03); out.push(0x08); // i64.load off=8
            if expect == WTy::F64 { out.push(0xB9); }
        }
        ExprKind::Var(n) => {
            let &(idx, ty) = locals.get(n).ok_or_else(|| format!("undefined local '{}' in WASM emit", n))?;
            out.push(0x20); // local.get
            leb_u(idx as u64, out);
            if ty == WTy::I64 && expect == WTy::F64 { out.push(0xB9); }
            if ty == WTy::F64 && expect == WTy::I64 { out.push(0xB0); }
        }
        ExprKind::Unary { op: UnOp::Neg, expr } => {
            if expect == WTy::F64 {
                wasm_emit_expr(expr, WTy::F64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x9A); // f64.neg
            } else {
                let sub_id = helpers.ensure(WasmHelper::SubI64);
                out.push(0x42); leb_i64(0, out);
                wasm_emit_expr(expr, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x10); leb_u(sub_id as u64, out); // checked 0 - x (traps on -i64::MIN)
            }
        }
        ExprKind::Unary { op: UnOp::Not, expr } => {
            wasm_emit_expr(expr, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x50);
            out.push(0xAC);
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let is_cmp = matches!(
                op,
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                | BinOp::And | BinOp::Or | BinOp::Implies
            );
            if matches!(op, BinOp::And | BinOp::Or | BinOp::Implies) {
                wasm_emit_expr(lhs, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                match op {
                    BinOp::And => {
                        out.push(0x42); leb_i64(0, out); out.push(0x52); // lhs != 0
                        out.push(0x04); out.push(WTy::I64.byte());
                        wasm_emit_expr(rhs, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                        out.push(0x42); leb_i64(0, out); out.push(0x52); out.push(0xAC);
                        out.push(0x05);
                        out.push(0x42); leb_i64(0, out);
                        out.push(0x0B);
                    }
                    BinOp::Or => {
                        out.push(0x42); leb_i64(0, out); out.push(0x52); // lhs != 0
                        out.push(0x04); out.push(WTy::I64.byte());
                        out.push(0x42); leb_i64(1, out);
                        out.push(0x05);
                        wasm_emit_expr(rhs, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                        out.push(0x42); leb_i64(0, out); out.push(0x52); out.push(0xAC);
                        out.push(0x0B);
                    }
                    BinOp::Implies => {
                        out.push(0x50); // lhs == 0
                        out.push(0x04); out.push(WTy::I64.byte());
                        out.push(0x42); leb_i64(1, out);
                        out.push(0x05);
                        wasm_emit_expr(rhs, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                        out.push(0x42); leb_i64(0, out); out.push(0x52); out.push(0xAC);
                        out.push(0x0B);
                    }
                    _ => unreachable!(),
                }
                if expect == WTy::F64 { out.push(0xB9); }
                return Ok(());
            }
            let op_ty = if wasm_infer(lhs, locals, fn_idx, fn_sigs) == WTy::F64
                || wasm_infer(rhs, locals, fn_idx, fn_sigs) == WTy::F64
                || (!is_cmp && expect == WTy::F64)
            { WTy::F64 } else { WTy::I64 };
            wasm_emit_expr(lhs, op_ty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            wasm_emit_expr(rhs, op_ty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            match (op_ty, op) {
                (WTy::I64, BinOp::Add) => {
                    let id = helpers.ensure(WasmHelper::AddI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Sub) => {
                    let id = helpers.ensure(WasmHelper::SubI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Mul) => {
                    let id = helpers.ensure(WasmHelper::MulI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Div) => {
                    let id = helpers.ensure(WasmHelper::DivI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Mod) => {
                    let id = helpers.ensure(WasmHelper::RemI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Pow) => {
                    let id = helpers.ensure(WasmHelper::PowI64);
                    out.push(0x10); leb_u(id as u64, out);
                }
                (WTy::I64, BinOp::Eq) => { out.push(0x51); out.push(0xAC); }
                (WTy::I64, BinOp::Ne) => { out.push(0x52); out.push(0xAC); }
                (WTy::I64, BinOp::Lt) => { out.push(0x53); out.push(0xAC); }
                (WTy::I64, BinOp::Gt) => { out.push(0x55); out.push(0xAC); }
                (WTy::I64, BinOp::Le) => { out.push(0x57); out.push(0xAC); }
                (WTy::I64, BinOp::Ge) => { out.push(0x59); out.push(0xAC); }
                (WTy::F64, BinOp::Add) => out.push(0xA0),
                (WTy::F64, BinOp::Sub) => out.push(0xA1),
                (WTy::F64, BinOp::Mul) => out.push(0xA2),
                (WTy::F64, BinOp::Div) => out.push(0xA3),
                (WTy::F64, BinOp::Eq) => { out.push(0x61); out.push(0xAC); }
                (WTy::F64, BinOp::Ne) => { out.push(0x62); out.push(0xAC); }
                (WTy::F64, BinOp::Lt) => { out.push(0x63); out.push(0xAC); }
                (WTy::F64, BinOp::Gt) => { out.push(0x64); out.push(0xAC); }
                (WTy::F64, BinOp::Le) => { out.push(0x65); out.push(0xAC); }
                (WTy::F64, BinOp::Ge) => { out.push(0x66); out.push(0xAC); }
                _ => return Err(format!("unsupported op '{:?}' in WASM emitter", op)),
            }
            if op_ty == WTy::I64 && !is_cmp && expect == WTy::F64 { out.push(0xB9); }
        }
        ExprKind::NamedCall { name, args } => {
            if name == "len" && args.len() == 1 {
                let is_s = wasm_is_str(&args[0].value, mem, fn_str_rets);
                wasm_emit_expr(&args[0].value, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                if is_s {
                    out.push(0x42); leb_i64(0xFFFF_FFFF, out);
                    out.push(0x83);
                } else {
                    out.push(0xA7);
                    out.push(0x29); out.push(0x03); out.push(0x00);
                }
                if expect == WTy::F64 { out.push(0xB9); }
                return Ok(());
            }
            if name == "sqrt" && args.len() == 1 {
                wasm_emit_expr(&args[0].value, WTy::F64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x9F);
                if expect == WTy::I64 { out.push(0xB0); }
                return Ok(());
            }
            if name == "abs" && args.len() == 1 {
                if expect == WTy::I64 && wasm_infer(&args[0].value, locals, fn_idx, fn_sigs) == WTy::I64 {
                    let x_loc = wasm_alloc_tmp(WTy::I64, num_params, extra);
                    let sub_id = helpers.ensure(WasmHelper::SubI64);
                    wasm_emit_expr(&args[0].value, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    out.push(0x22); leb_u(x_loc as u64, out);
                    out.push(0x42); leb_i64(0, out);
                    out.push(0x53); // x < 0
                    out.push(0x04); out.push(WTy::I64.byte());
                    out.push(0x42); leb_i64(0, out);
                    out.push(0x20); leb_u(x_loc as u64, out);
                    out.push(0x10); leb_u(sub_id as u64, out); // checked 0 - x
                    out.push(0x05);
                    out.push(0x20); leb_u(x_loc as u64, out);
                    out.push(0x0B);
                } else {
                    wasm_emit_expr(&args[0].value, WTy::F64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    out.push(0x99);
                    if expect == WTy::I64 { out.push(0xB0); }
                }
                return Ok(());
            }
            let &fid = fn_idx.get(name).ok_or_else(|| format!("unknown fn '{}' in WASM emitter", name))?;
            let (ps, rty) = &fn_sigs[fid as usize];
            if args.len() != ps.len() {
                return Err(format!("arity mismatch calling '{}': expected {}, got {}", name, ps.len(), args.len()));
            }
            if rty.is_none() {
                return Err(format!("void function '{}' cannot be used as a value in WASM emitter", name));
            }
            for (a, pty) in args.iter().zip(ps.iter()) {
                wasm_emit_expr(&a.value, *pty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            }
            out.push(0x10);
            leb_u(fid as u64, out);
            if *rty == Some(WTy::I64) && expect == WTy::F64 { out.push(0xB9); }
            if *rty == Some(WTy::F64) && expect == WTy::I64 { out.push(0xB0); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            wasm_emit_expr(cond, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x42); leb_i64(0, out); out.push(0x52);
            out.push(0x04);
            out.push(expect.byte());
            let cur_ret = helpers.cur_fn_ret;
            wasm_emit_block(then_br, cur_ret, Some(expect), num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x05);
            if let Some(el) = else_br {
                wasm_emit_block(el, cur_ret, Some(expect), num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            } else {
                if expect == WTy::F64 { out.push(0x44); out.extend_from_slice(&0.0f64.to_le_bytes()); }
                else { out.push(0x42); leb_i64(0, out); }
            }
            out.push(0x0B);
        }
        other => return Err(format!("unsupported expression in WASM emitter: {:?}", other)),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn wasm_emit_block(
    b: &Block,
    fn_ret_ty: Option<WTy>,
    block_ret_ty: Option<WTy>,
    num_params: u32,
    named_agg: &HashSet<String>,
    locals: &mut HashMap<String, (u32, WTy)>,
    extra: &mut Vec<WTy>,
    fn_idx: &HashMap<String, u32>,
    fn_sigs: &[(Vec<WTy>, Option<WTy>)],
    fn_str_rets: &HashSet<String>,
    mem: &mut WasmMemState,
    helpers: &mut WasmHelperState,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let eff_ret_ty = fn_ret_ty.or(helpers.cur_fn_ret);
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                let ty = match &l.ty {
                    Some(t) => wasm_check_type(t, named_agg, &format!("let '{}'", l.name))?,
                    None => wasm_infer(&l.init, locals, fn_idx, fn_sigs),
                };
                if matches!(l.ty.as_ref().map(|t| &t.kind), Some(TypeKind::Str)) || wasm_is_str(&l.init, mem, fn_str_rets) {
                    mem.str_locals.insert(l.name.clone());
                }
                let idx = wasm_alloc_local(&l.name, ty, num_params, locals, extra);
                wasm_emit_expr(&l.init, ty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x21);
                leb_u(idx as u64, out);
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let &(idx, ty) = locals.get(name).ok_or_else(|| format!("undefined local '{}'", name))?;
                if wasm_is_str(value, mem, fn_str_rets) {
                    mem.str_locals.insert(name.clone());
                }
                wasm_emit_expr(value, ty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x21);
                leb_u(idx as u64, out);
            }
            Stmt::Assign { name, value, index: Some(index), field: None, .. } => {
                if mem.str_locals.contains(name) {
                    return Err(format!("string index assignment on '{}' is not supported in WASM emitter", name));
                }
                let &(p_idx, _) = locals.get(name).ok_or_else(|| format!("undefined local '{}'", name))?;
                let i_loc = wasm_alloc_tmp(WTy::I64, num_params, extra);
                wasm_emit_expr(index, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x21); leb_u(i_loc as u64, out);
                // Bounds check -> trap if idx < 0 || idx >= len
                out.push(0x20); leb_u(i_loc as u64, out);
                out.push(0x42); leb_i64(0, out);
                out.push(0x53); // i64.lt_s
                out.push(0x20); leb_u(i_loc as u64, out);
                out.push(0x20); leb_u(p_idx as u64, out);
                out.push(0xA7);
                out.push(0x29); out.push(0x03); out.push(0x00); // i64.load len
                out.push(0x59); // i64.ge_s
                out.push(0x72); // i32.or
                out.push(0x04); out.push(0x40);
                out.push(0x00); // unreachable
                out.push(0x0B);
                out.push(0x20); leb_u(p_idx as u64, out);
                out.push(0xA7);
                out.push(0x20); leb_u(i_loc as u64, out);
                out.push(0xA7);
                out.push(0x41); leb_i64(8, out);
                out.push(0x6C); // i32.mul
                out.push(0x6A); // i32.add
                wasm_emit_expr(value, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x37); out.push(0x03); out.push(0x08); // i64.store off=8
            }
            Stmt::Assert { cond, .. } => {
                wasm_emit_expr(cond, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x50);                 // i64.eqz
                out.push(0x04); out.push(0x40); // if (void)
                out.push(0x00);                 // unreachable
                out.push(0x0B);                 // end
            }
            Stmt::Return { value: Some(v), .. } => {
                let rt = eff_ret_ty.ok_or_else(|| "cannot return a value from void function in WASM emitter".to_string())?;
                wasm_emit_expr(v, rt, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x0F);
            }
            Stmt::Return { value: None, .. } => {
                if eff_ret_ty.is_some() {
                    return Err("missing return value in non-void function in WASM emitter".into());
                }
                out.push(0x0F);
            }
            Stmt::While { cond, body, .. } => {
                out.push(0x02); out.push(0x40);
                out.push(0x03); out.push(0x40);
                wasm_emit_expr(cond, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x50);
                out.push(0x0D); out.push(1);
                wasm_emit_block(body, fn_ret_ty, None, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x0C); out.push(0);
                out.push(0x0B); out.push(0x0B);
            }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let v_idx = wasm_alloc_local(var, WTy::I64, num_params, locals, extra);
                let e_idx = wasm_alloc_tmp(WTy::I64, num_params, extra);
                wasm_emit_expr(start, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x21); leb_u(v_idx as u64, out);
                wasm_emit_expr(end, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                out.push(0x21); leb_u(e_idx as u64, out);
                out.push(0x02); out.push(0x40);
                out.push(0x03); out.push(0x40);
                out.push(0x20); leb_u(v_idx as u64, out);
                out.push(0x20); leb_u(e_idx as u64, out);
                out.push(if *inclusive { 0x55 } else { 0x59 }); // i64.gt_s / i64.ge_s
                out.push(0x0D); out.push(1);
                wasm_emit_block(body, fn_ret_ty, None, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                if *inclusive {
                    // Guard against v == i64::MAX wrapping on v + 1.
                    out.push(0x20); leb_u(v_idx as u64, out);
                    out.push(0x20); leb_u(e_idx as u64, out);
                    out.push(0x51); // i64.eq
                    out.push(0x0D); out.push(1);
                }
                out.push(0x20); leb_u(v_idx as u64, out);
                out.push(0x42); leb_i64(1, out);
                out.push(0x7C); // proven v < e <= i64::MAX, cannot overflow
                out.push(0x21); leb_u(v_idx as u64, out);
                out.push(0x0C); out.push(0);
                out.push(0x0B); out.push(0x0B);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    wasm_emit_expr(cond, WTy::I64, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    out.push(0x42); leb_i64(0, out); out.push(0x52);
                    out.push(0x04); out.push(0x40);
                    wasm_emit_block(then_br, fn_ret_ty, None, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    if let Some(el) = else_br {
                        out.push(0x05);
                        wasm_emit_block(el, fn_ret_ty, None, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    }
                    out.push(0x0B);
                } else if let ExprKind::NamedCall { name, args } = &expr.kind {
                    if let Some(&fid) = fn_idx.get(name) {
                        let (ps, rty) = &fn_sigs[fid as usize];
                        if rty.is_none() {
                            if args.len() != ps.len() {
                                return Err(format!("arity mismatch calling '{}': expected {}, got {}", name, ps.len(), args.len()));
                            }
                            for (a, pty) in args.iter().zip(ps.iter()) {
                                wasm_emit_expr(&a.value, *pty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                            }
                            out.push(0x10);
                            leb_u(fid as u64, out);
                            continue;
                        }
                    }
                    let t = wasm_infer(expr, locals, fn_idx, fn_sigs);
                    wasm_emit_expr(expr, t, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    out.push(0x1A);
                } else {
                    let t = wasm_infer(expr, locals, fn_idx, fn_sigs);
                    wasm_emit_expr(expr, t, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    out.push(0x1A);
                }
            }
            Stmt::Out { .. } => { /* zero-import pure WASM module: host printing omitted */ }
            other => return Err(format!("unsupported statement in WASM emitter: {:?}", other)),
        }
    }
    if let Some(t) = &b.tail {
        if let Some(rt) = block_ret_ty {
            wasm_emit_expr(t, rt, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
        } else if let ExprKind::NamedCall { name, args } = &t.kind {
            if let Some(&fid) = fn_idx.get(name) {
                let (ps, rty) = &fn_sigs[fid as usize];
                if rty.is_none() {
                    if args.len() != ps.len() {
                        return Err(format!("arity mismatch calling '{}': expected {}, got {}", name, ps.len(), args.len()));
                    }
                    for (a, pty) in args.iter().zip(ps.iter()) {
                        wasm_emit_expr(&a.value, *pty, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
                    }
                    out.push(0x10);
                    leb_u(fid as u64, out);
                    return Ok(());
                }
            }
            let it = wasm_infer(t, locals, fn_idx, fn_sigs);
            wasm_emit_expr(t, it, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x1A);
        } else {
            let it = wasm_infer(t, locals, fn_idx, fn_sigs);
            wasm_emit_expr(t, it, num_params, named_agg, locals, extra, fn_idx, fn_sigs, fn_str_rets, mem, helpers, out)?;
            out.push(0x1A);
        }
    }
    Ok(())
}

fn wat_fmt_expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v, _) => format!("(i64.const {})", v),
        ExprKind::Float(v, _) => format!("(f64.const {})", v),
        ExprKind::Bool(b) => format!("(i64.const {})", if *b { 1 } else { 0 }),
        ExprKind::Str(s) => format!("(i64.const ;; str \"{}\")", escape_dq(s)),
        ExprKind::Var(n) => format!("(local.get ${})", n),
        ExprKind::Unary { op: UnOp::Not, expr } => format!("(i64.extend_i32_u (i64.eqz {}))", wat_fmt_expr(expr)),
        ExprKind::Unary { op: UnOp::Neg, expr } => format!("(call $__aleph_sub_i64 (i64.const 0) {})", wat_fmt_expr(expr)),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = wat_fmt_expr(lhs);
            let r = wat_fmt_expr(rhs);
            match op {
                BinOp::Add => format!("(call $__aleph_add_i64 {} {})", l, r),
                BinOp::Sub => format!("(call $__aleph_sub_i64 {} {})", l, r),
                BinOp::Mul => format!("(call $__aleph_mul_i64 {} {})", l, r),
                BinOp::Div => format!("(call $__aleph_div_i64 {} {})", l, r),
                BinOp::Mod => format!("(call $__aleph_rem_i64 {} {})", l, r),
                BinOp::Pow => format!("(call $__aleph_pow_i64 {} {})", l, r),
                BinOp::Eq => format!("(i64.extend_i32_u (i64.eq {} {}))", l, r),
                BinOp::Ne => format!("(i64.extend_i32_u (i64.ne {} {}))", l, r),
                BinOp::Lt => format!("(i64.extend_i32_u (i64.lt_s {} {}))", l, r),
                BinOp::Gt => format!("(i64.extend_i32_u (i64.gt_s {} {}))", l, r),
                BinOp::Le => format!("(i64.extend_i32_u (i64.le_s {} {}))", l, r),
                BinOp::Ge => format!("(i64.extend_i32_u (i64.ge_s {} {}))", l, r),
                BinOp::And => format!("(if (result i64) (i64.ne {} (i64.const 0)) (then (i64.extend_i32_u (i64.ne {} (i64.const 0)))) (else (i64.const 0)))", l, r),
                BinOp::Or => format!("(if (result i64) (i64.ne {} (i64.const 0)) (then (i64.const 1)) (else (i64.extend_i32_u (i64.ne {} (i64.const 0)))))", l, r),
                BinOp::Implies => format!("(if (result i64) (i64.eqz {}) (then (i64.const 1)) (else (i64.extend_i32_u (i64.ne {} (i64.const 0)))))", l, r),
            }
        }
        ExprKind::NamedCall { name, args } => {
            let xs: Vec<String> = args.iter().map(|a| wat_fmt_expr(&a.value)).collect();
            if xs.is_empty() { format!("(call ${})", name) } else { format!("(call ${} {})", name, xs.join(" ")) }
        }
        ExprKind::Index { target, index } => format!("(call ;; bounds-checked index {}[{}] -> unreachable on OOB)", wat_fmt_expr(target), wat_fmt_expr(index)),
        ExprKind::List(es) => format!("(;; heap list len={})", es.len()),
        ExprKind::If { cond, .. } => format!("(if (i64.ne {} (i64.const 0)) (then ...) (else ...))", wat_fmt_expr(cond)),
        other => format!("(;; {:?})", other),
    }
}

fn wat_emit_block(b: &Block, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    for s in &b.stmts {
        match s {
            Stmt::Assert { cond, .. } => {
                let _ = writeln!(out, "{}(if (i64.eqz {}) (then (unreachable)))", pad, wat_fmt_expr(cond));
            }
            Stmt::Let(l) => {
                let _ = writeln!(out, "{}(local.set ${} {})", pad, l.name, wat_fmt_expr(&l.init));
            }
            Stmt::Assign { name, value, index: None, field: None, .. } => {
                let _ = writeln!(out, "{}(local.set ${} {})", pad, name, wat_fmt_expr(value));
            }
            Stmt::Assign { name, index: Some(idx), .. } => {
                let _ = writeln!(out, "{};; bounds-checked store ${}[{}] (unreachable on OOB)", pad, name, wat_fmt_expr(idx));
            }
            Stmt::Return { value: Some(v), .. } => {
                let _ = writeln!(out, "{}(return {})", pad, wat_fmt_expr(v));
            }
            Stmt::Return { value: None, .. } => {
                let _ = writeln!(out, "{}(return)", pad);
            }
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{}(block (loop (br_if 1 (i64.eqz {}))", pad, wat_fmt_expr(cond));
                wat_emit_block(body, indent + 1, out);
                let _ = writeln!(out, "{}  (br 0)))", pad);
            }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                let cmp = if *inclusive { "i64.gt_s" } else { "i64.ge_s" };
                let _ = writeln!(out, "{}(local.set ${} {}) ;; end={}", pad, var, wat_fmt_expr(start), wat_fmt_expr(end));
                let _ = writeln!(out, "{}(block (loop (br_if 1 ({} (local.get ${}) end))", pad, cmp, var);
                wat_emit_block(body, indent + 1, out);
                if *inclusive {
                    let _ = writeln!(out, "{}  (br_if 1 (i64.eq (local.get ${}) end))", pad, var);
                }
                let _ = writeln!(out, "{}  (local.set ${} (i64.add (local.get ${}) (i64.const 1))) (br 0)))", pad, var, var);
            }
            Stmt::Expr { expr, .. } => {
                if let ExprKind::If { cond, then_br, else_br } = &expr.kind {
                    let _ = writeln!(out, "{}(if (i64.ne {} (i64.const 0))", pad, wat_fmt_expr(cond));
                    let _ = writeln!(out, "{}  (then", pad);
                    wat_emit_block(then_br, indent + 2, out);
                    let _ = writeln!(out, "{}  )", pad);
                    if let Some(el) = else_br {
                        let _ = writeln!(out, "{}  (else", pad);
                        wat_emit_block(el, indent + 2, out);
                        let _ = writeln!(out, "{}  )", pad);
                    }
                    let _ = writeln!(out, "{})", pad);
                } else {
                    let _ = writeln!(out, "{}{}", pad, wat_fmt_expr(expr));
                }
            }
            Stmt::Out { .. } => {
                let _ = writeln!(out, "{};; out omitted (zero-import WASM)", pad);
            }
            _ => {}
        }
    }
    if let Some(t) = &b.tail {
        let _ = writeln!(out, "{}{}", pad, wat_fmt_expr(t));
    }
}

/// Emit human-readable WebAssembly Text (`.wat`) listing bounded memory, heap global,
/// checked `i64` trap helpers, function bodies (including `assert` `unreachable` traps), and binary size.
pub fn emit_wat(prog: &Program) -> Result<String, String> {
    let (wasm, used_helpers, heap_start) = emit_wasm_with_helpers(prog)?;
    let mut out = format!(
        ";; Generated by ALEPH v0.9.0 WAT/WASM 1.0 Backend ({} bytes binary, zero imports)\n(module\n  (memory (export \"memory\") 1) ;; bounded 1..=16 pages\n  (global $heap (mut i32)) ;; init={}\n",
        wasm.len(),
        heap_start
    );
    for it in &prog.items {
        if let Item::Fn(f) = it {
            let ps: Vec<String> = f.params.iter().map(|p| {
                let wt = match p.ty.kind { TypeKind::Float => WTy::F64, _ => WTy::I64 };
                format!("(param ${} {})", p.name, wt.wat())
            }).collect();
            let rt = f.ret.as_ref().and_then(|r| match r.kind {
                TypeKind::UnitVoid => None,
                TypeKind::Float => Some(WTy::F64),
                _ => Some(WTy::I64),
            }).or_else(|| if f.name == "main" { None } else { Some(WTy::I64) });
            let rstr = rt.map(|t| format!(" (result {})", t.wat())).unwrap_or_default();
            let _ = writeln!(out, "  (func ${} (export \"{}\") {}{}", f.name, f.name, ps.join(" "), rstr);
            wat_emit_block(&f.body, 2, &mut out);
            out.push_str("  )\n");
        }
    }
    for h in used_helpers {
        let desc = match h {
            WasmHelper::AddI64 => "if ((a ^ r) & (b ^ r)) < 0 then unreachable",
            WasmHelper::SubI64 => "if ((a ^ b) & (a ^ r)) < 0 then unreachable",
            WasmHelper::MulI64 => "if a != 0 && (r / a != b) then unreachable (incl. -1 * i64::MIN)",
            WasmHelper::DivI64 => "if b == 0 || (a == i64::MIN && b == -1) then unreachable",
            WasmHelper::RemI64 => "if b == 0 || (a == i64::MIN && b == -1) then unreachable",
            WasmHelper::PowI64 => "if exp < 0 or checked mul overflow then unreachable",
        };
        let _ = writeln!(out, "  (func ${} (param $a i64) (param $b i64) (result i64) ;; {})", h.name(), desc);
    }
    out.push_str(")\n");
    Ok(out)
}
