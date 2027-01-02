//! ALEPH pure L0 VM value types (`HandleKind`, `MapKey`, `Value`).
//!
//! Zero `crate::` dependencies (imports only `std`), breaking the `vm <-> vm_stdlib`
//! mutual cycle into a strict acyclic chain: `vm -> vm_stdlib -> vm_value`.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleKind {
    Db,
    QuadTree,
    PersistentMap,
    Bloom,
    Lru,
    Channel,
    AgentCtx,
}

impl fmt::Display for HandleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandleKind::Db => write!(f, "db"),
            HandleKind::QuadTree => write!(f, "qt"),
            HandleKind::PersistentMap => write!(f, "pmap"),
            HandleKind::Bloom => write!(f, "bloom"),
            HandleKind::Lru => write!(f, "lru"),
            HandleKind::Channel => write!(f, "chan"),
            HandleKind::AgentCtx => write!(f, "ctx"),
        }
    }
}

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
    Handle(HandleKind, usize),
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
