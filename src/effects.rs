//! ALEPH v0.8.0 Static Transitive Effect System & Compact AI Grammar Card.
//!
//! Infers sound conservative effects per function across the full call graph:
//! - `pure` : referentially transparent (local `let mut` allowed; no external effects)
//! - `io`   : console output (`out`, `print`, `println`)
//! - `fs`   : sandboxed filesystem access (`fs_*`)
//! - `net`  : HTTP / WebSocket protocol helpers (`http_*`, `ws_*`)
//! - `conc` : channels & parallel execution (`chan_*`, `par_*`)
//! - `mut`  : shared/handle state mutation (`db_insert`, `db_delete`, `qt_insert`, `bloom_insert`, `lru_put`)
//! - `hole` : invokes incomplete `hole(...)` placeholder
//!
//! Zero external dependencies; exposes JSON reports, `--require-pure` enforcement (`E218`),
//! and the concise v0.8.0 Grammar Card (`aleph spec` / `aleph://spec/grammar`).

use crate::ast::*;
use crate::json::Json;
use crate::span::{Diagnostic, Span};
use std::collections::{BTreeMap, BTreeSet};

pub const EFF_IO: u8 = 1 << 0;
pub const EFF_FS: u8 = 1 << 1;
pub const EFF_NET: u8 = 1 << 2;
pub const EFF_CONC: u8 = 1 << 3;
pub const EFF_MUT: u8 = 1 << 4;
pub const EFF_HOLE: u8 = 1 << 5;
pub const EFF_AGENT: u8 = 1 << 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EffectSet(pub u8);

impl EffectSet {
    pub const PURE: Self = Self(0);

    pub fn is_pure(self) -> bool {
        self.0 == 0
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn names(self) -> Vec<&'static str> {
        if self.0 == 0 {
            return vec!["pure"];
        }
        let mut out = Vec::new();
        if self.0 & EFF_IO != 0 { out.push("io"); }
        if self.0 & EFF_FS != 0 { out.push("fs"); }
        if self.0 & EFF_NET != 0 { out.push("net"); }
        if self.0 & EFF_CONC != 0 { out.push("conc"); }
        if self.0 & EFF_MUT != 0 { out.push("mut"); }
        if self.0 & EFF_HOLE != 0 { out.push("hole"); }
        if self.0 & EFF_AGENT != 0 { out.push("agent"); }
        out
    }

    pub fn format(self) -> String {
        self.names().join(", ")
    }

    pub fn to_json(self) -> Json {
        Json::Arr(self.names().into_iter().map(Json::s).collect())
    }
}

fn builtin_effect(name: &str) -> EffectSet {
    match name {
        "print" | "println" => EffectSet(EFF_IO),
        "hole" => EffectSet(EFF_HOLE),
        "fs_read" | "fs_write" | "fs_list" | "fs_delete" | "fs_exists" => EffectSet(EFF_FS),
        "http_parse_req" | "http_format_resp" | "ws_accept_key" | "ws_encode_hex" | "ws_decode_hex" => {
            EffectSet(EFF_NET)
        }
        "chan_new" | "chan_send" | "chan_recv" | "par_apply" | "par_map" => EffectSet(EFF_CONC),
        "db_insert" | "db_delete" | "qt_insert" | "bloom_insert" | "lru_put" => EffectSet(EFF_MUT),
        "ctx_new" | "ctx_put" | "ctx_get" | "ctx_tokens" | "ctx_compact"
        | "tool_call" | "validate_schema" | "json_repair" => EffectSet(EFF_AGENT),
        _ => EffectSet::PURE,
    }
}

fn collect_block_effects(
    b: &Block,
    direct: &mut EffectSet,
    callees: &mut BTreeSet<String>,
) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_expr_effects(&l.init, direct, callees),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index {
                    collect_expr_effects(i, direct, callees);
                }
                collect_expr_effects(value, direct, callees);
            }
            Stmt::Out { value, .. } => {
                *direct = direct.union(EffectSet(EFF_IO));
                collect_expr_effects(value, direct, callees);
            }
            Stmt::Return { value: Some(v), .. } => collect_expr_effects(v, direct, callees),
            Stmt::Assert { cond, .. } => collect_expr_effects(cond, direct, callees),
            Stmt::For { start, end, body, .. } => {
                collect_expr_effects(start, direct, callees);
                collect_expr_effects(end, direct, callees);
                collect_block_effects(body, direct, callees);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_effects(cond, direct, callees);
                collect_block_effects(body, direct, callees);
            }
            Stmt::Expr { expr, .. } => collect_expr_effects(expr, direct, callees),
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_effects(t, direct, callees);
    }
}

fn collect_expr_effects(
    e: &Expr,
    direct: &mut EffectSet,
    callees: &mut BTreeSet<String>,
) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            *direct = direct.union(builtin_effect(name));
            callees.insert(name.clone());
            for a in args {
                collect_expr_effects(&a.value, direct, callees);
            }
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => {
            collect_expr_effects(expr, direct, callees);
        }
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::Range(lhs, rhs)
        | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_expr_effects(lhs, direct, callees);
            collect_expr_effects(rhs, direct, callees);
        }
        ExprKind::List(es) | ExprKind::Tuple(es) => {
            for x in es {
                collect_expr_effects(x, direct, callees);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_effects(k, direct, callees);
                collect_expr_effects(v, direct, callees);
            }
        }
        ExprKind::StructInit { fields, .. } => {
            for (_, v) in fields {
                collect_expr_effects(v, direct, callees);
            }
        }
        ExprKind::VariantInit { args, .. } => {
            for a in args {
                collect_expr_effects(a, direct, callees);
            }
        }
        ExprKind::Field { target, .. } => collect_expr_effects(target, direct, callees),
        ExprKind::Index { target, index } => {
            collect_expr_effects(target, direct, callees);
            collect_expr_effects(index, direct, callees);
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_effects(cond, direct, callees);
            collect_block_effects(then_br, direct, callees);
            if let Some(el) = else_br {
                collect_block_effects(el, direct, callees);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_effects(scrutinee, direct, callees);
            for arm in arms {
                collect_expr_effects(&arm.body, direct, callees);
            }
        }
        ExprKind::Block(b) => collect_block_effects(b, direct, callees),
        _ => {}
    }
}

/// Infer transitive effects for every `fn` in `prog` via monotonic fixed-point propagation.
pub fn infer_effects(prog: &Program) -> BTreeMap<String, EffectSet> {
    let mut effects: BTreeMap<String, EffectSet> = BTreeMap::new();
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut direct = EffectSet::PURE;
            let mut callees = BTreeSet::new();
            collect_block_effects(&f.body, &mut direct, &mut callees);
            effects.insert(f.name.clone(), direct);
            graph.insert(f.name.clone(), callees);
        }
    }

    // Fixed-point propagation across call graph (terminates in <= |V| passes).
    let names: Vec<String> = graph.keys().cloned().collect();
    loop {
        let mut changed = false;
        for name in &names {
            let mut cur = effects.get(name).copied().unwrap_or(EffectSet::PURE);
            if let Some(callees) = graph.get(name) {
                for c in callees {
                    if let Some(&ce) = effects.get(c) {
                        cur = cur.union(ce);
                    }
                }
            }
            if let Some(slot) = effects.get_mut(name) {
                if slot.0 != cur.0 {
                    *slot = cur;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    effects
}

/// Return `Json::Obj` mapping each function name to its array of effect tags.
pub fn effects_to_json(prog: &Program) -> Json {
    let map = infer_effects(prog);
    let entries: Vec<(String, Json)> = map.into_iter().map(|(k, v)| (k, v.to_json())).collect();
    Json::Obj(entries)
}

/// Enforce that every named function in `require_pure` has `EffectSet::PURE` (emits `E218`).
pub fn check_require_pure(prog: &Program, require_pure: &[String]) -> Vec<Diagnostic> {
    let map = infer_effects(prog);
    let mut fn_spans: BTreeMap<String, Span> = BTreeMap::new();
    for it in &prog.items {
        if let Item::Fn(f) = it {
            fn_spans.insert(f.name.clone(), f.span);
        }
    }
    let mut diags = Vec::new();
    for name in require_pure {
        let span = fn_spans.get(name).copied().unwrap_or_default();
        match map.get(name).copied() {
            None => {
                diags.push(
                    Diagnostic::error("E218", span, format!("pure check: unknown function '{}'", name))
                        .with_hint("Ensure the function name matches a declared `fn` in the module."),
                );
            }
            Some(eff) if !eff.is_pure() => {
                diags.push(
                    Diagnostic::error(
                        "E218",
                        span,
                        format!("function '{}' violates purity requirement (inferred effects: {})", name, eff.format()),
                    )
                    .with_hint("Remove impure builtins/calls (`out`, `fs_*`, `http_*`, `ws_*`, `chan_*`, `db_insert`, `hole`) or keep them outside pure helpers."),
                );
            }
            Some(_) => {}
        }
    }
    diags
}

/// Compact v0.8.0 Grammar & Capability Card designed to fit cleanly in any AI agent context window.
pub const GRAMMAR_CARD_V08: &str = r#"# ALEPH v0.8.0 Compact Grammar Card (Zero-Dep, <2 MB)

## Declarations & Modules
- `import "sub/mod"` | `import "sub/mod" as alias`  (sandboxed relative path; `E301` cycle, `E302` escape)
- `struct Vec2 { x: float m, y: float m }`
- `enum Shape { Point, Circle(float), Rect(float, float) }`
- `fn name(p: int[1..100], q: own int) -> Result<int, str> pre p > 0 post result >= 0 { ... }`
- `prove thm(x: float[-5..5]) { x * x >= 0 }`

## Types, Units & Refinements
- Primitives: `int` (checked i64 + BigInt), `float`, `bool`, `str`, `()`
- Generic/compound: `list<T>`, `map<K, V>`, `Option<T>`, `Result<T, E>`, `(T1, T2)`
- Units: `m`, `s`, `kg`, `rad`, `px`, `norm`, `Hz`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`
- Refinements: `int[lo..hi]`, `float[0..]`, `float kg { m >= 0 }`
- Affine ownership: `own T` (single-use across branches, no move in loops -> `E204`)

## Expressions & Control Flow
- Struct init/access/mutate: `let mut p = Vec2 { x: 1.0m, y: 2.0m }`, `p.x += 1.0m`
- Enum/Option/Result + `?`: `Some(v)`, `None`, `Ok(v)`, `Err(e)`, `let x = fallible()?` (`E215`)
- Exhaustive `match` (`E214`): `match s { Shape::Point => 0, Shape::Circle(r) => r, Shape::Rect(w, h) => w * h }`
- Maps/tuples/UFCS: `{"k": 1}`, `map{}`, `t.0`, `scores.has("k")`, `scores.get("k", -1)`
- Loops & output: `for i in 0..n inv P { ... }`, `for i in 0..=n { ... }`, `while c { ... }`, `out expr`
- Holes: `hole("name")` marks incomplete expression for agent refinement (`--json` lists holes + types)

## Static Transitive Effects (`aleph effects` / `aleph_effects`)
- Tags: `pure` (local `let mut` allowed), `io`, `fs`, `net`, `conc`, `mut`, `hole`
- Gate: `aleph effects file.al --require-pure fn1,fn2` (`E218` on violation)

## 12 VM-Wired Stdlib Domains
- Codecs: `cbor_{encode,decode}_hex`, `msgpack_{encode,decode}_hex`, `proto_{encode,decode}_hex`, `json_{encode,decode}`, `base64_encode`
- Data: `db_{new,insert,select,count,delete}`, `qt_{new,insert,query,nearest}`, `pmap_{new,set,get,len}`, `bloom_{new,insert,check}`, `lru_{new,put,get,len}`
- ML/Conc: `relu`, `sigmoid`, `gelu`, `softmax`, `argmax`, `dot`, `cosine_sim`, `layer_norm`, `matmul_flat`, `dense_forward`, `conv1d`, `chan_{new,send,recv}`, `par_apply`
- Net/FS/Pkg: `http_{parse_req,format_resp}`, `ws_{accept_key,encode_hex,decode_hex}`, `fs_{read,write,list}` (`ALEPH_FS_ROOT`), `pkg_{digest,verify_digest}`

## Tooling & Multi-Target Emit
- CLI: `check --json`, `prove`, `infer`, `effects`, `spec`, `cert`, `cert-verify`, `refine`, `fuzz`, `repl`, `lsp`, `mcp`, `pack`/`unpack` (`@ALC1`), `ir` (`@IR1`), `audit`
- Emit: `c` (C11 checked; rejects unsupported aggregates cleanly), `rust` (2021), `wasm`/`wat` (linear memory strings/lists/OOB trap), `python`, `ts`
"#;
