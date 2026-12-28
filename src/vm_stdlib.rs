//! ALEPH v0.8.0 Phase 2 — Full 12-Domain Stdlib Bridge for the Flat-Arena VM.
//!
//! Exposes CBOR, MessagePack, Protobuf-style varints, InMemoryDb, QuadTree2D,
//! PersistentMap, BloomFilter, LruCache, full ML inference ops, bounded mpsc
//! channels & par_map, HTTP/1.1 & RFC 6455 WebSocket codecs, sandboxed FS,
//! content-addressed pkg digests, and JSON/Base64/Hex helpers to `.al` programs.

use crate::json::{parse_json, Json};
use crate::stdlib::{self, BloomFilter, InMemoryDb, LruCache, PersistentMap, Point2D, ProtoValue, QuadTree2D};
use crate::vm::{MapKey, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::mpsc;

const MAX_HANDLES: usize = 4096;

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

#[derive(Default)]
pub struct RuntimeHandles {
    dbs: Vec<InMemoryDb>,
    qts: Vec<QuadTree2D>,
    pmaps: Vec<PersistentMap<String, Value>>,
    blooms: Vec<BloomFilter>,
    lrus: Vec<LruCache<String, Value>>,
    chans: Vec<(mpsc::SyncSender<Value>, mpsc::Receiver<Value>)>,
    ctxs: Vec<crate::ai_runtime::AgentContext>,
}

fn opt_some(v: Value) -> Value {
    Value::Enum { enum_name: "Option".into(), variant: "Some".into(), args: vec![v] }
}
fn opt_none() -> Value {
    Value::Enum { enum_name: "Option".into(), variant: "None".into(), args: Vec::new() }
}
fn res_ok(v: Value) -> Value {
    Value::Enum { enum_name: "Result".into(), variant: "Ok".into(), args: vec![v] }
}
fn res_err(msg: String) -> Value {
    Value::Enum { enum_name: "Result".into(), variant: "Err".into(), args: vec![Value::Str(msg)] }
}

pub fn value_to_json(v: &Value) -> Result<Json, String> {
    match v {
        Value::Void => Ok(Json::Null),
        Value::Bool(b) => Ok(Json::Bool(*b)),
        Value::Int(i) => Ok(Json::Num(*i as f64)),
        Value::BigInt(b) => Ok(Json::Str(b.to_string())),
        Value::Num(n) => {
            if !n.is_finite() {
                return Err("cannot encode non-finite float to JSON/CBOR/MsgPack".into());
            }
            Ok(Json::Num(*n))
        }
        Value::Str(s) => Ok(Json::Str(s.clone())),
        Value::List(xs) | Value::Tuple(xs) => {
            let mut arr = Vec::with_capacity(xs.len());
            for x in xs { arr.push(value_to_json(x)?); }
            Ok(Json::Arr(arr))
        }
        Value::Map(m) => {
            let mut entries = Vec::with_capacity(m.len());
            for (k, val) in m { entries.push((k.to_string(), value_to_json(val)?)); }
            Ok(Json::Obj(entries))
        }
        Value::Struct { fields, .. } => {
            let mut entries = Vec::with_capacity(fields.len());
            for (k, val) in fields { entries.push((k.clone(), value_to_json(val)?)); }
            Ok(Json::Obj(entries))
        }
        Value::Enum { enum_name, variant, args } => {
            let mut jargs = Vec::with_capacity(args.len());
            for a in args { jargs.push(value_to_json(a)?); }
            Ok(Json::obj(vec![
                ("enum", Json::s(enum_name)),
                ("variant", Json::s(variant)),
                ("args", Json::Arr(jargs)),
            ]))
        }
        Value::Handle(k, id) => Ok(Json::Str(format!("<{}#{}>", k, id))),
    }
}

pub fn json_to_value(j: &Json) -> Value {
    match j {
        Json::Null => Value::Void,
        Json::Bool(b) => Value::Bool(*b),
        Json::Num(n) => {
            if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740992.0 {
                Value::Int(*n as i64)
            } else {
                Value::Num(*n)
            }
        }
        Json::Str(s) => Value::Str(s.clone()),
        Json::Arr(xs) => Value::List(xs.iter().map(json_to_value).collect()),
        Json::Obj(entries) => {
            let mut m = BTreeMap::new();
            for (k, v) in entries {
                m.insert(MapKey::Str(k.clone()), json_to_value(v));
            }
            Value::Map(m)
        }
    }
}

fn require_handle(v: &Value, expected: HandleKind) -> Result<usize, String> {
    match v {
        Value::Handle(k, id) if *k == expected => Ok(*id),
        other => Err(format!("expected {} handle, got {}", expected, other)),
    }
}

fn require_str(v: &Value, label: &str) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(format!("{} expects string, got {}", label, other)),
    }
}

fn require_f64_list(v: &Value, label: &str) -> Result<Vec<f64>, String> {
    match v {
        Value::List(vs) => vs.iter().map(|x| x.as_num()).collect(),
        other => Err(format!("{} expects list of numbers, got {}", label, other)),
    }
}

/// Dispatch any v0.8.0 Phase 2 stdlib builtin. Returns `None` if `name` is not handled here.
pub fn call_stdlib_builtin(name: &str, args: &[Value], handles: &mut RuntimeHandles) -> Option<Result<Value, String>> {
    let res = match name {
        // ── JSON / Base64 / Hex ──
        "json_encode" => {
            if args.len() != 1 { return Some(Err("json_encode expects 1 arg".into())); }
            value_to_json(&args[0]).map(|j| Value::Str(j.to_string()))
        }
        "json_decode" => {
            if args.len() != 1 { return Some(Err("json_decode expects 1 string arg".into())); }
            match require_str(&args[0], "json_decode") {
                Ok(s) => match parse_json(&s) {
                    Ok(j) => Ok(res_ok(json_to_value(&j))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "base64_encode" => {
            if args.len() != 1 { return Some(Err("base64_encode expects 1 string arg".into())); }
            require_str(&args[0], "base64_encode").map(|s| Value::Str(stdlib::base64_encode(s.as_bytes())))
        }
        "hex_encode" => {
            if args.len() != 1 { return Some(Err("hex_encode expects 1 string arg".into())); }
            require_str(&args[0], "hex_encode").map(|s| Value::Str(stdlib::hex_encode(s.as_bytes())))
        }
        "hex_decode" => {
            if args.len() != 1 { return Some(Err("hex_decode expects 1 string arg".into())); }
            match require_str(&args[0], "hex_decode") {
                Ok(s) => match stdlib::hex_decode(&s).and_then(|bs| String::from_utf8(bs).map_err(|e| e.to_string())) {
                    Ok(txt) => Ok(res_ok(Value::Str(txt))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }

        // ── Binary Wire Codecs: CBOR, MessagePack, Proto ──
        "cbor_encode_hex" => {
            if args.len() != 1 { return Some(Err("cbor_encode_hex expects 1 arg".into())); }
            value_to_json(&args[0])
                .and_then(|j| stdlib::cbor_encode(&j))
                .map(|bs| Value::Str(stdlib::hex_encode(&bs)))
        }
        "cbor_decode_hex" => {
            if args.len() != 1 { return Some(Err("cbor_decode_hex expects 1 hex string arg".into())); }
            match require_str(&args[0], "cbor_decode_hex") {
                Ok(h) => match stdlib::hex_decode(&h).and_then(|bs| stdlib::cbor_decode(&bs)) {
                    Ok(j) => Ok(res_ok(json_to_value(&j))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "msgpack_encode_hex" => {
            if args.len() != 1 { return Some(Err("msgpack_encode_hex expects 1 arg".into())); }
            value_to_json(&args[0])
                .and_then(|j| stdlib::msgpack_encode(&j))
                .map(|bs| Value::Str(stdlib::hex_encode(&bs)))
        }
        "msgpack_decode_hex" => {
            if args.len() != 1 { return Some(Err("msgpack_decode_hex expects 1 hex string arg".into())); }
            match require_str(&args[0], "msgpack_decode_hex") {
                Ok(h) => match stdlib::hex_decode(&h).and_then(|bs| stdlib::msgpack_decode(&bs)) {
                    Ok(j) => Ok(res_ok(json_to_value(&j))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "proto_encode_hex" => {
            if args.len() != 1 { return Some(Err("proto_encode_hex expects list of (field_num, value)".into())); }
            (|| {
                let items = match &args[0] {
                    Value::List(xs) => xs,
                    other => return Err(format!("proto_encode_hex expects list, got {}", other)),
                };
                let mut fields = Vec::with_capacity(items.len());
                for it in items {
                    let pair = match it {
                        Value::Tuple(ps) | Value::List(ps) if ps.len() == 2 => ps,
                        _ => return Err("proto_encode_hex entries must be (field_num, value)".into()),
                    };
                    let fnum = u32::try_from(pair[0].as_u64()?).map_err(|_| "proto field_num out of range")?;
                    let pv = match &pair[1] {
                        Value::Int(i) if *i >= 0 => ProtoValue::Varint(*i as u64),
                        Value::Bool(b) => ProtoValue::Varint(if *b { 1 } else { 0 }),
                        Value::Num(n) => ProtoValue::Fixed64(*n),
                        Value::Str(s) => ProtoValue::Bytes(s.as_bytes().to_vec()),
                        other => return Err(format!("unsupported proto value {}", other)),
                    };
                    fields.push((fnum, pv));
                }
                Ok(Value::Str(stdlib::hex_encode(&stdlib::proto_encode(&fields))))
            })()
        }
        "proto_decode_hex" => {
            if args.len() != 1 { return Some(Err("proto_decode_hex expects 1 hex string arg".into())); }
            match require_str(&args[0], "proto_decode_hex") {
                Ok(h) => match stdlib::hex_decode(&h).and_then(|bs| stdlib::proto_decode(&bs)) {
                    Ok(fields) => {
                        let rows = fields
                            .into_iter()
                            .map(|(n, v)| {
                                let vv = match v {
                                    ProtoValue::Varint(x) => i64::try_from(x).map(Value::Int).unwrap_or(Value::BigInt(x as u128)),
                                    ProtoValue::Fixed64(f) => Value::Num(f),
                                    ProtoValue::Bytes(bs) => Value::Str(String::from_utf8_lossy(&bs).into_owned()),
                                };
                                Value::Tuple(vec![Value::Int(n as i64), vv])
                            })
                            .collect();
                        Ok(res_ok(Value::List(rows)))
                    }
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }

        // ── InMemoryDb ──
        "db_new" => {
            if handles.dbs.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            let id = handles.dbs.len();
            handles.dbs.push(InMemoryDb::new());
            Ok(Value::Handle(HandleKind::Db, id))
        }
        "db_insert" => {
            if args.len() != 3 { return Some(Err("db_insert expects (db, table, row)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Db)?;
                let table = require_str(&args[1], "db_insert")?;
                let row = value_to_json(&args[2])?;
                let db = handles.dbs.get_mut(id).ok_or("invalid db handle")?;
                db.insert(&table, row);
                Ok(Value::Int(db.count(&table) as i64))
            })()
        }
        "db_select" => {
            if args.len() != 4 { return Some(Err("db_select expects (db, table, field, expected)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Db)?;
                let table = require_str(&args[1], "db_select")?;
                let field = require_str(&args[2], "db_select")?;
                let exp = value_to_json(&args[3])?;
                let db = handles.dbs.get(id).ok_or("invalid db handle")?;
                Ok(Value::List(db.select_eq(&table, &field, &exp).iter().map(json_to_value).collect()))
            })()
        }
        "db_delete" => {
            if args.len() != 4 { return Some(Err("db_delete expects (db, table, field, expected)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Db)?;
                let table = require_str(&args[1], "db_delete")?;
                let field = require_str(&args[2], "db_delete")?;
                let exp = value_to_json(&args[3])?;
                let db = handles.dbs.get_mut(id).ok_or("invalid db handle")?;
                Ok(Value::Int(db.delete_eq(&table, &field, &exp) as i64))
            })()
        }
        "db_count" => {
            if args.len() != 2 { return Some(Err("db_count expects (db, table)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Db)?;
                let table = require_str(&args[1], "db_count")?;
                let db = handles.dbs.get(id).ok_or("invalid db handle")?;
                Ok(Value::Int(db.count(&table) as i64))
            })()
        }

        // ── Spatial QuadTree2D ──
        "qt_new" => {
            if args.len() != 4 { return Some(Err("qt_new expects (x0, y0, x1, y1)".into())); }
            if handles.qts.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let qt = QuadTree2D::new(args[0].as_num()?, args[1].as_num()?, args[2].as_num()?, args[3].as_num()?);
                let id = handles.qts.len();
                handles.qts.push(qt);
                Ok(Value::Handle(HandleKind::QuadTree, id))
            })()
        }
        "qt_insert" => {
            if args.len() != 4 { return Some(Err("qt_insert expects (qt, x, y, id)".into())); }
            (|| {
                let hid = require_handle(&args[0], HandleKind::QuadTree)?;
                let p = Point2D { x: args[1].as_num()?, y: args[2].as_num()?, id: args[3].as_u64()? };
                let qt = handles.qts.get_mut(hid).ok_or("invalid qt handle")?;
                Ok(Value::Bool(qt.insert(p)))
            })()
        }
        "qt_query" => {
            if args.len() != 5 { return Some(Err("qt_query expects (qt, x0, y0, x1, y1)".into())); }
            (|| {
                let hid = require_handle(&args[0], HandleKind::QuadTree)?;
                let qt = handles.qts.get(hid).ok_or("invalid qt handle")?;
                let mut found = Vec::new();
                qt.query_rect(args[1].as_num()?, args[2].as_num()?, args[3].as_num()?, args[4].as_num()?, &mut found);
                Ok(Value::List(
                    found.into_iter().map(|p| Value::Tuple(vec![Value::Num(p.x), Value::Num(p.y), Value::Int(p.id as i64)])).collect(),
                ))
            })()
        }
        "qt_nearest" => {
            if args.len() != 3 { return Some(Err("qt_nearest expects (qt, x, y)".into())); }
            (|| {
                let hid = require_handle(&args[0], HandleKind::QuadTree)?;
                let qt = handles.qts.get(hid).ok_or("invalid qt handle")?;
                match qt.nearest(args[1].as_num()?, args[2].as_num()?) {
                    Some(p) => Ok(opt_some(Value::Tuple(vec![Value::Num(p.x), Value::Num(p.y), Value::Int(p.id as i64)]))),
                    None => Ok(opt_none()),
                }
            })()
        }

        // ── PersistentMap ──
        "pmap_new" => {
            if handles.pmaps.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            let id = handles.pmaps.len();
            handles.pmaps.push(PersistentMap::new());
            Ok(Value::Handle(HandleKind::PersistentMap, id))
        }
        "pmap_set" => {
            if args.len() != 3 { return Some(Err("pmap_set expects (pmap, key, val)".into())); }
            if handles.pmaps.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::PersistentMap)?;
                let key = require_str(&args[1], "pmap_set")?;
                let next = handles.pmaps.get(id).ok_or("invalid pmap handle")?.insert(key, args[2].clone());
                let nid = handles.pmaps.len();
                handles.pmaps.push(next);
                Ok(Value::Handle(HandleKind::PersistentMap, nid))
            })()
        }
        "pmap_get" => {
            if args.len() != 2 { return Some(Err("pmap_get expects (pmap, key)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::PersistentMap)?;
                let key = require_str(&args[1], "pmap_get")?;
                match handles.pmaps.get(id).ok_or("invalid pmap handle")?.get(&key) {
                    Some(v) => Ok(opt_some(v.clone())),
                    None => Ok(opt_none()),
                }
            })()
        }
        "pmap_len" => {
            if args.len() != 1 { return Some(Err("pmap_len expects (pmap)".into())); }
            require_handle(&args[0], HandleKind::PersistentMap)
                .and_then(|id| handles.pmaps.get(id).ok_or_else(|| "invalid pmap handle".to_string()))
                .map(|pm| Value::Int(pm.len() as i64))
        }

        // ── BloomFilter & LruCache ──
        "bloom_new" => {
            if args.len() != 2 { return Some(Err("bloom_new expects (m_bits, k)".into())); }
            if handles.blooms.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let m = (args[0].as_u64()? as usize).min(1_048_576);
                let k = args[1].as_u64()? as usize;
                let id = handles.blooms.len();
                handles.blooms.push(BloomFilter::new(m, k));
                Ok(Value::Handle(HandleKind::Bloom, id))
            })()
        }
        "bloom_insert" => {
            if args.len() != 2 { return Some(Err("bloom_insert expects (bloom, str)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Bloom)?;
                let s = require_str(&args[1], "bloom_insert")?;
                handles.blooms.get_mut(id).ok_or("invalid bloom handle")?.insert(s.as_bytes());
                Ok(Value::Void)
            })()
        }
        "bloom_check" => {
            if args.len() != 2 { return Some(Err("bloom_check expects (bloom, str)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Bloom)?;
                let s = require_str(&args[1], "bloom_check")?;
                Ok(Value::Bool(handles.blooms.get(id).ok_or("invalid bloom handle")?.might_contain(s.as_bytes())))
            })()
        }
        "lru_new" => {
            if args.len() != 1 { return Some(Err("lru_new expects (cap)".into())); }
            if handles.lrus.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let cap = (args[0].as_u64()? as usize).clamp(1, 100_000);
                let id = handles.lrus.len();
                handles.lrus.push(LruCache::new(cap));
                Ok(Value::Handle(HandleKind::Lru, id))
            })()
        }
        "lru_put" => {
            if args.len() != 3 { return Some(Err("lru_put expects (lru, key, val)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Lru)?;
                let key = require_str(&args[1], "lru_put")?;
                handles.lrus.get_mut(id).ok_or("invalid lru handle")?.put(key, args[2].clone());
                Ok(Value::Void)
            })()
        }
        "lru_get" => {
            if args.len() != 2 { return Some(Err("lru_get expects (lru, key)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Lru)?;
                let key = require_str(&args[1], "lru_get")?;
                match handles.lrus.get_mut(id).ok_or("invalid lru handle")?.get(&key) {
                    Some(v) => Ok(opt_some(v)),
                    None => Ok(opt_none()),
                }
            })()
        }
        "lru_len" => {
            if args.len() != 1 { return Some(Err("lru_len expects (lru)".into())); }
            require_handle(&args[0], HandleKind::Lru)
                .and_then(|id| handles.lrus.get(id).ok_or_else(|| "invalid lru handle".to_string()))
                .map(|c| Value::Int(c.len() as i64))
        }

        // ── Extended ML Inference ──
        "layer_norm" => {
            if args.is_empty() || args.len() > 2 { return Some(Err("layer_norm expects (list[, eps])".into())); }
            (|| {
                let xs = require_f64_list(&args[0], "layer_norm")?;
                let eps = args.get(1).map(|v| v.as_num()).transpose()?.unwrap_or(1e-5);
                Ok(Value::List(stdlib::layer_norm(&xs, eps).into_iter().map(Value::Num).collect()))
            })()
        }
        "matmul_flat" => {
            if args.len() != 5 { return Some(Err("matmul_flat expects (a, b, m, k, n)".into())); }
            (|| {
                let a = require_f64_list(&args[0], "matmul_flat")?;
                let b = require_f64_list(&args[1], "matmul_flat")?;
                let m = args[2].as_u64()? as usize;
                let k = args[3].as_u64()? as usize;
                let n = args[4].as_u64()? as usize;
                Ok(Value::List(stdlib::matmul_flat(&a, &b, m, k, n)?.into_iter().map(Value::Num).collect()))
            })()
        }
        "dense_forward" => {
            if args.len() != 4 { return Some(Err("dense_forward expects (x, w, bias, out_dim)".into())); }
            (|| {
                let x = require_f64_list(&args[0], "dense_forward")?;
                let w = require_f64_list(&args[1], "dense_forward")?;
                let bias = require_f64_list(&args[2], "dense_forward")?;
                let out_dim = args[3].as_u64()? as usize;
                Ok(Value::List(stdlib::dense_forward(&x, &w, &bias, out_dim)?.into_iter().map(Value::Num).collect()))
            })()
        }
        "conv1d" => {
            if args.len() != 2 { return Some(Err("conv1d expects (signal, kernel)".into())); }
            (|| {
                let sig = require_f64_list(&args[0], "conv1d")?;
                let ker = require_f64_list(&args[1], "conv1d")?;
                Ok(Value::List(stdlib::conv1d(&sig, &ker).into_iter().map(Value::Num).collect()))
            })()
        }

        // ── Concurrency: Bounded Channels & Safe Parallel Map ──
        "chan_new" => {
            if args.len() != 1 { return Some(Err("chan_new expects (cap)".into())); }
            if handles.chans.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let cap = (args[0].as_u64()? as usize).clamp(1, 10_000);
                let id = handles.chans.len();
                handles.chans.push(stdlib::bounded_channel::<Value>(cap));
                Ok(Value::Handle(HandleKind::Channel, id))
            })()
        }
        "chan_send" => {
            if args.len() != 2 { return Some(Err("chan_send expects (chan, val)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Channel)?;
                let (tx, _) = handles.chans.get(id).ok_or("invalid channel handle")?;
                Ok(Value::Bool(tx.try_send(args[1].clone()).is_ok()))
            })()
        }
        "chan_recv" => {
            if args.len() != 1 { return Some(Err("chan_recv expects (chan)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::Channel)?;
                let (_, rx) = handles.chans.get(id).ok_or("invalid channel handle")?;
                Ok(match rx.try_recv() {
                    Ok(v) => opt_some(v),
                    Err(_) => opt_none(),
                })
            })()
        }
        "par_apply" => {
            if args.len() != 2 { return Some(Err("par_apply expects (op_name, list)".into())); }
            (|| {
                let op = require_str(&args[0], "par_apply")?;
                let xs = match &args[1] {
                    Value::List(vs) => vs,
                    other => return Err(format!("par_apply expects list, got {}", other)),
                };
                let out: Vec<Value> = match op.as_str() {
                    "relu" | "sigmoid" | "gelu" | "sqrt" | "abs" => {
                        let nums: Result<Vec<f64>, String> = xs.iter().map(|v| v.as_num()).collect();
                        let nums = nums?;
                        stdlib::par_map(&nums, 4, |&x| match op.as_str() {
                            "relu" => Value::Num(stdlib::relu(x)),
                            "sigmoid" => Value::Num(stdlib::sigmoid(x)),
                            "gelu" => Value::Num(stdlib::gelu(x)),
                            "sqrt" => Value::Num(if x >= 0.0 { x.sqrt() } else { f64::NAN }),
                            _ => Value::Num(x.abs()),
                        })
                    }
                    "is_prime" => {
                        let ints: Result<Vec<u64>, String> = xs.iter().map(|v| v.as_u64()).collect();
                        let ints = ints?;
                        stdlib::par_map(&ints, 4, |&n| Value::Bool(crate::math::foundational::is_prime(n)))
                    }
                    "sha256_hex" => {
                        let strs: Result<Vec<String>, String> = xs.iter().map(|v| require_str(v, "par_apply")).collect();
                        let strs = strs?;
                        stdlib::par_map(&strs, 4, |s| Value::Str(crate::math::applied::sha256_hex(s.as_bytes())))
                    }
                    other => return Err(format!("unsupported par_apply op '{}' (allowed: relu, sigmoid, gelu, sqrt, abs, is_prime, sha256_hex)", other)),
                };
                Ok(Value::List(out))
            })()
        }

        // ── Networking & WebSocket Codecs ──
        "http_parse_req" => {
            if args.len() != 1 { return Some(Err("http_parse_req expects raw HTTP string".into())); }
            match require_str(&args[0], "http_parse_req") {
                Ok(raw) => match stdlib::http_parse_request(&raw) {
                    Ok(req) => {
                        let mut hmap = BTreeMap::new();
                        for (k, v) in req.headers {
                            hmap.insert(MapKey::Str(k), Value::Str(v));
                        }
                        let mut obj = BTreeMap::new();
                        obj.insert(MapKey::Str("method".into()), Value::Str(req.method));
                        obj.insert(MapKey::Str("path".into()), Value::Str(req.path));
                        obj.insert(MapKey::Str("version".into()), Value::Str(req.version));
                        obj.insert(MapKey::Str("headers".into()), Value::Map(hmap));
                        obj.insert(MapKey::Str("body".into()), Value::Str(req.body));
                        Ok(res_ok(Value::Map(obj)))
                    }
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "http_format_res" => {
            if args.len() != 4 { return Some(Err("http_format_res expects (status, reason, content_type, body)".into())); }
            (|| {
                let status = u16::try_from(args[0].as_u64()?).map_err(|_| "status code out of range")?;
                let reason = require_str(&args[1], "http_format_res")?;
                let ctype = require_str(&args[2], "http_format_res")?;
                let body = require_str(&args[3], "http_format_res")?;
                Ok(Value::Str(stdlib::http_format_response(status, &reason, &ctype, &body)))
            })()
        }
        "ws_accept_key" => {
            if args.len() != 1 { return Some(Err("ws_accept_key expects 1 string arg".into())); }
            require_str(&args[0], "ws_accept_key").map(|k| Value::Str(stdlib::ws_accept_key(&k)))
        }
        "ws_encode_hex" => {
            if args.len() != 2 { return Some(Err("ws_encode_hex expects (opcode, payload_str)".into())); }
            (|| {
                let op = u8::try_from(args[0].as_u64()?).map_err(|_| "opcode out of range")?;
                let payload = require_str(&args[1], "ws_encode_hex")?;
                Ok(Value::Str(stdlib::hex_encode(&stdlib::ws_encode_frame(op, payload.as_bytes()))))
            })()
        }
        "ws_decode_hex" => {
            if args.len() != 1 { return Some(Err("ws_decode_hex expects 1 hex string arg".into())); }
            match require_str(&args[0], "ws_decode_hex") {
                Ok(h) => match stdlib::hex_decode(&h).and_then(|bs| stdlib::ws_decode_frame(&bs)) {
                    Ok((op, payload, consumed)) => Ok(res_ok(Value::Tuple(vec![
                        Value::Int(op as i64),
                        Value::Str(String::from_utf8_lossy(&payload).into_owned()),
                        Value::Int(consumed as i64),
                    ]))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }

        // ── Sandboxed FS (ALEPH_FS_ROOT) ──
        "fs_read" => {
            if args.len() != 1 { return Some(Err("fs_read expects (path)".into())); }
            match require_str(&args[0], "fs_read") {
                Ok(p) => match stdlib::sandbox_fs_read(&p) {
                    Ok(txt) => Ok(res_ok(Value::Str(txt))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "fs_write" => {
            if args.len() != 3 { return Some(Err("fs_write expects (path, content, overwrite)".into())); }
            (|| {
                let p = require_str(&args[0], "fs_write")?;
                let c = require_str(&args[1], "fs_write")?;
                let ov = args[2].as_bool()?;
                match stdlib::sandbox_fs_write(&p, &c, ov) {
                    Ok(()) => Ok(res_ok(Value::Bool(true))),
                    Err(e) => Ok(res_err(e)),
                }
            })()
        }
        "fs_list" => {
            if args.len() != 1 { return Some(Err("fs_list expects (dir)".into())); }
            match require_str(&args[0], "fs_list") {
                Ok(d) => match stdlib::sandbox_fs_list(&d) {
                    Ok(entries) => Ok(res_ok(Value::List(entries.into_iter().map(Value::Str).collect()))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }

        // ── Content-Addressed Package Digests ──
        "pkg_digest" => {
            if args.len() != 1 { return Some(Err("pkg_digest expects (src)".into())); }
            require_str(&args[0], "pkg_digest").map(|s| Value::Str(stdlib::pkg_digest(&s)))
        }
        "pkg_verify_digest" => {
            if args.len() != 2 { return Some(Err("pkg_verify_digest expects (src, expected)".into())); }
            (|| {
                let s = require_str(&args[0], "pkg_verify_digest")?;
                let e = require_str(&args[1], "pkg_verify_digest")?;
                Ok(Value::Bool(stdlib::pkg_verify_digest(&s, &e)))
            })()
        }

        // ── Phase 8 AI-Agent Primitives: json_repair, validate_schema, tool_call, ctx_* ──
        "json_repair" => {
            if args.len() != 1 { return Some(Err("json_repair expects (raw_str)".into())); }
            match require_str(&args[0], "json_repair") {
                Ok(raw) => match crate::ai_runtime::json_repair(&raw) {
                    Ok(j) => Ok(res_ok(json_to_value(&j))),
                    Err(e) => Ok(res_err(e)),
                },
                Err(e) => Err(e),
            }
        }
        "validate_schema" => {
            if args.len() != 2 { return Some(Err("validate_schema expects (value, schema_map)".into())); }
            (|| {
                let v = value_to_json(&args[0])?;
                let sc = value_to_json(&args[1])?;
                match crate::ai_runtime::validate_schema(&v, &sc) {
                    Ok(()) => Ok(res_ok(Value::Bool(true))),
                    Err(e) => Ok(res_err(e)),
                }
            })()
        }
        "tool_call" => {
            if args.len() != 3 { return Some(Err("tool_call expects (tool_name, args_map, schema_map)".into())); }
            (|| {
                let tname = require_str(&args[0], "tool_call")?;
                if tname.is_empty()
                    || tname.len() > 64
                    || !tname.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Ok(res_err(format!("invalid tool name '{}'", tname)));
                }
                let av = value_to_json(&args[1])?;
                let sc = value_to_json(&args[2])?;
                if let Err(e) = crate::ai_runtime::validate_schema(&av, &sc) {
                    return Ok(res_err(format!("schema error for tool '{}': {}", tname, e)));
                }
                let mut out = BTreeMap::new();
                out.insert(MapKey::Str("tool".into()), Value::Str(tname));
                out.insert(MapKey::Str("validated".into()), Value::Bool(true));
                out.insert(MapKey::Str("executed".into()), Value::Bool(false));
                out.insert(MapKey::Str("args".into()), args[1].clone());
                Ok(res_ok(Value::Map(out)))
            })()
        }
        "ctx_new" => {
            if args.len() != 1 { return Some(Err("ctx_new expects (max_tokens)".into())); }
            if handles.ctxs.len() >= MAX_HANDLES { return Some(Err("handle limit exceeded".into())); }
            (|| {
                let cap = args[0].as_u64()? as usize;
                let id = handles.ctxs.len();
                handles.ctxs.push(crate::ai_runtime::AgentContext::new(cap));
                Ok(Value::Handle(HandleKind::AgentCtx, id))
            })()
        }
        "ctx_put" => {
            if args.len() != 3 { return Some(Err("ctx_put expects (ctx, key, text)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::AgentCtx)?;
                let k = require_str(&args[1], "ctx_put")?;
                let txt = require_str(&args[2], "ctx_put")?;
                handles.ctxs.get_mut(id).ok_or("invalid ctx handle")?.put(k, txt)?;
                Ok(Value::Void)
            })()
        }
        "ctx_get" => {
            if args.len() != 2 { return Some(Err("ctx_get expects (ctx, key)".into())); }
            (|| {
                let id = require_handle(&args[0], HandleKind::AgentCtx)?;
                let k = require_str(&args[1], "ctx_get")?;
                match handles.ctxs.get(id).ok_or("invalid ctx handle")?.get(&k) {
                    Some(s) => Ok(opt_some(Value::Str(s.to_string()))),
                    None => Ok(opt_none()),
                }
            })()
        }
        "ctx_tokens" => {
            if args.len() != 1 { return Some(Err("ctx_tokens expects (ctx)".into())); }
            require_handle(&args[0], HandleKind::AgentCtx)
                .and_then(|id| handles.ctxs.get(id).ok_or_else(|| "invalid ctx handle".to_string()))
                .map(|c| Value::Int(c.tokens() as i64))
        }
        "ctx_compact" => {
            if args.len() != 1 { return Some(Err("ctx_compact expects (ctx)".into())); }
            require_handle(&args[0], HandleKind::AgentCtx)
                .and_then(|id| handles.ctxs.get_mut(id).ok_or_else(|| "invalid ctx handle".to_string()))
                .map(|c| Value::Int(c.compact() as i64))
        }

        _ => return None,
    };
    Some(res)
}
