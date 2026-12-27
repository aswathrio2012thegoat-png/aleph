use crate::ast::*;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapKey {
    Int(i64),
    Bool(bool),
    Str(String),
}

impl MapKey {
    pub fn from_value(v: &Value) -> Result<Self, String> {
        match v {
            Value::Int(i) => Ok(MapKey::Int(*i)),
            Value::Bool(b) => Ok(MapKey::Bool(*b)),
            Value::Str(s) => Ok(MapKey::Str(s.clone())),
            other => Err(format!("map key must be int, bool, or str, got {}", other)),
        }
    }
    pub fn to_value(&self) -> Value {
        match self {
            MapKey::Int(i) => Value::Int(*i),
            MapKey::Bool(b) => Value::Bool(*b),
            MapKey::Str(s) => Value::Str(s.clone()),
        }
    }
}

impl fmt::Display for MapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapKey::Int(i) => write!(f, "{}", i),
            MapKey::Bool(b) => write!(f, "{}", b),
            MapKey::Str(s) => write!(f, "{}", s),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    BigInt(u128),
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Map(BTreeMap<MapKey, Value>),
    Struct { name: String, fields: BTreeMap<String, Value> },
    Enum { enum_name: String, variant: String, args: Vec<Value> },
    Handle(crate::vm_stdlib::HandleKind, usize),
    Void,
}

impl Value {
    pub fn as_num(&self) -> Result<f64, String> {
        match self {
            Value::Int(v) => Ok(*v as f64),
            Value::BigInt(v) => Ok(*v as f64),
            Value::Num(v) => Ok(*v),
            Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            other => Err(format!("expected number, got {}", other)),
        }
    }
    pub fn as_i128(&self) -> Result<i128, String> {
        match self {
            Value::Int(v) => Ok(*v as i128),
            Value::BigInt(v) => i128::try_from(*v).map_err(|_| "integer exceeds i128".to_string()),
            Value::Num(v) if v.is_finite() && v.fract() == 0.0 && v.abs() <= 9007199254740992.0 => Ok(*v as i128),
            Value::Num(v) => Err(format!("expected exact integer, got float {}", v)),
            other => Err(format!("expected integer, got {}", other)),
        }
    }
    pub fn as_u64(&self) -> Result<u64, String> {
        match self {
            Value::Int(v) if *v >= 0 => Ok(*v as u64),
            Value::BigInt(v) => u64::try_from(*v).map_err(|_| "integer exceeds u64".to_string()),
            Value::Num(v) if v.is_finite() && *v >= 0.0 && v.fract() == 0.0 && *v <= 9007199254740992.0 => Ok(*v as u64),
            other => Err(format!("expected non-negative exact integer, got {}", other)),
        }
    }
    pub fn as_bool(&self) -> Result<bool, String> {
        match self {
            Value::Bool(b) => Ok(*b),
            Value::Int(v) => Ok(*v != 0),
            Value::BigInt(v) => Ok(*v != 0),
            Value::Num(v) => Ok(*v != 0.0),
            other => Err(format!("expected bool, got {}", other)),
        }
    }
}

fn values_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::BigInt(x), Value::BigInt(y)) => x == y,
        (Value::Int(x), Value::BigInt(y)) => *x >= 0 && (*x as u128) == *y,
        (Value::BigInt(x), Value::Int(y)) => *y >= 0 && *x == (*y as u128),
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Int(x), Value::Num(y)) => (*x as f64) == *y,
        (Value::Num(x), Value::Int(y)) => *x == (*y as f64),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Void, Value::Void) => true,
        (Value::List(x), Value::List(y)) | (Value::Tuple(x), Value::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| values_eq(p, q))
        }
        (Value::Map(x), Value::Map(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map(|yv| values_eq(v, yv)).unwrap_or(false))
        }
        (Value::Struct { name: n1, fields: f1 }, Value::Struct { name: n2, fields: f2 }) => {
            n1 == n2
                && f1.len() == f2.len()
                && f1.iter().all(|(k, v)| f2.get(k).map(|fv| values_eq(v, fv)).unwrap_or(false))
        }
        (
            Value::Enum { enum_name: e1, variant: v1, args: a1 },
            Value::Enum { enum_name: e2, variant: v2, args: a2 },
        ) => e1 == e2 && v1 == v2 && a1.len() == a2.len() && a1.iter().zip(a2.iter()).all(|(p, q)| values_eq(p, q)),
        (Value::Handle(k1, id1), Value::Handle(k2, id2)) => k1 == k2 && id1 == id2,
        _ => false,
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(v) => write!(f, "{}", v),
            Value::BigInt(v) => write!(f, "{}", v),
            Value::Num(v) => {
                if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
                    write!(f, "{}", *v as i64)
                } else {
                    write!(f, "{:.6}", v)
                }
            }
            Value::Bool(b) => write!(f, "{}", b),
            Value::Str(s) => write!(f, "{}", s),
            Value::List(vs) => {
                write!(f, "[")?;
                for (i, v) in vs.iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}", v)?;
                }
                write!(f, "]")
            }
            Value::Tuple(vs) => {
                write!(f, "(")?;
                for (i, v) in vs.iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}", v)?;
                }
                write!(f, ")")
            }
            Value::Map(m) => {
                write!(f, "{{")?;
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}: {}", k, v)?;
                }
                write!(f, "}}")
            }
            Value::Struct { name, fields } => {
                write!(f, "{} {{ ", name)?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}: {}", k, v)?;
                }
                write!(f, " }}")
            }
            Value::Enum { enum_name, variant, args } => {
                write!(f, "{}::{}", enum_name, variant)?;
                if !args.is_empty() {
                    write!(f, "(")?;
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 { write!(f, ", ")?; }
                        write!(f, "{}", a)?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
            Value::Handle(k, id) => write!(f, "<{}#{}>", k, id),
            Value::Void => write!(f, "void"),
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Push(Value),
    PushInt(i64),
    Load(usize),
    Store(usize),
    LoadGlobal(String),
    StoreGlobal(String),
    MakeList(usize),
    MakeTuple(usize),
    MakeMap(usize),
    MakeStruct(String, Vec<String>),
    MakeVariant(String, String, usize),
    GetField(String),
    SetField(usize, String),
    TryUnwrap,
    TestAndBindPat(Pattern, Vec<(String, usize)>),
    Panic(String),
    IndexGet,
    IndexSet(usize),
    Neg,
    Not,
    Bin(BinOp),
    Jump(usize),
    JumpIfFalse(usize),
    CallUser(usize, usize),
    Call(String, usize),
    Out,
    Assert(Option<String>),
    Pop,
    Return,
}

#[derive(Debug, Clone)]
struct CompiledFn {
    name: String,
    params: Vec<String>,
    param_bounds: Vec<(Option<f64>, Option<f64>)>,
    has_param_bounds: bool,
    locals_count: usize,
    code: Vec<Op>,
}

struct Compiler<'a> {
    locals: HashMap<String, usize>,
    max_locals: usize,
    fn_indices: &'a HashMap<String, usize>,
    code: Vec<Op>,
}

impl<'a> Compiler<'a> {
    fn new(params: &[Param], fn_indices: &'a HashMap<String, usize>) -> Self {
        let mut locals = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            locals.insert(p.name.clone(), i);
        }
        let max_locals = locals.len();
        Self { locals, max_locals, fn_indices, code: Vec::new() }
    }

    fn alloc_local(&mut self, name: &str) -> usize {
        let idx = self.max_locals;
        self.max_locals += 1;
        self.locals.insert(name.to_string(), idx);
        idx
    }

    fn compile_block(&mut self, b: &Block, keep_tail: bool) {
        for s in &b.stmts {
            self.compile_stmt(s);
        }
        if let Some(t) = &b.tail {
            self.compile_expr(t);
            if !keep_tail {
                self.code.push(Op::Pop);
            }
        } else if keep_tail {
            self.code.push(Op::Push(Value::Void));
        }
    }

    fn compile_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let(l) => {
                self.compile_expr(&l.init);
                let slot = self.alloc_local(&l.name);
                if l.is_out {
                    self.code.push(Op::Store(slot));
                    self.code.push(Op::Load(slot));
                    self.code.push(Op::Out);
                } else {
                    self.code.push(Op::Store(slot));
                }
            }
            Stmt::Assign { name, index, field, value, .. } => {
                if let Some(f) = field {
                    self.compile_expr(value);
                    if let Some(&slot) = self.locals.get(name) {
                        self.code.push(Op::SetField(slot, f.clone()));
                    } else {
                        self.code.push(Op::Panic(format!("cannot mutate field on non-local '{}'", name)));
                    }
                } else if let Some(idx_e) = index {
                    self.compile_expr(idx_e);
                    self.compile_expr(value);
                    if let Some(&slot) = self.locals.get(name) {
                        self.code.push(Op::IndexSet(slot));
                    }
                } else {
                    self.compile_expr(value);
                    if let Some(&slot) = self.locals.get(name) {
                        self.code.push(Op::Store(slot));
                    } else {
                        self.code.push(Op::StoreGlobal(name.clone()));
                    }
                }
            }
            Stmt::Assert { cond, msg, .. } => {
                self.compile_expr(cond);
                self.code.push(Op::Assert(msg.clone()));
            }
            Stmt::Out { value, .. } => {
                self.compile_expr(value);
                self.code.push(Op::Out);
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.compile_expr(v);
                } else {
                    self.code.push(Op::Push(Value::Void));
                }
                self.code.push(Op::Return);
            }
            Stmt::For { var, start, end, inclusive, body, .. } => {
                self.compile_expr(start);
                let slot = self.alloc_local(var);
                self.code.push(Op::Store(slot));
                let end_slot = self.alloc_local(&format!("__end_{}", slot));
                self.compile_expr(end);
                self.code.push(Op::Store(end_slot));

                let loop_top = self.code.len();
                self.code.push(Op::Load(slot));
                self.code.push(Op::Load(end_slot));
                self.code.push(Op::Bin(if *inclusive { BinOp::Le } else { BinOp::Lt }));
                let exit_j = self.code.len();
                self.code.push(Op::JumpIfFalse(0));

                self.compile_block(body, false);

                self.code.push(Op::Load(slot));
                self.code.push(Op::PushInt(1));
                self.code.push(Op::Bin(BinOp::Add));
                self.code.push(Op::Store(slot));
                self.code.push(Op::Jump(loop_top));
                let exit_pos = self.code.len();
                self.code[exit_j] = Op::JumpIfFalse(exit_pos);
            }
            Stmt::While { cond, body, .. } => {
                let loop_top = self.code.len();
                self.compile_expr(cond);
                let exit_j = self.code.len();
                self.code.push(Op::JumpIfFalse(0));
                self.compile_block(body, false);
                self.code.push(Op::Jump(loop_top));
                let exit_pos = self.code.len();
                self.code[exit_j] = Op::JumpIfFalse(exit_pos);
            }
            Stmt::Expr { expr, .. } => {
                self.compile_expr(expr);
                self.code.push(Op::Pop);
            }
        }
    }

    fn compile_expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Int(v, u) => {
                if let Some((_, scale)) = u {
                    if *scale == 1.0 {
                        self.code.push(Op::PushInt(*v));
                    } else if scale.fract() == 0.0 && *scale >= 1.0 && *scale <= 1e9 {
                        if let Some(sv) = v.checked_mul(*scale as i64) {
                            self.code.push(Op::PushInt(sv));
                        } else {
                            self.code.push(Op::Push(Value::Num((*v as f64) * scale)));
                        }
                    } else {
                        self.code.push(Op::Push(Value::Num((*v as f64) * scale)));
                    }
                } else {
                    self.code.push(Op::PushInt(*v));
                }
            }
            ExprKind::Float(v, u) => {
                let scale = u.map(|(_, s)| s).unwrap_or(1.0);
                self.code.push(Op::Push(Value::Num(*v * scale)));
            }
            ExprKind::Bool(b) => self.code.push(Op::Push(Value::Bool(*b))),
            ExprKind::Str(s) => self.code.push(Op::Push(Value::Str(s.clone()))),
            ExprKind::Var(n) => {
                if let Some(&slot) = self.locals.get(n) {
                    self.code.push(Op::Load(slot));
                } else if n == "pi" {
                    self.code.push(Op::Push(Value::Num(std::f64::consts::PI)));
                } else if n == "tau" {
                    self.code.push(Op::Push(Value::Num(std::f64::consts::TAU)));
                } else if n == "e" {
                    self.code.push(Op::Push(Value::Num(std::f64::consts::E)));
                } else if n == "None" {
                    self.code.push(Op::Push(Value::Enum {
                        enum_name: "Option".into(),
                        variant: "None".into(),
                        args: Vec::new(),
                    }));
                } else {
                    self.code.push(Op::LoadGlobal(n.clone()));
                }
            }
            ExprKind::List(es) => {
                for x in es {
                    self.compile_expr(x);
                }
                self.code.push(Op::MakeList(es.len()));
            }
            ExprKind::Tuple(es) => {
                for x in es {
                    self.compile_expr(x);
                }
                self.code.push(Op::MakeTuple(es.len()));
            }
            ExprKind::Map(entries) => {
                for (k, v) in entries {
                    self.compile_expr(k);
                    self.compile_expr(v);
                }
                self.code.push(Op::MakeMap(entries.len()));
            }
            ExprKind::StructInit { name, fields } => {
                let mut fnames = Vec::with_capacity(fields.len());
                for (k, v) in fields {
                    fnames.push(k.clone());
                    self.compile_expr(v);
                }
                self.code.push(Op::MakeStruct(name.clone(), fnames));
            }
            ExprKind::VariantInit { enum_name, variant, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                self.code.push(Op::MakeVariant(enum_name.clone(), variant.clone(), args.len()));
            }
            ExprKind::Field { target, name } => {
                self.compile_expr(target);
                self.code.push(Op::GetField(name.clone()));
            }
            ExprKind::Try(inner) => {
                self.compile_expr(inner);
                self.code.push(Op::TryUnwrap);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.compile_expr(scrutinee);
                let s_slot = self.alloc_local(&format!("__match_{}", self.code.len()));
                self.code.push(Op::Store(s_slot));
                let mut end_jumps = Vec::new();
                for arm in arms {
                    let saved_locals = self.locals.clone();
                    let mut bind_names = Vec::new();
                    collect_pat_binds(&arm.pat, &mut bind_names);
                    let mut binds = Vec::new();
                    for bn in bind_names {
                        let slot = self.alloc_local(&bn);
                        binds.push((bn, slot));
                    }
                    self.code.push(Op::Load(s_slot));
                    self.code.push(Op::TestAndBindPat(arm.pat.clone(), binds));
                    let next_arm = self.code.len();
                    self.code.push(Op::JumpIfFalse(0));
                    self.compile_expr(&arm.body);
                    end_jumps.push(self.code.len());
                    self.code.push(Op::Jump(0));
                    let next_pos = self.code.len();
                    self.code[next_arm] = Op::JumpIfFalse(next_pos);
                    self.locals = saved_locals;
                }
                self.code.push(Op::Panic("non-exhaustive match at runtime".into()));
                let end_pos = self.code.len();
                for j in end_jumps {
                    self.code[j] = Op::Jump(end_pos);
                }
            }
            ExprKind::Index { target, index } => {
                self.compile_expr(target);
                self.compile_expr(index);
                self.code.push(Op::IndexGet);
            }
            ExprKind::Unary { op, expr } => {
                self.compile_expr(expr);
                match op {
                    UnOp::Neg => self.code.push(Op::Neg),
                    UnOp::Not => self.code.push(Op::Not),
                }
            }
            ExprKind::Binary { op: BinOp::And, lhs, rhs } => {
                self.compile_expr(lhs);
                let jf = self.code.len();
                self.code.push(Op::JumpIfFalse(0));
                self.compile_expr(rhs);
                let je = self.code.len();
                self.code.push(Op::Jump(0));
                let f_pos = self.code.len();
                self.code[jf] = Op::JumpIfFalse(f_pos);
                self.code.push(Op::Push(Value::Bool(false)));
                let end_pos = self.code.len();
                self.code[je] = Op::Jump(end_pos);
            }
            ExprKind::Binary { op: BinOp::Or, lhs, rhs } => {
                self.compile_expr(lhs);
                let jf = self.code.len();
                self.code.push(Op::JumpIfFalse(0));
                self.code.push(Op::Push(Value::Bool(true)));
                let je = self.code.len();
                self.code.push(Op::Jump(0));
                let r_pos = self.code.len();
                self.code[jf] = Op::JumpIfFalse(r_pos);
                self.compile_expr(rhs);
                let end_pos = self.code.len();
                self.code[je] = Op::Jump(end_pos);
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.compile_expr(lhs);
                self.compile_expr(rhs);
                self.code.push(Op::Bin(*op));
            }
            ExprKind::NamedCall { name, args } => {
                for a in args {
                    self.compile_expr(&a.value);
                }
                if let Some(&fn_idx) = self.fn_indices.get(name) {
                    self.code.push(Op::CallUser(fn_idx, args.len()));
                } else {
                    self.code.push(Op::Call(name.clone(), args.len()));
                }
            }
            ExprKind::If { cond, then_br, else_br } => {
                self.compile_expr(cond);
                let jf = self.code.len();
                self.code.push(Op::JumpIfFalse(0));
                self.compile_block(then_br, true);
                let je = self.code.len();
                self.code.push(Op::Jump(0));
                let else_pos = self.code.len();
                self.code[jf] = Op::JumpIfFalse(else_pos);
                if let Some(el) = else_br {
                    self.compile_block(el, true);
                } else {
                    self.code.push(Op::Push(Value::Void));
                }
                let end_pos = self.code.len();
                self.code[je] = Op::Jump(end_pos);
            }
            ExprKind::Block(b) => self.compile_block(b, true),
            ExprKind::Range(a, b) | ExprKind::RangeInclusive(a, b) => {
                self.compile_expr(a);
                self.compile_expr(b);
                self.code.push(Op::MakeList(2));
            }
        }
    }
}

#[derive(Debug)]
pub struct VmResult {
    pub value: Value,
    pub outputs: Vec<String>,
    pub instructions_executed: usize,
}

pub fn max_step_budget() -> usize {
    std::env::var("ALEPH_MAX_STEPS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(10_000_000)
}

pub fn run_program(prog: &Program) -> Result<VmResult, String> {
    let mut fn_indices: HashMap<String, usize> = HashMap::new();
    let mut fn_decls: Vec<&FnDecl> = Vec::new();
    for item in &prog.items {
        if let Item::Fn(f) = item {
            let idx = fn_decls.len();
            fn_indices.insert(f.name.clone(), idx);
            fn_decls.push(f);
        }
    }

    let mut fns: Vec<CompiledFn> = Vec::with_capacity(fn_decls.len() + 1);
    for f in &fn_decls {
        let mut c = Compiler::new(&f.params, &fn_indices);
        c.compile_block(&f.body, true);
        c.code.push(Op::Return);
        let param_bounds: Vec<(Option<f64>, Option<f64>)> = f
            .params
            .iter()
            .map(|p| {
                let s = p.ty.unit_scale.unwrap_or(1.0);
                match &p.ty.refine {
                    Some(Refine::Range(lo_e, hi_e)) => {
                        let lo = crate::sym::as_num(lo_e).filter(|x| x.is_finite()).map(|x| x * s);
                        let hi = crate::sym::as_num(hi_e).filter(|x| x.is_finite()).map(|x| x * s);
                        (lo, hi)
                    }
                    _ => (None, None),
                }
            })
            .collect();
        let has_param_bounds = param_bounds.iter().any(|(lo, hi)| lo.is_some() || hi.is_some());
        fns.push(CompiledFn {
            name: f.name.clone(),
            params: f.params.iter().map(|p| p.name.clone()).collect(),
            param_bounds,
            has_param_bounds,
            locals_count: c.max_locals,
            code: c.code,
        });
    }

    let mut globals: HashMap<String, Value> = HashMap::new();
    let mut handles = crate::vm_stdlib::RuntimeHandles::default();
    let mut outputs: Vec<String> = Vec::new();
    let mut steps = 0usize;
    let max_steps = max_step_budget();
    let mut stack: Vec<Value> = Vec::with_capacity(256);
    let mut locals: Vec<Value> = Vec::with_capacity(512);
    let mut frames: Vec<Frame> = Vec::with_capacity(64);

    for item in &prog.items {
        if let Item::GlobalLet(l) = item {
            let mut c = Compiler::new(&[], &fn_indices);
            c.compile_expr(&l.init);
            c.code.push(Op::Return);
            let tmp_idx = fns.len();
            fns.push(CompiledFn {
                name: format!("__global_{}", l.name),
                params: Vec::new(),
                param_bounds: Vec::new(),
                has_param_bounds: false,
                locals_count: c.max_locals,
                code: c.code,
            });
            let v = exec_entry(
                tmp_idx,
                &fns,
                &mut globals,
                &mut handles,
                &mut outputs,
                &mut steps,
                max_steps,
                &mut stack,
                &mut locals,
                &mut frames,
            )?;
            fns.pop();
            if l.is_out {
                outputs.push(format!("{}", v));
            }
            globals.insert(l.name.clone(), v);
        }
    }

    let val = if let Some(&main_idx) = fn_indices.get("main") {
        exec_entry(
            main_idx,
            &fns,
            &mut globals,
            &mut handles,
            &mut outputs,
            &mut steps,
            max_steps,
            &mut stack,
            &mut locals,
            &mut frames,
        )?
    } else {
        Value::Void
    };

    Ok(VmResult { value: val, outputs, instructions_executed: steps })
}

struct Frame {
    fn_idx: usize,
    ip: usize,
    bp: usize,
    sp: usize,
}

fn check_param_bounds(f: &CompiledFn, args: &[Value]) -> Result<(), String> {
    for (i, a) in args.iter().enumerate() {
        if let Some((lo_opt, hi_opt)) = f.param_bounds.get(i) {
            if lo_opt.is_some() || hi_opt.is_some() {
                let x = a.as_num()?;
                if let Some(lo) = lo_opt {
                    if x < *lo {
                        return Err(format!("refinement violation for param '{}': {} < {}", f.params[i], a, lo));
                    }
                }
                if let Some(hi) = hi_opt {
                    if x > *hi {
                        return Err(format!("refinement violation for param '{}': {} > {}", f.params[i], a, hi));
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn exec_entry(
    entry_idx: usize,
    fns: &[CompiledFn],
    globals: &mut HashMap<String, Value>,
    handles: &mut crate::vm_stdlib::RuntimeHandles,
    outputs: &mut Vec<String>,
    steps: &mut usize,
    max_steps: usize,
    stack: &mut Vec<Value>,
    locals: &mut Vec<Value>,
    frames: &mut Vec<Frame>,
) -> Result<Value, String> {
    stack.clear();
    locals.clear();
    frames.clear();

    let mut cur_fn = entry_idx;
    let mut ip = 0usize;
    let mut bp = 0usize;
    let mut sp = 0usize;
    locals.resize(fns[cur_fn].locals_count, Value::Void);
    let mut code: &[Op] = &fns[cur_fn].code;

    loop {
        if ip >= code.len() {
            let rv = Value::Void;
            locals.truncate(bp);
            stack.truncate(sp);
            if let Some(caller) = frames.pop() {
                cur_fn = caller.fn_idx;
                ip = caller.ip;
                bp = caller.bp;
                sp = caller.sp;
                code = &fns[cur_fn].code;
                stack.push(rv);
                continue;
            }
            return Ok(rv);
        }
        *steps += 1;
        if *steps > max_steps {
            return Err(format!("execution step budget exceeded ({})", max_steps));
        }
        let op = &code[ip];
        ip += 1;
        match op {
            Op::PushInt(v) => stack.push(Value::Int(*v)),
            Op::Push(v) => stack.push(v.clone()),
            Op::Load(i) => stack.push(locals[bp + *i].clone()),
            Op::Store(i) => {
                let v = stack.pop().ok_or("stack underflow")?;
                locals[bp + *i] = v;
            }
            Op::LoadGlobal(n) => {
                let v = globals.get(n).cloned().ok_or_else(|| format!("undefined variable '{}'", n))?;
                stack.push(v);
            }
            Op::StoreGlobal(n) => {
                let v = stack.pop().ok_or("stack underflow")?;
                globals.insert(n.clone(), v);
            }
            Op::MakeList(k) => {
                if *k > 100_000 {
                    return Err(format!("list literal too large ({} > 100000)", k));
                }
                let start = stack.len().checked_sub(*k).ok_or("stack underflow")?;
                let elems: Vec<Value> = stack.drain(start..).collect();
                stack.push(Value::List(elems));
            }
            Op::MakeTuple(k) => {
                let start = stack.len().checked_sub(*k).ok_or("stack underflow")?;
                let elems: Vec<Value> = stack.drain(start..).collect();
                stack.push(Value::Tuple(elems));
            }
            Op::MakeMap(k) => {
                let need = (*k).checked_mul(2).ok_or("map literal too large")?;
                let start = stack.len().checked_sub(need).ok_or("stack underflow")?;
                let flat: Vec<Value> = stack.drain(start..).collect();
                let mut m = BTreeMap::new();
                for pair in flat.chunks_exact(2) {
                    let key = MapKey::from_value(&pair[0])?;
                    m.insert(key, pair[1].clone());
                }
                stack.push(Value::Map(m));
            }
            Op::MakeStruct(name, fnames) => {
                let start = stack.len().checked_sub(fnames.len()).ok_or("stack underflow")?;
                let vals: Vec<Value> = stack.drain(start..).collect();
                let mut fields = BTreeMap::new();
                for (k, v) in fnames.iter().zip(vals.into_iter()) {
                    fields.insert(k.clone(), v);
                }
                stack.push(Value::Struct { name: name.clone(), fields });
            }
            Op::MakeVariant(enum_name, variant, k) => {
                let start = stack.len().checked_sub(*k).ok_or("stack underflow")?;
                let args: Vec<Value> = stack.drain(start..).collect();
                stack.push(Value::Enum {
                    enum_name: enum_name.clone(),
                    variant: variant.clone(),
                    args,
                });
            }
            Op::GetField(fname) => {
                let obj = stack.pop().ok_or("stack underflow")?;
                match obj {
                    Value::Struct { name, fields } => {
                        let v = fields
                            .get(fname)
                            .cloned()
                            .ok_or_else(|| format!("struct '{}' has no field '{}'", name, fname))?;
                        stack.push(v);
                    }
                    Value::Tuple(vs) => {
                        let idx = fname
                            .parse::<usize>()
                            .map_err(|_| format!("invalid tuple field '.{}'", fname))?;
                        let v = vs
                            .get(idx)
                            .cloned()
                            .ok_or_else(|| format!("tuple index {} out of bounds (len {})", idx, vs.len()))?;
                        stack.push(v);
                    }
                    Value::Map(m) => {
                        let v = m
                            .get(&MapKey::Str(fname.clone()))
                            .cloned()
                            .ok_or_else(|| format!("map has no key '{}'", fname))?;
                        stack.push(v);
                    }
                    other => return Err(format!("cannot access field '.{}' on {}", fname, other)),
                }
            }
            Op::SetField(slot, fname) => {
                let val = stack.pop().ok_or("stack underflow")?;
                match &mut locals[bp + *slot] {
                    Value::Struct { name, fields } => {
                        if !fields.contains_key(fname) {
                            return Err(format!("struct '{}' has no field '{}'", name, fname));
                        }
                        fields.insert(fname.clone(), val);
                    }
                    Value::Map(m) => {
                        m.insert(MapKey::Str(fname.clone()), val);
                    }
                    other => return Err(format!("cannot assign field '.{}' on {}", fname, other)),
                }
            }
            Op::TryUnwrap => {
                let v = stack.pop().ok_or("stack underflow")?;
                match v {
                    Value::Enum { enum_name, variant, args }
                        if (enum_name == "Option" && variant == "Some")
                            || (enum_name == "Result" && variant == "Ok") =>
                    {
                        stack.push(args.into_iter().next().unwrap_or(Value::Void));
                    }
                    Value::Enum { enum_name, variant, args }
                        if (enum_name == "Option" && variant == "None")
                            || (enum_name == "Result" && variant == "Err") =>
                    {
                        let rv = Value::Enum { enum_name, variant, args };
                        locals.truncate(bp);
                        stack.truncate(sp);
                        if let Some(caller) = frames.pop() {
                            cur_fn = caller.fn_idx;
                            ip = caller.ip;
                            bp = caller.bp;
                            sp = caller.sp;
                            code = &fns[cur_fn].code;
                            stack.push(rv);
                        } else {
                            return Ok(rv);
                        }
                    }
                    other => return Err(format!("`?` expects Option or Result, got {}", other)),
                }
            }
            Op::TestAndBindPat(pat, binds) => {
                let v = stack.pop().ok_or("stack underflow")?;
                let mut matched_vals: Vec<(String, Value)> = Vec::new();
                if match_pattern(pat, &v, &mut matched_vals) {
                    for (bname, slot) in binds {
                        if let Some((_, mv)) = matched_vals.iter().find(|(k, _)| k == bname) {
                            locals[bp + *slot] = mv.clone();
                        }
                    }
                    stack.push(Value::Bool(true));
                } else {
                    stack.push(Value::Bool(false));
                }
            }
            Op::Panic(msg) => return Err(msg.clone()),
            Op::IndexGet => {
                let idx_val = stack.pop().ok_or("stack underflow")?;
                let target = stack.pop().ok_or("stack underflow")?;
                match target {
                    Value::List(vs) => {
                        let idx = idx_val.as_i128()?;
                        if idx < 0 || idx as usize >= vs.len() {
                            return Err(format!("index {} out of bounds (len {})", idx, vs.len()));
                        }
                        stack.push(vs[idx as usize].clone());
                    }
                    Value::Tuple(vs) => {
                        let idx = idx_val.as_i128()?;
                        if idx < 0 || idx as usize >= vs.len() {
                            return Err(format!("tuple index {} out of bounds (len {})", idx, vs.len()));
                        }
                        stack.push(vs[idx as usize].clone());
                    }
                    Value::Map(m) => {
                        let key = MapKey::from_value(&idx_val)?;
                        let v = m
                            .get(&key)
                            .cloned()
                            .ok_or_else(|| format!("map key '{}' not found", key))?;
                        stack.push(v);
                    }
                    other => return Err(format!("cannot index {}", other)),
                }
            }
            Op::IndexSet(slot) => {
                let val = stack.pop().ok_or("stack underflow")?;
                let idx_val = stack.pop().ok_or("stack underflow")?;
                match &mut locals[bp + *slot] {
                    Value::List(vs) => {
                        let idx = idx_val.as_i128()?;
                        if idx < 0 || idx as usize >= vs.len() {
                            return Err(format!("index {} out of bounds (len {})", idx, vs.len()));
                        }
                        vs[idx as usize] = val;
                    }
                    Value::Map(m) => {
                        let key = MapKey::from_value(&idx_val)?;
                        m.insert(key, val);
                    }
                    other => return Err(format!("cannot index-assign {}", other)),
                }
            }
            Op::Neg => {
                let v = stack.pop().ok_or("stack underflow")?;
                match v {
                    Value::Int(i) => {
                        let ni = i.checked_neg().ok_or("integer negation overflow")?;
                        stack.push(Value::Int(ni));
                    }
                    other => stack.push(Value::Num(-other.as_num()?)),
                }
            }
            Op::Not => {
                let v = stack.pop().ok_or("stack underflow")?.as_bool()?;
                stack.push(Value::Bool(!v));
            }
            Op::Bin(bop) => {
                let rhs = stack.pop().ok_or("stack underflow")?;
                let lhs = stack.pop().ok_or("stack underflow")?;
                let res = match bop {
                    BinOp::Add => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => {
                            Value::Int(a.checked_add(*b).ok_or("integer addition overflow (i64)")?)
                        }
                        (Value::Str(a), Value::Str(b)) => {
                            if a.len().saturating_add(b.len()) > 16 * 1024 * 1024 {
                                return Err("VM string memory limit exceeded (16 MB)".into());
                            }
                            Value::Str(format!("{}{}", a, b))
                        }
                        (Value::Str(a), b) => {
                            let bs = format!("{}", b);
                            if a.len().saturating_add(bs.len()) > 16 * 1024 * 1024 {
                                return Err("VM string memory limit exceeded (16 MB)".into());
                            }
                            Value::Str(format!("{}{}", a, bs))
                        }
                        (a, Value::Str(b)) => {
                            let as_ = format!("{}", a);
                            if as_.len().saturating_add(b.len()) > 16 * 1024 * 1024 {
                                return Err("VM string memory limit exceeded (16 MB)".into());
                            }
                            Value::Str(format!("{}{}", as_, b))
                        }
                        _ => Value::Num(lhs.as_num()? + rhs.as_num()?),
                    },
                    BinOp::Sub => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => {
                            Value::Int(a.checked_sub(*b).ok_or("integer subtraction overflow (i64)")?)
                        }
                        _ => Value::Num(lhs.as_num()? - rhs.as_num()?),
                    },
                    BinOp::Mul => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => {
                            Value::Int(a.checked_mul(*b).ok_or("integer multiplication overflow (i64)")?)
                        }
                        _ => Value::Num(lhs.as_num()? * rhs.as_num()?),
                    },
                    BinOp::Div => match (&lhs, &rhs) {
                        (Value::Int(_), Value::Int(0)) => return Err("runtime division by zero".into()),
                        (Value::Int(a), Value::Int(b)) => {
                            Value::Int(a.checked_div(*b).ok_or("integer division overflow (i64)")?)
                        }
                        _ => {
                            let d = rhs.as_num()?;
                            if d == 0.0 {
                                return Err("runtime division by zero".into());
                            }
                            Value::Num(lhs.as_num()? / d)
                        }
                    },
                    BinOp::Mod => match (&lhs, &rhs) {
                        (Value::Int(_), Value::Int(0)) => return Err("runtime modulo by zero".into()),
                        (Value::Int(a), Value::Int(b)) => {
                            Value::Int(a.checked_rem(*b).ok_or("integer modulo overflow (i64)")?)
                        }
                        _ => {
                            let d = rhs.as_num()?;
                            if d == 0.0 {
                                return Err("runtime modulo by zero".into());
                            }
                            Value::Num(lhs.as_num()? % d)
                        }
                    },
                    BinOp::Pow => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) if *b >= 0 && *b <= 63 => {
                            Value::Int(a.checked_pow(*b as u32).ok_or("integer pow overflow (i64)")?)
                        }
                        _ => Value::Num(lhs.as_num()?.powf(rhs.as_num()?)),
                    },
                    BinOp::Eq => Value::Bool(values_eq(&lhs, &rhs)),
                    BinOp::Ne => Value::Bool(!values_eq(&lhs, &rhs)),
                    BinOp::Lt => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => Value::Bool(a < b),
                        (Value::BigInt(a), Value::BigInt(b)) => Value::Bool(a < b),
                        _ => Value::Bool(lhs.as_num()? < rhs.as_num()?),
                    },
                    BinOp::Le => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => Value::Bool(a <= b),
                        (Value::BigInt(a), Value::BigInt(b)) => Value::Bool(a <= b),
                        _ => Value::Bool(lhs.as_num()? <= rhs.as_num()?),
                    },
                    BinOp::Gt => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => Value::Bool(a > b),
                        (Value::BigInt(a), Value::BigInt(b)) => Value::Bool(a > b),
                        _ => Value::Bool(lhs.as_num()? > rhs.as_num()?),
                    },
                    BinOp::Ge => match (&lhs, &rhs) {
                        (Value::Int(a), Value::Int(b)) => Value::Bool(a >= b),
                        (Value::BigInt(a), Value::BigInt(b)) => Value::Bool(a >= b),
                        _ => Value::Bool(lhs.as_num()? >= rhs.as_num()?),
                    },
                    BinOp::And => Value::Bool(lhs.as_bool()? && rhs.as_bool()?),
                    BinOp::Or => Value::Bool(lhs.as_bool()? || rhs.as_bool()?),
                    BinOp::Implies => Value::Bool(!lhs.as_bool()? || rhs.as_bool()?),
                };
                stack.push(res);
            }
            Op::Jump(t) => ip = *t,
            Op::JumpIfFalse(t) => {
                let cond = stack.pop().ok_or("stack underflow")?.as_bool()?;
                if !cond {
                    ip = *t;
                }
            }
            Op::CallUser(target_idx, argc) => {
                let target = &fns[*target_idx];
                if *argc != target.params.len() {
                    return Err(format!("'{}' expects {} args, got {}", target.name, target.params.len(), argc));
                }
                if frames.len() > 256 {
                    return Err("recursion depth limit exceeded".into());
                }
                let arg_start = stack.len().checked_sub(*argc).ok_or("stack underflow")?;
                if target.has_param_bounds {
                    check_param_bounds(target, &stack[arg_start..])?;
                }
                frames.push(Frame { fn_idx: cur_fn, ip, bp, sp });
                let next_bp = locals.len();
                let extra = target.locals_count.saturating_sub(*argc);
                locals.extend(stack.drain(arg_start..));
                if extra > 0 {
                    locals.resize(next_bp + target.locals_count, Value::Void);
                }
                cur_fn = *target_idx;
                ip = 0;
                bp = next_bp;
                sp = stack.len();
                code = &target.code;
            }
            Op::Call(name, argc) => {
                let arg_start = stack.len().checked_sub(*argc).ok_or("stack underflow")?;
                let rv = call_builtin(name, &stack[arg_start..], outputs, handles)?;
                stack.truncate(arg_start);
                stack.push(rv);
            }
            Op::Out => {
                let v = stack.pop().ok_or("stack underflow")?;
                outputs.push(format!("{}", v));
            }
            Op::Assert(msg) => {
                let ok = stack.pop().ok_or("stack underflow")?.as_bool()?;
                if !ok {
                    return Err(format!("assertion failed: {}", msg.as_deref().unwrap_or("condition false")));
                }
            }
            Op::Pop => {
                let _ = stack.pop();
            }
            Op::Return => {
                let rv = stack.pop().unwrap_or(Value::Void);
                locals.truncate(bp);
                stack.truncate(sp);
                if let Some(caller) = frames.pop() {
                    cur_fn = caller.fn_idx;
                    ip = caller.ip;
                    bp = caller.bp;
                    sp = caller.sp;
                    code = &fns[cur_fn].code;
                    stack.push(rv);
                } else {
                    return Ok(rv);
                }
            }
        }
    }
}

fn call_builtin(
    name: &str,
    args: &[Value],
    outputs: &mut Vec<String>,
    handles: &mut crate::vm_stdlib::RuntimeHandles,
) -> Result<Value, String> {
    if let Some(res) = crate::vm_stdlib::call_stdlib_builtin(name, args, handles) {
        return res;
    }
    match name {
        "print" => {
            let line = args.iter().map(|v| format!("{}", v)).collect::<Vec<_>>().join(" ");
            outputs.push(line);
            Ok(Value::Void)
        }
        "sin" => Ok(Value::Num(args[0].as_num()?.sin())),
        "cos" => Ok(Value::Num(args[0].as_num()?.cos())),
        "tan" => Ok(Value::Num(args[0].as_num()?.tan())),
        "sqrt" => {
            let x = args[0].as_num()?;
            if x < 0.0 { return Err("sqrt of negative number".into()); }
            Ok(Value::Num(x.sqrt()))
        }
        "abs" => Ok(Value::Num(args[0].as_num()?.abs())),
        "min" => {
            if args.is_empty() { return Err("min expects at least 1 arg".into()); }
            let mut m = args[0].as_num()?;
            for a in &args[1..] { m = m.min(a.as_num()?); }
            Ok(Value::Num(m))
        }
        "max" => {
            if args.is_empty() { return Err("max expects at least 1 arg".into()); }
            let mut m = args[0].as_num()?;
            for a in &args[1..] { m = m.max(a.as_num()?); }
            Ok(Value::Num(m))
        }
        "clamp" => Ok(Value::Num(args[0].as_num()?.max(args[1].as_num()?).min(args[2].as_num()?))),
        "floor" => Ok(Value::Num(args[0].as_num()?.floor())),
        "ceil" => Ok(Value::Num(args[0].as_num()?.ceil())),
        "exp" => Ok(Value::Num(args[0].as_num()?.exp())),
        "log" => {
            let x = args[0].as_num()?;
            if x <= 0.0 { return Err("log of non-positive number".into()); }
            Ok(Value::Num(x.ln()))
        }
        "pow" => Ok(Value::Num(args[0].as_num()?.powf(args[1].as_num()?))),
        "len" => match &args[0] {
            Value::List(vs) | Value::Tuple(vs) => Ok(Value::Int(vs.len() as i64)),
            Value::Map(m) => Ok(Value::Int(m.len() as i64)),
            Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
            _ => Err("len expects list, tuple, map, or string".into()),
        },
        // ── Native Mathematics & Logic Engine builtins (exact integers!) ──
        "is_prime" => {
            if args.is_empty() { return Err("is_prime expects 1 arg".into()); }
            if let Ok(v) = args[0].as_i128() {
                if v < 0 { return Ok(Value::Bool(false)); }
                let u = u64::try_from(v).map_err(|_| "is_prime argument exceeds u64".to_string())?;
                Ok(Value::Bool(crate::math::foundational::is_prime(u)))
            } else {
                Err("is_prime expects an exact integer".into())
            }
        }
        "gcd" => {
            if args.len() != 2 { return Err("gcd expects 2 args".into()); }
            let a = args[0].as_i128()?;
            let b = args[1].as_i128()?;
            let g = crate::math::foundational::gcd_i128(a, b);
            Ok(i64::try_from(g).map(Value::Int).unwrap_or(Value::BigInt(g as u128)))
        }
        "lcm" => {
            if args.len() != 2 { return Err("lcm expects 2 args".into()); }
            let a = args[0].as_i128()?;
            let b = args[1].as_i128()?;
            let r = crate::math::foundational::lcm_i128(a, b).map_err(|e| e.to_string())?;
            Ok(i64::try_from(r).map(Value::Int).unwrap_or(Value::BigInt(r as u128)))
        }
        "mod_pow" => {
            if args.len() != 3 { return Err("mod_pow expects 3 args".into()); }
            let base = args[0].as_u64()?;
            let exp = args[1].as_u64()?;
            let m = args[2].as_u64()?;
            if m == 0 { return Err("mod_pow modulus must be > 0".into()); }
            let r = crate::math::foundational::mod_pow(base, exp, m);
            Ok(i64::try_from(r).map(Value::Int).unwrap_or(Value::BigInt(r as u128)))
        }
        "totient" => {
            if args.is_empty() { return Err("totient expects 1 arg".into()); }
            let n = args[0].as_u64()?;
            let r = crate::math::foundational::totient(n);
            Ok(i64::try_from(r).map(Value::Int).unwrap_or(Value::BigInt(r as u128)))
        }
        "ncr" => {
            if args.len() != 2 { return Err("ncr expects 2 args".into()); }
            let n = args[0].as_u64()?;
            let r = args[1].as_u64()?;
            let v = crate::math::discrete_adv::n_choose_r(n, r).map_err(|e| e.to_string())?;
            Ok(i64::try_from(v).map(Value::Int).unwrap_or(Value::BigInt(v)))
        }
        "npr" => {
            if args.len() != 2 { return Err("npr expects 2 args".into()); }
            let n = args[0].as_u64()?;
            let r = args[1].as_u64()?;
            let v = crate::math::discrete_adv::n_perm_r(n, r).map_err(|e| e.to_string())?;
            Ok(i64::try_from(v).map(Value::Int).unwrap_or(Value::BigInt(v)))
        }
        "catalan" => {
            if args.is_empty() { return Err("catalan expects 1 arg".into()); }
            let n = args[0].as_u64()?;
            let v = crate::math::discrete_adv::catalan(n).map_err(|e| e.to_string())?;
            Ok(i64::try_from(v).map(Value::Int).unwrap_or(Value::BigInt(v)))
        }
        "fib_exact" => {
            if args.is_empty() { return Err("fib_exact expects 1 arg".into()); }
            let n = u32::try_from(args[0].as_u64()?).map_err(|_| "fib_exact n too large".to_string())?;
            let v = crate::math::foundational::fib_u128(n).map_err(|e| e.to_string())?;
            Ok(i64::try_from(v).map(Value::Int).unwrap_or(Value::BigInt(v)))
        }
        "normal_cdf" => {
            let x = args[0].as_num()?;
            let mu = args.get(1).map(|v| v.as_num()).transpose()?.unwrap_or(0.0);
            let sigma = args.get(2).map(|v| v.as_num()).transpose()?.unwrap_or(1.0);
            let v = crate::math::prob_stats::normal_cdf(x, mu, sigma).map_err(|e| e.to_string())?;
            Ok(Value::Num(v))
        }
        "entropy_bits" => match &args[0] {
            Value::List(vs) => {
                let ps: Result<Vec<f64>, String> = vs.iter().map(|v| v.as_num()).collect();
                let v = crate::math::prob_stats::shannon_entropy_bits(&ps?).map_err(|e| e.to_string())?;
                Ok(Value::Num(v))
            }
            _ => Err("entropy_bits expects a list of probabilities".into()),
        },
        "mat_det2" => {
            if args.len() != 4 { return Err("mat_det2 expects 4 args (a, b, c, d)".into()); }
            let r0 = [args[0].as_num()?, args[1].as_num()?];
            let r1 = [args[2].as_num()?, args[3].as_num()?];
            let m = crate::math::algebra::Matrix::from_rows(&[&r0[..], &r1[..]])
                .map_err(|e| e.to_string())?;
            let d = m.det().map_err(|e| e.to_string())?;
            Ok(Value::Num(d))
        }
        "mandelbrot" => {
            let re = args[0].as_num()?;
            let im = args[1].as_num()?;
            let max_it = args.get(2).map(|v| v.as_num()).transpose()?.unwrap_or(100.0).max(1.0) as u32;
            Ok(Value::Num(crate::math::discrete_adv::mandelbrot_escape(re, im, max_it) as f64))
        }
        "sha256_hex" => match &args[0] {
            Value::Str(s) => Ok(Value::Str(crate::math::applied::sha256_hex(s.as_bytes()))),
            _ => Err("sha256_hex expects a string".into()),
        },
        "sat_check" => match &args[0] {
            Value::Str(s) => {
                let p = crate::logic::propositional::parse_prop(s)?;
                Ok(Value::Bool(matches!(
                    crate::logic::propositional::check_sat(&p),
                    crate::logic::propositional::SatResult::Sat(_)
                )))
            }
            _ => Err("sat_check expects a formula string".into()),
        },
        "relu" => {
            if args.len() != 1 { return Err("relu expects 1 arg".into()); }
            Ok(Value::Num(crate::stdlib::relu(args[0].as_num()?)))
        }
        "sigmoid" => {
            if args.len() != 1 { return Err("sigmoid expects 1 arg".into()); }
            Ok(Value::Num(crate::stdlib::sigmoid(args[0].as_num()?)))
        }
        "gelu" => {
            if args.len() != 1 { return Err("gelu expects 1 arg".into()); }
            Ok(Value::Num(crate::stdlib::gelu(args[0].as_num()?)))
        }
        "softmax" => {
            if args.len() != 1 { return Err("softmax expects 1 list arg".into()); }
            match &args[0] {
                Value::List(vs) => {
                    let xs: Result<Vec<f64>, String> = vs.iter().map(|v| v.as_num()).collect();
                    let sm = crate::stdlib::softmax(&xs?);
                    Ok(Value::List(sm.into_iter().map(Value::Num).collect()))
                }
                _ => Err("softmax expects a list of numbers".into()),
            }
        }
        "dot" => {
            if args.len() != 2 { return Err("dot expects 2 list args".into()); }
            match (&args[0], &args[1]) {
                (Value::List(a), Value::List(b)) => {
                    let xa: Result<Vec<f64>, String> = a.iter().map(|v| v.as_num()).collect();
                    let xb: Result<Vec<f64>, String> = b.iter().map(|v| v.as_num()).collect();
                    Ok(Value::Num(crate::stdlib::dot(&xa?, &xb?)?))
                }
                _ => Err("dot expects two lists of numbers".into()),
            }
        }
        "cosine_sim" => {
            if args.len() != 2 { return Err("cosine_sim expects 2 list args".into()); }
            match (&args[0], &args[1]) {
                (Value::List(a), Value::List(b)) => {
                    let xa: Result<Vec<f64>, String> = a.iter().map(|v| v.as_num()).collect();
                    let xb: Result<Vec<f64>, String> = b.iter().map(|v| v.as_num()).collect();
                    Ok(Value::Num(crate::stdlib::cosine_sim(&xa?, &xb?)?))
                }
                _ => Err("cosine_sim expects two lists of numbers".into()),
            }
        }
        "argmax" => {
            if args.len() != 1 { return Err("argmax expects 1 list arg".into()); }
            match &args[0] {
                Value::List(vs) => {
                    let xs: Result<Vec<f64>, String> = vs.iter().map(|v| v.as_num()).collect();
                    let idx = crate::stdlib::argmax(&xs?).ok_or("argmax on empty list")?;
                    Ok(Value::Int(idx as i64))
                }
                _ => Err("argmax expects a list of numbers".into()),
            }
        }
        "hole" => {
            let label = args.first().map(|v| format!("{}", v)).unwrap_or_else(|| "unnamed".into());
            Err(format!("cannot execute incomplete hole(\"{}\")", label))
        }
        "Some" => {
            if args.len() != 1 { return Err("Some expects 1 arg".into()); }
            Ok(Value::Enum { enum_name: "Option".into(), variant: "Some".into(), args: vec![args[0].clone()] })
        }
        "Ok" => {
            if args.len() != 1 { return Err("Ok expects 1 arg".into()); }
            Ok(Value::Enum { enum_name: "Result".into(), variant: "Ok".into(), args: vec![args[0].clone()] })
        }
        "Err" => {
            if args.len() != 1 { return Err("Err expects 1 arg".into()); }
            Ok(Value::Enum { enum_name: "Result".into(), variant: "Err".into(), args: vec![args[0].clone()] })
        }
        "is_some" => match args.first() {
            Some(Value::Enum { enum_name, variant, .. }) => Ok(Value::Bool(enum_name == "Option" && variant == "Some")),
            _ => Ok(Value::Bool(false)),
        },
        "is_none" => match args.first() {
            Some(Value::Enum { enum_name, variant, .. }) => Ok(Value::Bool(enum_name == "Option" && variant == "None")),
            _ => Ok(Value::Bool(false)),
        },
        "is_ok" => match args.first() {
            Some(Value::Enum { enum_name, variant, .. }) => Ok(Value::Bool(enum_name == "Result" && variant == "Ok")),
            _ => Ok(Value::Bool(false)),
        },
        "is_err" => match args.first() {
            Some(Value::Enum { enum_name, variant, .. }) => Ok(Value::Bool(enum_name == "Result" && variant == "Err")),
            _ => Ok(Value::Bool(false)),
        },
        "unwrap" => match args.first() {
            Some(Value::Enum { enum_name, variant, args: va })
                if (enum_name == "Option" && variant == "Some")
                    || (enum_name == "Result" && variant == "Ok") =>
            {
                Ok(va.first().cloned().unwrap_or(Value::Void))
            }
            Some(other) => Err(format!("unwrap failed on {}", other)),
            None => Err("unwrap expects 1 arg".into()),
        },
        "unwrap_or" => {
            if args.len() != 2 { return Err("unwrap_or expects 2 args".into()); }
            match &args[0] {
                Value::Enum { enum_name, variant, args: va }
                    if (enum_name == "Option" && variant == "Some")
                        || (enum_name == "Result" && variant == "Ok") =>
                {
                    Ok(va.first().cloned().unwrap_or(Value::Void))
                }
                _ => Ok(args[1].clone()),
            }
        }
        "keys" => match args.first() {
            Some(Value::Map(m)) => Ok(Value::List(m.keys().map(|k| k.to_value()).collect())),
            _ => Err("keys expects a map".into()),
        },
        "values" => match args.first() {
            Some(Value::Map(m)) => Ok(Value::List(m.values().cloned().collect())),
            _ => Err("values expects a map".into()),
        },
        "has_key" | "has" => {
            if args.len() != 2 { return Err("has_key expects (map, key)".into()); }
            match &args[0] {
                Value::Map(m) => Ok(Value::Bool(m.contains_key(&MapKey::from_value(&args[1])?))),
                _ => Err("has_key expects a map".into()),
            }
        }
        "map_get" | "get" => {
            if args.len() < 2 { return Err("map_get expects (map, key[, default])".into()); }
            match &args[0] {
                Value::Map(m) => {
                    let k = MapKey::from_value(&args[1])?;
                    if args.len() >= 3 {
                        Ok(m.get(&k).cloned().unwrap_or_else(|| args[2].clone()))
                    } else {
                        match m.get(&k) {
                            Some(v) => Ok(Value::Enum {
                                enum_name: "Option".into(),
                                variant: "Some".into(),
                                args: vec![v.clone()],
                            }),
                            None => Ok(Value::Enum {
                                enum_name: "Option".into(),
                                variant: "None".into(),
                                args: Vec::new(),
                            }),
                        }
                    }
                }
                _ => Err("map_get expects a map".into()),
            }
        }
        "map_set" | "set" => {
            if args.len() != 3 { return Err("map_set expects (map, key, value)".into()); }
            match &args[0] {
                Value::Map(m) => {
                    let mut m2 = m.clone();
                    m2.insert(MapKey::from_value(&args[1])?, args[2].clone());
                    Ok(Value::Map(m2))
                }
                _ => Err("map_set expects a map".into()),
            }
        }
        "map_remove" | "remove" => {
            if args.len() != 2 { return Err("map_remove expects (map, key)".into()); }
            match &args[0] {
                Value::Map(m) => {
                    let mut m2 = m.clone();
                    m2.remove(&MapKey::from_value(&args[1])?);
                    Ok(Value::Map(m2))
                }
                _ => Err("map_remove expects a map".into()),
            }
        }
        "consume" | "close" | "free" | "drop" => Ok(Value::Void),
        other => Err(format!("unknown function '{}'", other)),
    }
}

fn collect_pat_binds(pat: &Pattern, out: &mut Vec<String>) {
    match pat {
        Pattern::Bind(name) => {
            if name != "_" && name != "None" && !out.contains(name) {
                // Skip capitalized names ONLY when matched as unit variants at runtime;
                // allocating a slot is harmless even if unused.
                out.push(name.clone());
            }
        }
        Pattern::Tuple(ps) | Pattern::Variant { args: ps, .. } => {
            for p in ps {
                collect_pat_binds(p, out);
            }
        }
        Pattern::Struct { fields, .. } => {
            for (_, fp) in fields {
                collect_pat_binds(fp, out);
            }
        }
        _ => {}
    }
}

fn match_pattern(pat: &Pattern, val: &Value, binds: &mut Vec<(String, Value)>) -> bool {
    match pat {
        Pattern::Wildcard => true,
        Pattern::Bind(name) => {
            if let Value::Enum { variant, args, .. } = val {
                if args.is_empty() && name == variant && name.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) {
                    return true;
                }
            }
            if name.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) {
                if let Value::Enum { args, .. } = val {
                    if args.is_empty() {
                        // Do not let a mismatched capitalized unit variant act as a catch-all binding!
                        return false;
                    }
                }
            }
            binds.push((name.clone(), val.clone()));
            true
        }
        Pattern::Int(i) => matches!(val, Value::Int(v) if v == i),
        Pattern::Bool(b) => matches!(val, Value::Bool(v) if v == b),
        Pattern::Str(s) => matches!(val, Value::Str(v) if v == s),
        Pattern::Tuple(ps) => match val {
            Value::Tuple(vs) if vs.len() == ps.len() => {
                ps.iter().zip(vs.iter()).all(|(p, v)| match_pattern(p, v, binds))
            }
            _ => false,
        },
        Pattern::Variant { enum_name, variant, args: pargs } => match val {
            Value::Enum { enum_name: ven, variant: vv, args: vargs } => {
                if let Some(en) = enum_name {
                    if en != ven {
                        return false;
                    }
                }
                vv == variant
                    && pargs.len() == vargs.len()
                    && pargs.iter().zip(vargs.iter()).all(|(p, v)| match_pattern(p, v, binds))
            }
            _ => false,
        },
        Pattern::Struct { name, fields } => match val {
            Value::Struct { name: sn, fields: sfields } if sn == name => fields.iter().all(|(fk, fp)| {
                sfields
                    .get(fk)
                    .map(|fv| match_pattern(fp, fv, binds))
                    .unwrap_or(false)
            }),
            _ => false,
        },
    }
}
