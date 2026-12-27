//! ALEPH Phase 3 — Universal Shared Intermediate Representation (`IR1`).
//! Single canonical, deterministic, compact, AI-native representation connecting:
//! - AST (`crate::ast::Program`) -> `lower_program`
//! - Mathematics Engine (`crate::math::discrete_adv::Graph` for dep-graph analysis)
//! - Logic Engine (`crate::logic::propositional` for precondition/constraint SAT checks)
//! - Optimizer & validator (`optimize_and_validate`: ground constant folding + dead/contradictory spec warnings)
//! - Canonical AI wire format (`emit_compact` <-> `parse_compact`, lossless structural round-trip)

use crate::ast::*;
use crate::logic::propositional::{check_sat, Prop, SatResult};
use crate::math::discrete_adv::Graph;
use std::collections::{BTreeMap, BTreeSet};

pub const IR_VERSION: &str = "IR1";

#[derive(Debug, Clone, PartialEq)]
pub struct IrProgram {
    pub version: String,
    pub items: Vec<IrItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrItem {
    TypeAlias { name: String, ty: IrType },
    Global { mutable: bool, is_out: bool, name: String, ty: Option<IrType>, init: IrNode },
    Fn(IrFn),
    Prove(IrProve),
    Domain(IrDomain),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrType {
    pub name: String, // "int", "float", "bool", "str", "void", "any", "list", or named
    pub elem: Option<Box<IrType>>,
    pub unit: Option<String>,
    pub owned: bool,
    pub refine: Option<IrRefine>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrRefine {
    Range(Box<IrNode>, Box<IrNode>),
    Pred(String, Box<IrNode>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrParam {
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrFn {
    pub is_pub: bool,
    pub is_out: bool,
    pub name: String,
    pub params: Vec<IrParam>,
    pub ret: Option<IrType>,
    pub pres: Vec<IrNode>,
    pub posts: Vec<IrNode>,
    pub decreases: Option<IrNode>,
    pub deps: Vec<String>,
    pub effects: Vec<String>,
    pub body: IrNode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrProve {
    pub name: String,
    pub params: Vec<IrParam>,
    pub pres: Vec<IrNode>,
    pub goal: IrNode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrDomain {
    pub kind: String,
    pub name: String,
    pub entries: Vec<IrDomainEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrDomainEntry {
    State { name: String, ty: Option<IrType>, init: IrNode },
    Invariant(IrNode),
    Action { name: String, params: Vec<IrParam>, body: IrNode },
    Handler { event: String, params: Vec<IrParam>, body: IrNode },
    Prop { key: String, value: IrNode },
    Node {
        name: String,
        label: Option<String>,
        args: Vec<(Option<String>, IrNode)>,
        children: Vec<IrDomainEntry>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrNode {
    Int(i64, Option<String>),
    Float(f64, Option<String>),
    Bool(bool),
    Str(String),
    Var(String),
    List(Vec<IrNode>),
    Call { name: String, args: Vec<(Option<String>, IrNode)> },
    Index { target: Box<IrNode>, index: Box<IrNode> },
    Un { op: String, expr: Box<IrNode> },
    Bin { op: String, lhs: Box<IrNode>, rhs: Box<IrNode> },
    If { cond: Box<IrNode>, then_br: Box<IrNode>, else_br: Option<Box<IrNode>> },
    Seq { stmts: Vec<IrNode>, tail: Option<Box<IrNode>> },
    Range { lo: Box<IrNode>, hi: Box<IrNode>, inclusive: bool },
    Let { mutable: bool, is_out: bool, name: String, ty: Option<IrType>, init: Box<IrNode> },
    Assign { name: String, index: Option<Box<IrNode>>, value: Box<IrNode> },
    Assert { cond: Box<IrNode>, msg: Option<String> },
    Ret(Option<Box<IrNode>>),
    Out(Box<IrNode>),
    For { var: String, start: Box<IrNode>, end: Box<IrNode>, inclusive: bool, inv: Option<Box<IrNode>>, body: Box<IrNode> },
    While { cond: Box<IrNode>, inv: Option<Box<IrNode>>, body: Box<IrNode> },
}

// ─────────────────────────── AST -> IR1 Lowering ─────────────────────────

pub fn lower_program(prog: &Program) -> IrProgram {
    let effs = crate::effects::infer_effects(prog);
    let items = prog.items.iter().map(|it| lower_item(it, &effs)).collect();
    IrProgram { version: IR_VERSION.into(), items }
}

fn lower_item(item: &Item, effs: &BTreeMap<String, crate::effects::EffectSet>) -> IrItem {
    match item {
        Item::TypeAlias(t) => IrItem::TypeAlias { name: t.name.clone(), ty: lower_type(&t.ty) },
        Item::GlobalLet(l) => IrItem::Global {
            mutable: l.mutable,
            is_out: l.is_out,
            name: l.name.clone(),
            ty: l.ty.as_ref().map(lower_type),
            init: lower_expr(&l.init),
        },
        Item::Fn(f) => {
            let body = lower_block(&f.body);
            let mut dep_set = BTreeSet::new();
            collect_calls(&body, &mut dep_set);
            let effects = effs
                .get(&f.name)
                .map(|e| e.names().into_iter().map(str::to_string).collect())
                .unwrap_or_else(|| vec!["pure".into()]);
            IrItem::Fn(IrFn {
                is_pub: f.is_pub,
                is_out: f.is_out,
                name: f.name.clone(),
                params: f.params.iter().map(lower_param).collect(),
                ret: f.ret.as_ref().map(lower_type),
                pres: f.pres.iter().map(lower_expr).collect(),
                posts: f.posts.iter().map(lower_expr).collect(),
                decreases: f.decreases.as_ref().map(lower_expr),
                deps: dep_set.into_iter().collect(),
                effects,
                body,
            })
        }
        Item::Prove(p) => IrItem::Prove(IrProve {
            name: p.name.clone(),
            params: p.params.iter().map(lower_param).collect(),
            pres: p.pres.iter().map(lower_expr).collect(),
            goal: lower_expr(&p.goal),
        }),
        Item::Domain(d) => IrItem::Domain(IrDomain {
            kind: d.kind.as_str().into(),
            name: d.name.clone(),
            entries: d.entries.iter().map(lower_domain_entry).collect(),
        }),
        Item::Struct(st) => IrItem::TypeAlias {
            name: format!("struct {}", st.name),
            ty: IrType {
                name: format!(
                    "{{{}}}",
                    st.fields
                        .iter()
                        .map(|f| format!("{}:{}", f.name, lower_type(&f.ty).name))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                elem: None,
                unit: None,
                owned: false,
                refine: None,
            },
        },
        Item::Enum(en) => IrItem::TypeAlias {
            name: format!("enum {}", en.name),
            ty: IrType {
                name: format!(
                    "{{{}}}",
                    en.variants
                        .iter()
                        .map(|v| if v.payload.is_empty() {
                            v.name.clone()
                        } else {
                            format!(
                                "{}({})",
                                v.name,
                                v.payload
                                    .iter()
                                    .map(|p| lower_type(p).name)
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("|")
                ),
                elem: None,
                unit: None,
                owned: false,
                refine: None,
            },
        },
        Item::Import(imp) => IrItem::TypeAlias {
            name: imp.alias.clone().unwrap_or_else(|| format!("import:{}", imp.path)),
            ty: IrType {
                name: format!("module({})", imp.path),
                elem: None,
                unit: None,
                owned: false,
                refine: None,
            },
        },
    }
}

fn lower_param(p: &Param) -> IrParam {
    IrParam { name: p.name.clone(), ty: lower_type(&p.ty) }
}

fn lower_type(ty: &TypeExpr) -> IrType {
    let (name, elem) = match &ty.kind {
        TypeKind::Int => ("int".into(), None),
        TypeKind::Float => ("float".into(), None),
        TypeKind::Bool => ("bool".into(), None),
        TypeKind::Str => ("str".into(), None),
        TypeKind::UnitVoid => ("void".into(), None),
        TypeKind::List(inner) => ("list".into(), Some(Box::new(lower_type(inner)))),
        TypeKind::Map(k, v) => (format!("map<{},{}>", lower_type(k).name, lower_type(v).name), None),
        TypeKind::Option(inner) => ("Option".into(), Some(Box::new(lower_type(inner)))),
        TypeKind::Result(ok, err) => (format!("Result<{},{}>", lower_type(ok).name, lower_type(err).name), None),
        TypeKind::Tuple(ts) => (
            format!("({})", ts.iter().map(|t| lower_type(t).name).collect::<Vec<_>>().join(",")),
            None,
        ),
        TypeKind::Named(n) => (n.clone(), None),
        TypeKind::Any => ("any".into(), None),
    };
    let refine = ty.refine.as_ref().map(|r| match r {
        Refine::Range(lo, hi) => IrRefine::Range(Box::new(lower_expr(lo)), Box::new(lower_expr(hi))),
        Refine::Pred(v, e) => IrRefine::Pred(v.clone(), Box::new(lower_expr(e))),
    });
    IrType {
        name,
        elem,
        unit: ty.unit.map(|u| u.to_string()),
        owned: ty.owned,
        refine,
    }
}

fn lower_domain_entry(e: &DomainEntry) -> IrDomainEntry {
    match e {
        DomainEntry::State { name, ty, init, .. } => IrDomainEntry::State {
            name: name.clone(),
            ty: ty.as_ref().map(lower_type),
            init: lower_expr(init),
        },
        DomainEntry::Invariant { cond, .. } => IrDomainEntry::Invariant(lower_expr(cond)),
        DomainEntry::Action { name, params, body, .. } => IrDomainEntry::Action {
            name: name.clone(),
            params: params.iter().map(lower_param).collect(),
            body: lower_block(body),
        },
        DomainEntry::Handler { event, params, body, .. } => IrDomainEntry::Handler {
            event: event.clone(),
            params: params.iter().map(lower_param).collect(),
            body: lower_block(body),
        },
        DomainEntry::Prop { key, value, .. } => IrDomainEntry::Prop {
            key: key.clone(),
            value: lower_expr(value),
        },
        DomainEntry::Node { name, label, args, children, .. } => IrDomainEntry::Node {
            name: name.clone(),
            label: label.clone(),
            args: args.iter().map(|a| (a.key.clone(), lower_expr(&a.value))).collect(),
            children: children.iter().map(lower_domain_entry).collect(),
        },
    }
}

fn lower_block(b: &Block) -> IrNode {
    IrNode::Seq {
        stmts: b.stmts.iter().map(lower_stmt).collect(),
        tail: b.tail.as_ref().map(|e| Box::new(lower_expr(e))),
    }
}

fn lower_stmt(s: &Stmt) -> IrNode {
    match s {
        Stmt::Let(l) => IrNode::Let {
            mutable: l.mutable,
            is_out: l.is_out,
            name: l.name.clone(),
            ty: l.ty.as_ref().map(lower_type),
            init: Box::new(lower_expr(&l.init)),
        },
        Stmt::Assign { name, index, field, value, .. } => IrNode::Assign {
            name: if let Some(f) = field { format!("{}.{}", name, f) } else { name.clone() },
            index: index.as_ref().map(|i| Box::new(lower_expr(i))),
            value: Box::new(lower_expr(value)),
        },
        Stmt::Assert { cond, msg, .. } => IrNode::Assert {
            cond: Box::new(lower_expr(cond)),
            msg: msg.clone(),
        },
        Stmt::Return { value, .. } => IrNode::Ret(value.as_ref().map(|v| Box::new(lower_expr(v)))),
        Stmt::Out { value, .. } => IrNode::Out(Box::new(lower_expr(value))),
        Stmt::For { var, start, end, inclusive, inv, body, .. } => IrNode::For {
            var: var.clone(),
            start: Box::new(lower_expr(start)),
            end: Box::new(lower_expr(end)),
            inclusive: *inclusive,
            inv: inv.as_ref().map(|i| Box::new(lower_expr(i))),
            body: Box::new(lower_block(body)),
        },
        Stmt::While { cond, inv, body, .. } => IrNode::While {
            cond: Box::new(lower_expr(cond)),
            inv: inv.as_ref().map(|i| Box::new(lower_expr(i))),
            body: Box::new(lower_block(body)),
        },
        Stmt::Expr { expr, .. } => lower_expr(expr),
    }
}

fn lower_expr(e: &Expr) -> IrNode {
    match &e.kind {
        ExprKind::Int(v, u) => IrNode::Int(*v, u.as_ref().map(|(unit, _)| unit.to_string())),
        ExprKind::Float(v, u) => IrNode::Float(*v, u.as_ref().map(|(unit, _)| unit.to_string())),
        ExprKind::Bool(b) => IrNode::Bool(*b),
        ExprKind::Str(s) => IrNode::Str(s.clone()),
        ExprKind::Var(n) => IrNode::Var(n.clone()),
        ExprKind::List(xs) => IrNode::List(xs.iter().map(lower_expr).collect()),
        ExprKind::Tuple(xs) => IrNode::Call {
            name: "__tuple".into(),
            args: xs.iter().map(|x| (None, lower_expr(x))).collect(),
        },
        ExprKind::Map(entries) => IrNode::Call {
            name: "__map".into(),
            args: entries
                .iter()
                .flat_map(|(k, v)| vec![(None, lower_expr(k)), (None, lower_expr(v))])
                .collect(),
        },
        ExprKind::StructInit { name, fields } => IrNode::Call {
            name: format!("__struct:{}", name),
            args: fields.iter().map(|(k, v)| (Some(k.clone()), lower_expr(v))).collect(),
        },
        ExprKind::VariantInit { enum_name, variant, args } => IrNode::Call {
            name: format!("{}::{}", enum_name, variant),
            args: args.iter().map(|x| (None, lower_expr(x))).collect(),
        },
        ExprKind::Field { target, name } => IrNode::Call {
            name: format!("__field:{}", name),
            args: vec![(None, lower_expr(target))],
        },
        ExprKind::Try(inner) => IrNode::Call {
            name: "__try".into(),
            args: vec![(None, lower_expr(inner))],
        },
        ExprKind::Match { scrutinee, arms } => IrNode::Call {
            name: "__match".into(),
            args: std::iter::once((None, lower_expr(scrutinee)))
                .chain(arms.iter().map(|a| (Some(format!("arm:{}", crate::printer::format_pattern_str(&a.pat))), lower_expr(&a.body))))
                .collect(),
        },
        ExprKind::NamedCall { name, args } => IrNode::Call {
            name: name.clone(),
            args: args.iter().map(|a| (a.key.clone(), lower_expr(&a.value))).collect(),
        },
        ExprKind::Index { target, index } => IrNode::Index {
            target: Box::new(lower_expr(target)),
            index: Box::new(lower_expr(index)),
        },
        ExprKind::Unary { op, expr } => IrNode::Un {
            op: match op { UnOp::Neg => "-", UnOp::Not => "!" }.into(),
            expr: Box::new(lower_expr(expr)),
        },
        ExprKind::Binary { op, lhs, rhs } => IrNode::Bin {
            op: op.as_str().into(),
            lhs: Box::new(lower_expr(lhs)),
            rhs: Box::new(lower_expr(rhs)),
        },
        ExprKind::If { cond, then_br, else_br } => IrNode::If {
            cond: Box::new(lower_expr(cond)),
            then_br: Box::new(lower_block(then_br)),
            else_br: else_br.as_ref().map(|b| Box::new(lower_block(b))),
        },
        ExprKind::Block(b) => lower_block(b),
        ExprKind::Range(a, b) => IrNode::Range {
            lo: Box::new(lower_expr(a)),
            hi: Box::new(lower_expr(b)),
            inclusive: false,
        },
        ExprKind::RangeInclusive(a, b) => IrNode::Range {
            lo: Box::new(lower_expr(a)),
            hi: Box::new(lower_expr(b)),
            inclusive: true,
        },
    }
}

fn collect_calls(n: &IrNode, out: &mut BTreeSet<String>) {
    match n {
        IrNode::Call { name, args } => {
            out.insert(name.clone());
            for (_, a) in args { collect_calls(a, out); }
        }
        IrNode::List(xs) => { for x in xs { collect_calls(x, out); } }
        IrNode::Index { target, index } => { collect_calls(target, out); collect_calls(index, out); }
        IrNode::Un { expr, .. } | IrNode::Out(expr) => collect_calls(expr, out),
        IrNode::Bin { lhs, rhs, .. } => { collect_calls(lhs, out); collect_calls(rhs, out); }
        IrNode::Range { lo, hi, .. } => { collect_calls(lo, out); collect_calls(hi, out); }
        IrNode::If { cond, then_br, else_br } => {
            collect_calls(cond, out);
            collect_calls(then_br, out);
            if let Some(e) = else_br { collect_calls(e, out); }
        }
        IrNode::Seq { stmts, tail } => {
            for s in stmts { collect_calls(s, out); }
            if let Some(t) = tail { collect_calls(t, out); }
        }
        IrNode::Let { init, .. } => collect_calls(init, out),
        IrNode::Assign { index, value, .. } => {
            if let Some(i) = index { collect_calls(i, out); }
            collect_calls(value, out);
        }
        IrNode::Assert { cond, .. } => collect_calls(cond, out),
        IrNode::Ret(v) => { if let Some(x) = v { collect_calls(x, out); } }
        IrNode::For { start, end, inv, body, .. } => {
            collect_calls(start, out);
            collect_calls(end, out);
            if let Some(i) = inv { collect_calls(i, out); }
            collect_calls(body, out);
        }
        IrNode::While { cond, inv, body } => {
            collect_calls(cond, out);
            if let Some(i) = inv { collect_calls(i, out); }
            collect_calls(body, out);
        }
        _ => {}
    }
}

// ─────────── Unified IR Optimizer & Math/Logic Validator ────────────────

#[derive(Debug, Clone)]
pub struct IrReport {
    pub optimized: IrProgram,
    pub folded_nodes: usize,
    pub scc_cycles: Vec<Vec<String>>,
    pub topo_order: Option<Vec<String>>,
    pub logic_warnings: Vec<String>,
}

/// Optimize IR via constant folding, analyze the function call graph using
/// `crate::math::discrete_adv::Graph` (Tarjan SCC & Kahn topo sort), and check
/// propositional satisfiability of precondition conjunctions via `crate::logic::propositional`.
pub fn optimize_and_validate(prog: &IrProgram) -> IrReport {
    let mut folded_nodes = 0usize;
    let mut opt_items = Vec::with_capacity(prog.items.len());
    let mut fn_names = Vec::new();
    let mut fn_idx: BTreeMap<String, usize> = BTreeMap::new();
    let mut logic_warnings = Vec::new();

    for item in &prog.items {
        if let IrItem::Fn(f) = item {
            fn_idx.insert(f.name.clone(), fn_names.len());
            fn_names.push(f.name.clone());
        }
    }

    let mut dep_graph = Graph::new(fn_names.len(), true);

    for item in &prog.items {
        match item {
            IrItem::Fn(f) => {
                if let Some(&u) = fn_idx.get(&f.name) {
                    for d in &f.deps {
                        if let Some(&v) = fn_idx.get(d) {
                            let _ = dep_graph.add_edge(u, v, 1.0);
                        }
                    }
                }
                let pres: Vec<IrNode> = f.pres.iter().map(|p| fold_node(p, &mut folded_nodes)).collect();
                let posts: Vec<IrNode> = f.posts.iter().map(|p| fold_node(p, &mut folded_nodes)).collect();
                if !pres.is_empty() {
                    if let Some(conj) = pres_to_prop(&pres) {
                        if matches!(check_sat(&conj), SatResult::Unsat) {
                            logic_warnings.push(format!("fn '{}': preconditions are propositionally UNSAT (vacuous)", f.name));
                        }
                    }
                }
                let body = fold_node(&f.body, &mut folded_nodes);
                let mut deps = BTreeSet::new();
                collect_calls(&body, &mut deps);
                opt_items.push(IrItem::Fn(IrFn {
                    body,
                    pres,
                    posts,
                    decreases: f.decreases.as_ref().map(|d| fold_node(d, &mut folded_nodes)),
                    deps: deps.into_iter().collect(),
                    ..f.clone()
                }));
            }
            IrItem::Prove(p) => {
                let pres: Vec<IrNode> = p.pres.iter().map(|x| fold_node(x, &mut folded_nodes)).collect();
                if !pres.is_empty() {
                    if let Some(conj) = pres_to_prop(&pres) {
                        if matches!(check_sat(&conj), SatResult::Unsat) {
                            logic_warnings.push(format!("prove '{}': hypotheses are propositionally UNSAT", p.name));
                        }
                    }
                }
                opt_items.push(IrItem::Prove(IrProve {
                    pres,
                    goal: fold_node(&p.goal, &mut folded_nodes),
                    ..p.clone()
                }));
            }
            IrItem::Global { mutable, is_out, name, ty, init } => {
                opt_items.push(IrItem::Global {
                    mutable: *mutable,
                    is_out: *is_out,
                    name: name.clone(),
                    ty: ty.clone(),
                    init: fold_node(init, &mut folded_nodes),
                });
            }
            other => opt_items.push(other.clone()),
        }
    }

    let sccs = dep_graph.tarjan_scc();
    let mut scc_cycles = Vec::new();
    for comp in sccs {
        let is_self = comp.len() == 1 && dep_graph.adj[comp[0]].iter().any(|&(v, _)| v == comp[0]);
        if comp.len() > 1 || is_self {
            scc_cycles.push(comp.into_iter().map(|i| fn_names[i].clone()).collect());
        }
    }
    let topo_order = dep_graph.topo_sort().map(|ord| ord.into_iter().map(|i| fn_names[i].clone()).collect());

    IrReport {
        optimized: IrProgram { version: prog.version.clone(), items: opt_items },
        folded_nodes,
        scc_cycles,
        topo_order,
        logic_warnings,
    }
}

fn pres_to_prop(pres: &[IrNode]) -> Option<Prop> {
    let mut iter = pres.iter().filter_map(node_to_prop);
    let mut acc = iter.next()?;
    for p in iter {
        acc = Prop::and(acc, p);
    }
    Some(acc)
}

fn node_to_prop(n: &IrNode) -> Option<Prop> {
    match n {
        IrNode::Bool(b) => Some(Prop::Const(*b)),
        IrNode::Var(v) => Some(Prop::var(v.clone())),
        IrNode::Un { op, expr } if op == "!" => Some(Prop::not(node_to_prop(expr)?)),
        IrNode::Bin { op, lhs, rhs } => match op.as_str() {
            "&&" => Some(Prop::and(node_to_prop(lhs)?, node_to_prop(rhs)?)),
            "||" => Some(Prop::or(node_to_prop(lhs)?, node_to_prop(rhs)?)),
            "=>" => Some(Prop::implies(node_to_prop(lhs)?, node_to_prop(rhs)?)),
            _ => None,
        },
        _ => None,
    }
}

fn fold_node(n: &IrNode, count: &mut usize) -> IrNode {
    match n {
        IrNode::Un { op, expr } => {
            let e = fold_node(expr, count);
            match (op.as_str(), &e) {
                ("-", IrNode::Int(v, None)) => { *count += 1; IrNode::Int(-v, None) }
                ("-", IrNode::Float(v, None)) => { *count += 1; IrNode::Float(-v, None) }
                ("!", IrNode::Bool(b)) => { *count += 1; IrNode::Bool(!b) }
                _ => IrNode::Un { op: op.clone(), expr: Box::new(e) },
            }
        }
        IrNode::Bin { op, lhs, rhs } => {
            let l = fold_node(lhs, count);
            let r = fold_node(rhs, count);
            match (&l, &r) {
                (IrNode::Int(a, None), IrNode::Int(b, None)) => match op.as_str() {
                    "+" => { *count += 1; return IrNode::Int(a.wrapping_add(*b), None); }
                    "-" => { *count += 1; return IrNode::Int(a.wrapping_sub(*b), None); }
                    "*" => { *count += 1; return IrNode::Int(a.wrapping_mul(*b), None); }
                    "/" if *b != 0 && a % b == 0 => { *count += 1; return IrNode::Int(a / b, None); }
                    "%" if *b != 0 => { *count += 1; return IrNode::Int(a % b, None); }
                    "==" => { *count += 1; return IrNode::Bool(a == b); }
                    "!=" => { *count += 1; return IrNode::Bool(a != b); }
                    "<" => { *count += 1; return IrNode::Bool(a < b); }
                    "<=" => { *count += 1; return IrNode::Bool(a <= b); }
                    ">" => { *count += 1; return IrNode::Bool(a > b); }
                    ">=" => { *count += 1; return IrNode::Bool(a >= b); }
                    _ => {}
                },
                (IrNode::Float(a, None), IrNode::Float(b, None)) => match op.as_str() {
                    "+" => { *count += 1; return IrNode::Float(a + b, None); }
                    "-" => { *count += 1; return IrNode::Float(a - b, None); }
                    "*" => { *count += 1; return IrNode::Float(a * b, None); }
                    "/" if *b != 0.0 => { *count += 1; return IrNode::Float(a / b, None); }
                    _ => {}
                },
                (IrNode::Bool(a), IrNode::Bool(b)) => match op.as_str() {
                    "&&" => { *count += 1; return IrNode::Bool(*a && *b); }
                    "||" => { *count += 1; return IrNode::Bool(*a || *b); }
                    "=>" => { *count += 1; return IrNode::Bool(!*a || *b); }
                    "==" => { *count += 1; return IrNode::Bool(a == b); }
                    "!=" => { *count += 1; return IrNode::Bool(a != b); }
                    _ => {}
                },
                _ => {}
            }
            IrNode::Bin { op: op.clone(), lhs: Box::new(l), rhs: Box::new(r) }
        }
        IrNode::If { cond, then_br, else_br } => {
            let c = fold_node(cond, count);
            let t = fold_node(then_br, count);
            let e = else_br.as_ref().map(|x| fold_node(x, count));
            if let IrNode::Bool(true) = c {
                *count += 1;
                return t;
            }
            if let IrNode::Bool(false) = c {
                if let Some(el) = e {
                    *count += 1;
                    return el;
                }
            }
            IrNode::If { cond: Box::new(c), then_br: Box::new(t), else_br: e.map(Box::new) }
        }
        IrNode::Seq { stmts, tail } => IrNode::Seq {
            stmts: stmts.iter().map(|s| fold_node(s, count)).collect(),
            tail: tail.as_ref().map(|t| Box::new(fold_node(t, count))),
        },
        IrNode::Call { name, args } => {
            let nargs: Vec<(Option<String>, IrNode)> =
                args.iter().map(|(k, v)| (k.clone(), fold_node(v, count))).collect();
            // Fold pure ground math engine calls if arguments are constant integers.
            if nargs.len() == 1 && nargs[0].0.is_none() {
                if let IrNode::Int(x, None) = nargs[0].1 {
                    if name == "is_prime" && x >= 0 {
                        *count += 1;
                        return IrNode::Bool(crate::math::foundational::is_prime(x as u64));
                    }
                    if name == "totient" && x >= 0 {
                        *count += 1;
                        return IrNode::Int(crate::math::foundational::totient(x as u64) as i64, None);
                    }
                }
            }
            if nargs.len() == 2 && nargs[0].0.is_none() && nargs[1].0.is_none() {
                if let (IrNode::Int(a, None), IrNode::Int(b, None)) = (&nargs[0].1, &nargs[1].1) {
                    if name == "gcd" {
                        *count += 1;
                        return IrNode::Int(crate::math::foundational::gcd_i128(*a as i128, *b as i128) as i64, None);
                    }
                }
            }
            IrNode::Call { name: name.clone(), args: nargs }
        }
        IrNode::List(xs) => IrNode::List(xs.iter().map(|x| fold_node(x, count)).collect()),
        IrNode::Index { target, index } => IrNode::Index {
            target: Box::new(fold_node(target, count)),
            index: Box::new(fold_node(index, count)),
        },
        IrNode::Range { lo, hi, inclusive } => IrNode::Range {
            lo: Box::new(fold_node(lo, count)),
            hi: Box::new(fold_node(hi, count)),
            inclusive: *inclusive,
        },
        IrNode::Let { mutable, is_out, name, ty, init } => IrNode::Let {
            mutable: *mutable,
            is_out: *is_out,
            name: name.clone(),
            ty: ty.clone(),
            init: Box::new(fold_node(init, count)),
        },
        IrNode::Assign { name, index, value } => IrNode::Assign {
            name: name.clone(),
            index: index.as_ref().map(|i| Box::new(fold_node(i, count))),
            value: Box::new(fold_node(value, count)),
        },
        IrNode::Assert { cond, msg } => IrNode::Assert {
            cond: Box::new(fold_node(cond, count)),
            msg: msg.clone(),
        },
        IrNode::Ret(v) => IrNode::Ret(v.as_ref().map(|x| Box::new(fold_node(x, count)))),
        IrNode::Out(v) => IrNode::Out(Box::new(fold_node(v, count))),
        IrNode::For { var, start, end, inclusive, inv, body } => IrNode::For {
            var: var.clone(),
            start: Box::new(fold_node(start, count)),
            end: Box::new(fold_node(end, count)),
            inclusive: *inclusive,
            inv: inv.as_ref().map(|i| Box::new(fold_node(i, count))),
            body: Box::new(fold_node(body, count)),
        },
        IrNode::While { cond, inv, body } => IrNode::While {
            cond: Box::new(fold_node(cond, count)),
            inv: inv.as_ref().map(|i| Box::new(fold_node(i, count))),
            body: Box::new(fold_node(body, count)),
        },
        other => other.clone(),
    }
}

// ─────────────── Compact S-Expression Codec (IR1 <-> Text) ───────────────

fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn opt_s(o: &Option<String>) -> String {
    match o { Some(s) => q(s), None => "_".into() }
}

fn emit_type(t: &IrType) -> String {
    let elem = match &t.elem { Some(e) => emit_type(e), None => "_".into() };
    let rf = match &t.refine {
        None => "_".into(),
        Some(IrRefine::Range(a, b)) => format!("(rng {} {})", emit_node(a), emit_node(b)),
        Some(IrRefine::Pred(v, e)) => format!("(pred {} {})", q(v), emit_node(e)),
    };
    format!("(ty {} {} {} {} {})", q(&t.name), elem, opt_s(&t.unit), if t.owned { 1 } else { 0 }, rf)
}

fn emit_opt_type(t: &Option<IrType>) -> String {
    match t { Some(x) => emit_type(x), None => "_".into() }
}

fn emit_params(ps: &[IrParam]) -> String {
    let inner: Vec<String> = ps.iter().map(|p| format!("({} {})", q(&p.name), emit_type(&p.ty))).collect();
    format!("({})", inner.join(" "))
}

fn emit_nodes(ns: &[IrNode]) -> String {
    let inner: Vec<String> = ns.iter().map(emit_node).collect();
    format!("({})", inner.join(" "))
}

fn emit_args(args: &[(Option<String>, IrNode)]) -> String {
    let inner: Vec<String> = args.iter().map(|(k, v)| format!("({} {})", opt_s(k), emit_node(v))).collect();
    format!("({})", inner.join(" "))
}

fn emit_domain_entry(e: &IrDomainEntry) -> String {
    match e {
        IrDomainEntry::State { name, ty, init } => format!("(st {} {} {})", q(name), emit_opt_type(ty), emit_node(init)),
        IrDomainEntry::Invariant(c) => format!("(inv {})", emit_node(c)),
        IrDomainEntry::Action { name, params, body } => format!("(act {} {} {})", q(name), emit_params(params), emit_node(body)),
        IrDomainEntry::Handler { event, params, body } => format!("(on {} {} {})", q(event), emit_params(params), emit_node(body)),
        IrDomainEntry::Prop { key, value } => format!("(prop {} {})", q(key), emit_node(value)),
        IrDomainEntry::Node { name, label, args, children } => {
            let cs: Vec<String> = children.iter().map(emit_domain_entry).collect();
            format!("(nd {} {} {} ({}))", q(name), opt_s(label), emit_args(args), cs.join(" "))
        }
    }
}

fn emit_node(n: &IrNode) -> String {
    match n {
        IrNode::Int(v, u) => format!("(i {} {})", v, opt_s(u)),
        IrNode::Float(v, u) => format!("(f {:?} {})", v, opt_s(u)),
        IrNode::Bool(b) => if *b { "(b 1)".into() } else { "(b 0)".into() },
        IrNode::Str(s) => format!("(s {})", q(s)),
        IrNode::Var(v) => format!("(v {})", q(v)),
        IrNode::List(xs) => format!("(ls {})", emit_nodes(xs)),
        IrNode::Call { name, args } => format!("(call {} {})", q(name), emit_args(args)),
        IrNode::Index { target, index } => format!("(idx {} {})", emit_node(target), emit_node(index)),
        IrNode::Un { op, expr } => format!("(u {} {})", q(op), emit_node(expr)),
        IrNode::Bin { op, lhs, rhs } => format!("(bin {} {} {})", q(op), emit_node(lhs), emit_node(rhs)),
        IrNode::If { cond, then_br, else_br } => {
            let el = else_br.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into());
            format!("(if {} {} {})", emit_node(cond), emit_node(then_br), el)
        }
        IrNode::Seq { stmts, tail } => {
            let t = tail.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into());
            format!("(seq {} {})", emit_nodes(stmts), t)
        }
        IrNode::Range { lo, hi, inclusive } => {
            format!("(range {} {} {})", emit_node(lo), emit_node(hi), if *inclusive { 1 } else { 0 })
        }
        IrNode::Let { mutable, is_out, name, ty, init } => format!(
            "(let {} {} {} {} {})",
            if *mutable { 1 } else { 0 },
            if *is_out { 1 } else { 0 },
            q(name),
            emit_opt_type(ty),
            emit_node(init)
        ),
        IrNode::Assign { name, index, value } => {
            let i = index.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into());
            format!("(asg {} {} {})", q(name), i, emit_node(value))
        }
        IrNode::Assert { cond, msg } => format!("(assert {} {})", emit_node(cond), opt_s(msg)),
        IrNode::Ret(v) => format!("(ret {})", v.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into())),
        IrNode::Out(v) => format!("(out {})", emit_node(v)),
        IrNode::For { var, start, end, inclusive, inv, body } => format!(
            "(for {} {} {} {} {} {})",
            q(var),
            emit_node(start),
            emit_node(end),
            if *inclusive { 1 } else { 0 },
            inv.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into()),
            emit_node(body)
        ),
        IrNode::While { cond, inv, body } => format!(
            "(while {} {} {})",
            emit_node(cond),
            inv.as_ref().map(|x| emit_node(x)).unwrap_or_else(|| "_".into()),
            emit_node(body)
        ),
    }
}

pub fn emit_compact(prog: &IrProgram) -> String {
    let mut out = format!("@{}\n", prog.version);
    for item in &prog.items {
        let line = match item {
            IrItem::TypeAlias { name, ty } => format!("(alias {} {})", q(name), emit_type(ty)),
            IrItem::Global { mutable, is_out, name, ty, init } => format!(
                "(glob {} {} {} {} {})",
                if *mutable { 1 } else { 0 },
                if *is_out { 1 } else { 0 },
                q(name),
                emit_opt_type(ty),
                emit_node(init)
            ),
            IrItem::Fn(f) => {
                let deps: Vec<String> = f.deps.iter().map(|d| q(d)).collect();
                let effs: Vec<String> = f.effects.iter().map(|e| q(e)).collect();
                format!(
                    "(fn {} {} {} {} {} {} {} {} ({}) {} ({}))",
                    if f.is_pub { 1 } else { 0 },
                    if f.is_out { 1 } else { 0 },
                    q(&f.name),
                    emit_params(&f.params),
                    emit_opt_type(&f.ret),
                    emit_nodes(&f.pres),
                    emit_nodes(&f.posts),
                    f.decreases.as_ref().map(emit_node).unwrap_or_else(|| "_".into()),
                    deps.join(" "),
                    emit_node(&f.body),
                    effs.join(" ")
                )
            }
            IrItem::Prove(p) => format!(
                "(prove {} {} {} {})",
                q(&p.name),
                emit_params(&p.params),
                emit_nodes(&p.pres),
                emit_node(&p.goal)
            ),
            IrItem::Domain(d) => {
                let es: Vec<String> = d.entries.iter().map(emit_domain_entry).collect();
                format!("(dom {} {} ({}))", q(&d.kind), q(&d.name), es.join(" "))
            }
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

// ──────────────────────── S-Expression Parser ────────────────────────────

#[derive(Debug, Clone)]
enum SExp {
    Atom(String),
    Str(String),
    List(Vec<SExp>),
}

fn parse_sexps(src: &str) -> Result<Vec<SExp>, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut i = 0usize;
    fn read_one(cs: &[char], i: &mut usize) -> Result<SExp, String> {
        while *i < cs.len() && cs[*i].is_whitespace() { *i += 1; }
        if *i >= cs.len() { return Err("unexpected EOF".into()); }
        match cs[*i] {
            '(' => {
                *i += 1;
                let mut xs = Vec::new();
                loop {
                    while *i < cs.len() && cs[*i].is_whitespace() { *i += 1; }
                    if *i >= cs.len() { return Err("unclosed '('".into()); }
                    if cs[*i] == ')' { *i += 1; break; }
                    xs.push(read_one(cs, i)?);
                }
                Ok(SExp::List(xs))
            }
            '"' => {
                *i += 1;
                let mut s = String::new();
                while *i < cs.len() {
                    let c = cs[*i];
                    *i += 1;
                    if c == '"' { return Ok(SExp::Str(s)); }
                    if c == '\\' {
                        if *i >= cs.len() { return Err("truncated escape".into()); }
                        let e = cs[*i];
                        *i += 1;
                        match e {
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            '"' => s.push('"'),
                            '\\' => s.push('\\'),
                            other => s.push(other),
                        }
                    } else {
                        s.push(c);
                    }
                }
                Err("unclosed string literal".into())
            }
            _ => {
                let start = *i;
                while *i < cs.len() && !cs[*i].is_whitespace() && cs[*i] != '(' && cs[*i] != ')' {
                    *i += 1;
                }
                Ok(SExp::Atom(cs[start..*i].iter().collect()))
            }
        }
    }
    let mut out = Vec::new();
    while i < cs.len() {
        while i < cs.len() && cs[i].is_whitespace() { i += 1; }
        if i >= cs.len() { break; }
        out.push(read_one(&cs, &mut i)?);
    }
    Ok(out)
}

fn as_list(s: &SExp) -> Result<&[SExp], String> {
    match s { SExp::List(v) => Ok(v), _ => Err("expected list".into()) }
}
fn as_str(s: &SExp) -> Result<String, String> {
    match s { SExp::Str(v) => Ok(v.clone()), _ => Err("expected string".into()) }
}
fn as_opt_str(s: &SExp) -> Result<Option<String>, String> {
    match s {
        SExp::Atom(a) if a == "_" => Ok(None),
        SExp::Str(v) => Ok(Some(v.clone())),
        _ => Err("expected string or '_'".into()),
    }
}
fn as_atom(s: &SExp) -> Result<&str, String> {
    match s { SExp::Atom(v) => Ok(v.as_str()), _ => Err("expected atom".into()) }
}
fn as_bool_bit(s: &SExp) -> Result<bool, String> {
    match as_atom(s)? { "1" => Ok(true), "0" => Ok(false), other => Err(format!("expected 0/1, got {}", other)) }
}

fn dec_type(s: &SExp) -> Result<IrType, String> {
    let xs = as_list(s)?;
    if xs.len() != 6 || as_atom(&xs[0])? != "ty" { return Err("invalid ty form".into()); }
    let elem = match &xs[2] {
        SExp::Atom(a) if a == "_" => None,
        other => Some(Box::new(dec_type(other)?)),
    };
    let refine = match &xs[5] {
        SExp::Atom(a) if a == "_" => None,
        other => {
            let rx = as_list(other)?;
            match as_atom(&rx[0])? {
                "rng" => Some(IrRefine::Range(Box::new(dec_node(&rx[1])?), Box::new(dec_node(&rx[2])?))),
                "pred" => Some(IrRefine::Pred(as_str(&rx[1])?, Box::new(dec_node(&rx[2])?))),
                _ => return Err("invalid refine form".into()),
            }
        }
    };
    Ok(IrType {
        name: as_str(&xs[1])?,
        elem,
        unit: as_opt_str(&xs[3])?,
        owned: as_bool_bit(&xs[4])?,
        refine,
    })
}

fn dec_opt_type(s: &SExp) -> Result<Option<IrType>, String> {
    match s { SExp::Atom(a) if a == "_" => Ok(None), other => Ok(Some(dec_type(other)?)) }
}

fn dec_params(s: &SExp) -> Result<Vec<IrParam>, String> {
    let mut out = Vec::new();
    for p in as_list(s)? {
        let px = as_list(p)?;
        out.push(IrParam { name: as_str(&px[0])?, ty: dec_type(&px[1])? });
    }
    Ok(out)
}

fn dec_args(s: &SExp) -> Result<Vec<(Option<String>, IrNode)>, String> {
    let mut out = Vec::new();
    for a in as_list(s)? {
        let ax = as_list(a)?;
        out.push((as_opt_str(&ax[0])?, dec_node(&ax[1])?));
    }
    Ok(out)
}

fn dec_nodes(s: &SExp) -> Result<Vec<IrNode>, String> {
    as_list(s)?.iter().map(dec_node).collect()
}

fn dec_opt_node(s: &SExp) -> Result<Option<Box<IrNode>>, String> {
    match s { SExp::Atom(a) if a == "_" => Ok(None), other => Ok(Some(Box::new(dec_node(other)?))) }
}

fn dec_domain_entry(s: &SExp) -> Result<IrDomainEntry, String> {
    let xs = as_list(s)?;
    match as_atom(&xs[0])? {
        "st" => Ok(IrDomainEntry::State { name: as_str(&xs[1])?, ty: dec_opt_type(&xs[2])?, init: dec_node(&xs[3])? }),
        "inv" => Ok(IrDomainEntry::Invariant(dec_node(&xs[1])?)),
        "act" => Ok(IrDomainEntry::Action { name: as_str(&xs[1])?, params: dec_params(&xs[2])?, body: dec_node(&xs[3])? }),
        "on" => Ok(IrDomainEntry::Handler { event: as_str(&xs[1])?, params: dec_params(&xs[2])?, body: dec_node(&xs[3])? }),
        "prop" => Ok(IrDomainEntry::Prop { key: as_str(&xs[1])?, value: dec_node(&xs[2])? }),
        "nd" => Ok(IrDomainEntry::Node {
            name: as_str(&xs[1])?,
            label: as_opt_str(&xs[2])?,
            args: dec_args(&xs[3])?,
            children: as_list(&xs[4])?.iter().map(dec_domain_entry).collect::<Result<Vec<_>, _>>()?,
        }),
        other => Err(format!("unknown domain entry '{}'", other)),
    }
}

fn dec_node(s: &SExp) -> Result<IrNode, String> {
    let xs = as_list(s)?;
    if xs.is_empty() { return Err("empty node".into()); }
    match as_atom(&xs[0])? {
        "i" => Ok(IrNode::Int(as_atom(&xs[1])?.parse().map_err(|_| "bad int")?, as_opt_str(&xs[2])?)),
        "f" => Ok(IrNode::Float(as_atom(&xs[1])?.parse().map_err(|_| "bad float")?, as_opt_str(&xs[2])?)),
        "b" => Ok(IrNode::Bool(as_bool_bit(&xs[1])?)),
        "s" => Ok(IrNode::Str(as_str(&xs[1])?)),
        "v" => Ok(IrNode::Var(as_str(&xs[1])?)),
        "ls" => Ok(IrNode::List(dec_nodes(&xs[1])?)),
        "call" => Ok(IrNode::Call { name: as_str(&xs[1])?, args: dec_args(&xs[2])? }),
        "idx" => Ok(IrNode::Index { target: Box::new(dec_node(&xs[1])?), index: Box::new(dec_node(&xs[2])?) }),
        "u" => Ok(IrNode::Un { op: as_str(&xs[1])?, expr: Box::new(dec_node(&xs[2])?) }),
        "bin" => Ok(IrNode::Bin { op: as_str(&xs[1])?, lhs: Box::new(dec_node(&xs[2])?), rhs: Box::new(dec_node(&xs[3])?) }),
        "if" => Ok(IrNode::If { cond: Box::new(dec_node(&xs[1])?), then_br: Box::new(dec_node(&xs[2])?), else_br: dec_opt_node(&xs[3])? }),
        "seq" => Ok(IrNode::Seq { stmts: dec_nodes(&xs[1])?, tail: dec_opt_node(&xs[2])? }),
        "range" => Ok(IrNode::Range { lo: Box::new(dec_node(&xs[1])?), hi: Box::new(dec_node(&xs[2])?), inclusive: as_bool_bit(&xs[3])? }),
        "let" => Ok(IrNode::Let {
            mutable: as_bool_bit(&xs[1])?,
            is_out: as_bool_bit(&xs[2])?,
            name: as_str(&xs[3])?,
            ty: dec_opt_type(&xs[4])?,
            init: Box::new(dec_node(&xs[5])?),
        }),
        "asg" => Ok(IrNode::Assign { name: as_str(&xs[1])?, index: dec_opt_node(&xs[2])?, value: Box::new(dec_node(&xs[3])?) }),
        "assert" => Ok(IrNode::Assert { cond: Box::new(dec_node(&xs[1])?), msg: as_opt_str(&xs[2])? }),
        "ret" => Ok(IrNode::Ret(dec_opt_node(&xs[1])?)),
        "out" => Ok(IrNode::Out(Box::new(dec_node(&xs[1])?))),
        "for" => Ok(IrNode::For {
            var: as_str(&xs[1])?,
            start: Box::new(dec_node(&xs[2])?),
            end: Box::new(dec_node(&xs[3])?),
            inclusive: as_bool_bit(&xs[4])?,
            inv: dec_opt_node(&xs[5])?,
            body: Box::new(dec_node(&xs[6])?),
        }),
        "while" => Ok(IrNode::While { cond: Box::new(dec_node(&xs[1])?), inv: dec_opt_node(&xs[2])?, body: Box::new(dec_node(&xs[3])?) }),
        other => Err(format!("unknown IR node '{}'", other)),
    }
}

pub fn parse_compact(src: &str) -> Result<IrProgram, String> {
    let mut lines = src.lines();
    let header = lines.next().ok_or("empty IR input")?.trim();
    if !header.starts_with('@') {
        return Err("IR input must start with @IR1 header".into());
    }
    let version = header[1..].to_string();
    if version != IR_VERSION {
        return Err(format!("unsupported IR version '{}', expected {}", version, IR_VERSION));
    }
    let body: String = lines.collect::<Vec<_>>().join("\n");
    let sexps = parse_sexps(&body)?;
    let mut items = Vec::with_capacity(sexps.len());
    for sx in &sexps {
        let xs = as_list(sx)?;
        match as_atom(&xs[0])? {
            "alias" => items.push(IrItem::TypeAlias { name: as_str(&xs[1])?, ty: dec_type(&xs[2])? }),
            "glob" => items.push(IrItem::Global {
                mutable: as_bool_bit(&xs[1])?,
                is_out: as_bool_bit(&xs[2])?,
                name: as_str(&xs[3])?,
                ty: dec_opt_type(&xs[4])?,
                init: dec_node(&xs[5])?,
            }),
            "fn" => items.push(IrItem::Fn(IrFn {
                is_pub: as_bool_bit(&xs[1])?,
                is_out: as_bool_bit(&xs[2])?,
                name: as_str(&xs[3])?,
                params: dec_params(&xs[4])?,
                ret: dec_opt_type(&xs[5])?,
                pres: dec_nodes(&xs[6])?,
                posts: dec_nodes(&xs[7])?,
                decreases: dec_opt_node(&xs[8])?.map(|b| *b),
                deps: as_list(&xs[9])?.iter().map(as_str).collect::<Result<Vec<_>, _>>()?,
                body: dec_node(&xs[10])?,
                effects: if xs.len() > 11 {
                    as_list(&xs[11])?.iter().map(as_str).collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![]
                },
            })),
            "prove" => items.push(IrItem::Prove(IrProve {
                name: as_str(&xs[1])?,
                params: dec_params(&xs[2])?,
                pres: dec_nodes(&xs[3])?,
                goal: dec_node(&xs[4])?,
            })),
            "dom" => items.push(IrItem::Domain(IrDomain {
                kind: as_str(&xs[1])?,
                name: as_str(&xs[2])?,
                entries: as_list(&xs[3])?.iter().map(dec_domain_entry).collect::<Result<Vec<_>, _>>()?,
            })),
            other => return Err(format!("unknown top-level IR item '{}'", other)),
        }
    }
    Ok(IrProgram { version, items })
}
