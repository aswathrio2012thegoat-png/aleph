//! ALEPH v0.7.0 Expanded Standard Library (zero external Rust crates).
//!
//! Covers:
//! - Binary serialization: RFC 8949 CBOR, MessagePack, Protobuf-style varint wire codec
//! - Data structures & in-memory DB: PersistentMap, QuadTree2D, BloomFilter, LruCache, InMemoryDb
//! - Pure-Rust ML inference: activations, softmax, layer_norm, matmul, dense_forward, conv1d
//! - Structured concurrency: bounded channels & `std::thread::scope` parallel map
//! - Networking & WebSocket codecs: HTTP/1.1 parse/format, SHA-1 + Base64, RFC 6455 WS frames
//! - Sandboxed FS & content-addressed module digests (`sha256` manifest verification)

use crate::json::Json;
use crate::math::applied::sha256 as sha256_bytes;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

pub const MAX_CODEC_DEPTH: usize = 128;

pub fn stdlib_domains() -> &'static [(&'static str, &'static str)] {
    &[
        ("cbor", "RFC 8949 CBOR binary encoder/decoder over Json"),
        ("msgpack", "MessagePack binary encoder/decoder over Json"),
        ("proto", "Protobuf-style varint/fixed64/length-delimited wire codec"),
        ("db", "In-memory relational/KV table store with indexed equality queries"),
        ("spatial", "2D QuadTree spatial index (insert, range query, nearest neighbor)"),
        ("persistent", "Immutable path-copying persistent binary search map"),
        ("cache", "BloomFilter (double-hashed) & bounded LruCache"),
        ("ml", "Pure-Rust ML inference (relu/sigmoid/gelu/softmax/layer_norm/matmul/dense/conv1d)"),
        ("concurrency", "Bounded mpsc channels & std::thread::scope parallel map (<=8 threads)"),
        ("net", "HTTP/1.1 parser/formatter, RFC 6455 WebSocket frames + SHA-1/Base64 accept key"),
        ("fs", "Sandboxed filesystem I/O confined to ALEPH_FS_ROOT (no '..'/symlink escapes)"),
        ("pkg", "Content-addressed SHA-256 module digest & manifest verification"),
    ]
}

// ---------------------------------------------------------------------------
// Base64 & SHA-1 (RFC 6455 WebSocket handshake only; use SHA-256 for security)
// ---------------------------------------------------------------------------

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = if i + 1 < data.len() { data[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < data.len() { data[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if i + 1 < data.len() { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if i + 2 < data.len() { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
        i += 3;
    }
    out
}

pub fn hex_encode(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() % 2 != 0 {
        return Err("hex string must have even length".into());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bs = clean.as_bytes();
    for i in (0..bs.len()).step_by(2) {
        let chunk = std::str::from_utf8(&bs[i..i + 2]).map_err(|_| "invalid UTF-8 in hex")?;
        let byte = u8::from_str_radix(chunk, 16).map_err(|_| format!("invalid hex byte '{}'", chunk))?;
        out.push(byte);
    }
    Ok(out)
}

/// FIPS 180-4 SHA-1 (used strictly for RFC 6455 Sec-WebSocket-Accept).
pub fn sha1_bytes(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;
    let bit_len = (input.len() as u64) * 8;
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

// ---------------------------------------------------------------------------
// RFC 8949 CBOR Codec
// ---------------------------------------------------------------------------

fn cbor_write_head(out: &mut Vec<u8>, major: u8, val: u64) {
    let m = major << 5;
    if val < 24 {
        out.push(m | val as u8);
    } else if val <= u8::MAX as u64 {
        out.push(m | 24);
        out.push(val as u8);
    } else if val <= u16::MAX as u64 {
        out.push(m | 25);
        out.extend_from_slice(&(val as u16).to_be_bytes());
    } else if val <= u32::MAX as u64 {
        out.push(m | 26);
        out.extend_from_slice(&(val as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

pub fn cbor_encode(v: &Json) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    cbor_encode_d(v, &mut out, 0)?;
    Ok(out)
}

fn cbor_encode_d(v: &Json, out: &mut Vec<u8>, depth: usize) -> Result<(), String> {
    if depth > MAX_CODEC_DEPTH {
        return Err("CBOR nesting depth exceeded".into());
    }
    match v {
        Json::Null => out.push(0xF6),
        Json::Bool(false) => out.push(0xF4),
        Json::Bool(true) => out.push(0xF5),
        Json::Num(n) => {
            if n.is_finite() && n.fract() == 0.0 && *n >= 0.0 && *n <= 9007199254740992.0 {
                cbor_write_head(out, 0, *n as u64);
            } else if n.is_finite() && n.fract() == 0.0 && *n < 0.0 && *n >= -9007199254740992.0 {
                let mag = (-1i64 - (*n as i64)) as u64;
                cbor_write_head(out, 1, mag);
            } else {
                out.push(0xFB);
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        Json::Str(s) => {
            cbor_write_head(out, 3, s.len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        Json::Arr(xs) => {
            cbor_write_head(out, 4, xs.len() as u64);
            for x in xs {
                cbor_encode_d(x, out, depth + 1)?;
            }
        }
        Json::Obj(entries) => {
            cbor_write_head(out, 5, entries.len() as u64);
            for (k, val) in entries {
                cbor_write_head(out, 3, k.len() as u64);
                out.extend_from_slice(k.as_bytes());
                cbor_encode_d(val, out, depth + 1)?;
            }
        }
    }
    Ok(())
}

pub fn cbor_decode(data: &[u8]) -> Result<Json, String> {
    let mut pos = 0usize;
    let val = cbor_decode_d(data, &mut pos, 0)?;
    if pos != data.len() {
        return Err(format!("trailing CBOR bytes at offset {}", pos));
    }
    Ok(val)
}

fn cbor_read_arg(data: &[u8], pos: &mut usize, ai: u8) -> Result<u64, String> {
    match ai {
        0..=23 => Ok(ai as u64),
        24 => {
            let b = *data.get(*pos).ok_or("truncated CBOR u8")?;
            *pos += 1;
            Ok(b as u64)
        }
        25 => {
            if *pos + 2 > data.len() { return Err("truncated CBOR u16".into()); }
            let v = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as u64;
            *pos += 2;
            Ok(v)
        }
        26 => {
            if *pos + 4 > data.len() { return Err("truncated CBOR u32".into()); }
            let v = u32::from_be_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]) as u64;
            *pos += 4;
            Ok(v)
        }
        27 => {
            if *pos + 8 > data.len() { return Err("truncated CBOR u64".into()); }
            let mut buf = [0u8; 8];
            buf.copy_from_slice(&data[*pos..*pos + 8]);
            *pos += 8;
            Ok(u64::from_be_bytes(buf))
        }
        _ => Err(format!("unsupported CBOR additional info {}", ai)),
    }
}

fn cbor_decode_d(data: &[u8], pos: &mut usize, depth: usize) -> Result<Json, String> {
    if depth > MAX_CODEC_DEPTH {
        return Err("CBOR nesting depth exceeded".into());
    }
    let head = *data.get(*pos).ok_or("unexpected EOF in CBOR")?;
    *pos += 1;
    let major = head >> 5;
    let ai = head & 0x1F;
    match major {
        0 => Ok(Json::Num(cbor_read_arg(data, pos, ai)? as f64)),
        1 => {
            let arg = cbor_read_arg(data, pos, ai)?;
            Ok(Json::Num((-1i128 - arg as i128) as f64))
        }
        2 => {
            let len = cbor_read_arg(data, pos, ai)? as usize;
            if *pos + len > data.len() { return Err("truncated CBOR byte string".into()); }
            let slice = &data[*pos..*pos + len];
            *pos += len;
            Ok(Json::Str(base64_encode(slice)))
        }
        3 => {
            let len = cbor_read_arg(data, pos, ai)? as usize;
            if *pos + len > data.len() { return Err("truncated CBOR text string".into()); }
            let s = std::str::from_utf8(&data[*pos..*pos + len]).map_err(|_| "invalid UTF-8 in CBOR")?.to_string();
            *pos += len;
            Ok(Json::Str(s))
        }
        4 => {
            let len = cbor_read_arg(data, pos, ai)? as usize;
            if len > 100_000 { return Err("CBOR array too large".into()); }
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(cbor_decode_d(data, pos, depth + 1)?);
            }
            Ok(Json::Arr(items))
        }
        5 => {
            let len = cbor_read_arg(data, pos, ai)? as usize;
            if len > 100_000 { return Err("CBOR map too large".into()); }
            let mut entries = Vec::with_capacity(len);
            for _ in 0..len {
                let k = match cbor_decode_d(data, pos, depth + 1)? {
                    Json::Str(s) => s,
                    _ => return Err("CBOR map key must be text string".into()),
                };
                let val = cbor_decode_d(data, pos, depth + 1)?;
                entries.push((k, val));
            }
            Ok(Json::Obj(entries))
        }
        7 => match ai {
            20 => Ok(Json::Bool(false)),
            21 => Ok(Json::Bool(true)),
            22 | 23 => Ok(Json::Null),
            27 => {
                if *pos + 8 > data.len() { return Err("truncated CBOR f64".into()); }
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&data[*pos..*pos + 8]);
                *pos += 8;
                Ok(Json::Num(f64::from_be_bytes(buf)))
            }
            _ => Err(format!("unsupported CBOR simple/float value {}", ai)),
        },
        _ => Err(format!("unsupported CBOR major type {}", major)),
    }
}

// ---------------------------------------------------------------------------
// MessagePack Codec
// ---------------------------------------------------------------------------

pub fn msgpack_encode(v: &Json) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    msgpack_encode_d(v, &mut out, 0)?;
    Ok(out)
}

fn msgpack_encode_str(s: &str, out: &mut Vec<u8>) -> Result<(), String> {
    let n = s.len();
    if n <= 31 {
        out.push(0xA0 | n as u8);
    } else if n <= u8::MAX as usize {
        out.push(0xD9);
        out.push(n as u8);
    } else if n <= u16::MAX as usize {
        out.push(0xDA);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= u32::MAX as usize {
        out.push(0xDB);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        return Err("msgpack string too large".into());
    }
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn msgpack_encode_d(v: &Json, out: &mut Vec<u8>, depth: usize) -> Result<(), String> {
    if depth > MAX_CODEC_DEPTH {
        return Err("msgpack nesting depth exceeded".into());
    }
    match v {
        Json::Null => out.push(0xC0),
        Json::Bool(false) => out.push(0xC2),
        Json::Bool(true) => out.push(0xC3),
        Json::Num(n) => {
            if n.is_finite() && n.fract() == 0.0 && *n >= -32.0 && *n <= 127.0 {
                let i = *n as i8;
                out.push(i as u8);
            } else if n.is_finite() && n.fract() == 0.0 && *n >= i64::MIN as f64 && *n < 9007199254740992.0 && *n > -9007199254740992.0 {
                out.push(0xD3);
                out.extend_from_slice(&(*n as i64).to_be_bytes());
            } else {
                out.push(0xCB);
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        Json::Str(s) => msgpack_encode_str(s, out)?,
        Json::Arr(xs) => {
            let n = xs.len();
            if n <= 15 {
                out.push(0x90 | n as u8);
            } else if n <= u16::MAX as usize {
                out.push(0xDC);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            } else {
                out.push(0xDD);
                out.extend_from_slice(&(n as u32).to_be_bytes());
            }
            for x in xs {
                msgpack_encode_d(x, out, depth + 1)?;
            }
        }
        Json::Obj(entries) => {
            let n = entries.len();
            if n <= 15 {
                out.push(0x80 | n as u8);
            } else if n <= u16::MAX as usize {
                out.push(0xDE);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            } else {
                out.push(0xDF);
                out.extend_from_slice(&(n as u32).to_be_bytes());
            }
            for (k, val) in entries {
                msgpack_encode_str(k, out)?;
                msgpack_encode_d(val, out, depth + 1)?;
            }
        }
    }
    Ok(())
}

pub fn msgpack_decode(data: &[u8]) -> Result<Json, String> {
    let mut pos = 0usize;
    let v = msgpack_decode_d(data, &mut pos, 0)?;
    if pos != data.len() {
        return Err(format!("trailing msgpack bytes at offset {}", pos));
    }
    Ok(v)
}

fn mp_read_u16(data: &[u8], pos: &mut usize) -> Result<usize, String> {
    if *pos + 2 > data.len() { return Err("truncated msgpack u16".into()); }
    let v = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as usize;
    *pos += 2;
    Ok(v)
}

fn mp_read_u32(data: &[u8], pos: &mut usize) -> Result<usize, String> {
    if *pos + 4 > data.len() { return Err("truncated msgpack u32".into()); }
    let v = u32::from_be_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]) as usize;
    *pos += 4;
    Ok(v)
}

fn msgpack_decode_d(data: &[u8], pos: &mut usize, depth: usize) -> Result<Json, String> {
    if depth > MAX_CODEC_DEPTH {
        return Err("msgpack nesting depth exceeded".into());
    }
    let tag = *data.get(*pos).ok_or("unexpected EOF in msgpack")?;
    *pos += 1;
    let read_str = |d: &[u8], p: &mut usize, len: usize| -> Result<Json, String> {
        if *p + len > d.len() { return Err("truncated msgpack str".into()); }
        let s = std::str::from_utf8(&d[*p..*p + len]).map_err(|_| "invalid UTF-8 in msgpack")?.to_string();
        *p += len;
        Ok(Json::Str(s))
    };
    let read_arr = |d: &[u8], p: &mut usize, len: usize| -> Result<Json, String> {
        if len > 100_000 { return Err("msgpack array too large".into()); }
        let mut xs = Vec::with_capacity(len);
        for _ in 0..len { xs.push(msgpack_decode_d(d, p, depth + 1)?); }
        Ok(Json::Arr(xs))
    };
    let read_map = |d: &[u8], p: &mut usize, len: usize| -> Result<Json, String> {
        if len > 100_000 { return Err("msgpack map too large".into()); }
        let mut entries = Vec::with_capacity(len);
        for _ in 0..len {
            let k = match msgpack_decode_d(d, p, depth + 1)? {
                Json::Str(s) => s,
                _ => return Err("msgpack map key must be string".into()),
            };
            let v = msgpack_decode_d(d, p, depth + 1)?;
            entries.push((k, v));
        }
        Ok(Json::Obj(entries))
    };
    match tag {
        0x00..=0x7F => Ok(Json::Num(tag as f64)),
        0xE0..=0xFF => Ok(Json::Num((tag as i8) as f64)),
        0x80..=0x8F => read_map(data, pos, (tag & 0x0F) as usize),
        0x90..=0x9F => read_arr(data, pos, (tag & 0x0F) as usize),
        0xA0..=0xBF => read_str(data, pos, (tag & 0x1F) as usize),
        0xC0 => Ok(Json::Null),
        0xC2 => Ok(Json::Bool(false)),
        0xC3 => Ok(Json::Bool(true)),
        0xCB => {
            if *pos + 8 > data.len() { return Err("truncated msgpack f64".into()); }
            let mut b = [0u8; 8];
            b.copy_from_slice(&data[*pos..*pos + 8]);
            *pos += 8;
            Ok(Json::Num(f64::from_be_bytes(b)))
        }
        0xD3 => {
            if *pos + 8 > data.len() { return Err("truncated msgpack i64".into()); }
            let mut b = [0u8; 8];
            b.copy_from_slice(&data[*pos..*pos + 8]);
            *pos += 8;
            Ok(Json::Num(i64::from_be_bytes(b) as f64))
        }
        0xD9 => {
            let len = *data.get(*pos).ok_or("truncated msgpack str8 len")? as usize;
            *pos += 1;
            read_str(data, pos, len)
        }
        0xDA => { let n = mp_read_u16(data, pos)?; read_str(data, pos, n) }
        0xDB => { let n = mp_read_u32(data, pos)?; read_str(data, pos, n) }
        0xDC => { let n = mp_read_u16(data, pos)?; read_arr(data, pos, n) }
        0xDD => { let n = mp_read_u32(data, pos)?; read_arr(data, pos, n) }
        0xDE => { let n = mp_read_u16(data, pos)?; read_map(data, pos, n) }
        0xDF => { let n = mp_read_u32(data, pos)?; read_map(data, pos, n) }
        other => Err(format!("unsupported msgpack tag 0x{:02x}", other)),
    }
}

// ---------------------------------------------------------------------------
// Protobuf-like Compact Varint Wire Codec
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ProtoValue {
    Varint(u64),
    Fixed64(f64),
    Bytes(Vec<u8>),
}

fn write_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        } else {
            out.push(b | 0x80);
        }
    }
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *data.get(*pos).ok_or("truncated varint")?;
        *pos += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(val);
        }
        shift += 7;
        if shift >= 70 {
            return Err("varint overflow".into());
        }
    }
}

pub fn proto_encode(fields: &[(u32, ProtoValue)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (num, val) in fields {
        match val {
            ProtoValue::Varint(v) => {
                write_varint(((*num as u64) << 3) | 0, &mut out);
                write_varint(*v, &mut out);
            }
            ProtoValue::Fixed64(f) => {
                write_varint(((*num as u64) << 3) | 1, &mut out);
                out.extend_from_slice(&f.to_le_bytes());
            }
            ProtoValue::Bytes(bs) => {
                write_varint(((*num as u64) << 3) | 2, &mut out);
                write_varint(bs.len() as u64, &mut out);
                out.extend_from_slice(bs);
            }
        }
    }
    out
}

pub fn proto_decode(data: &[u8]) -> Result<Vec<(u32, ProtoValue)>, String> {
    let mut pos = 0usize;
    let mut fields = Vec::new();
    while pos < data.len() {
        let tag = read_varint(data, &mut pos)?;
        let field_num = (tag >> 3) as u32;
        let wire = tag & 0x07;
        let val = match wire {
            0 => ProtoValue::Varint(read_varint(data, &mut pos)?),
            1 => {
                if pos + 8 > data.len() { return Err("truncated proto fixed64".into()); }
                let mut b = [0u8; 8];
                b.copy_from_slice(&data[pos..pos + 8]);
                pos += 8;
                ProtoValue::Fixed64(f64::from_le_bytes(b))
            }
            2 => {
                let len = read_varint(data, &mut pos)? as usize;
                if pos + len > data.len() { return Err("truncated proto bytes".into()); }
                let bs = data[pos..pos + len].to_vec();
                pos += len;
                ProtoValue::Bytes(bs)
            }
            _ => return Err(format!("unsupported proto wire type {}", wire)),
        };
        fields.push((field_num, val));
    }
    Ok(fields)
}

// ---------------------------------------------------------------------------
// Data Structures: PersistentMap, QuadTree2D, BloomFilter, LruCache, InMemoryDb
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum PNode<K: Clone + Ord, V: Clone> {
    Leaf,
    Branch { key: K, val: V, left: Rc<PNode<K, V>>, right: Rc<PNode<K, V>>, len: usize },
}

/// Immutable path-copying persistent ordered map.
#[derive(Debug, Clone)]
pub struct PersistentMap<K: Clone + Ord, V: Clone> {
    root: Rc<PNode<K, V>>,
}

impl<K: Clone + Ord, V: Clone> Default for PersistentMap<K, V> {
    fn default() -> Self { Self { root: Rc::new(PNode::Leaf) } }
}

impl<K: Clone + Ord, V: Clone> PersistentMap<K, V> {
    pub fn new() -> Self { Self::default() }

    pub fn len(&self) -> usize {
        match &*self.root {
            PNode::Leaf => 0,
            PNode::Branch { len, .. } => *len,
        }
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        let mut cur = &*self.root;
        while let PNode::Branch { key: k, val, left, right, .. } = cur {
            match key.cmp(k) {
                std::cmp::Ordering::Equal => return Some(val),
                std::cmp::Ordering::Less => cur = left,
                std::cmp::Ordering::Greater => cur = right,
            }
        }
        None
    }

    pub fn insert(&self, key: K, val: V) -> Self {
        fn ins<K: Clone + Ord, V: Clone>(node: &Rc<PNode<K, V>>, key: K, val: V) -> Rc<PNode<K, V>> {
            match &**node {
                PNode::Leaf => Rc::new(PNode::Branch {
                    key, val, left: Rc::new(PNode::Leaf), right: Rc::new(PNode::Leaf), len: 1,
                }),
                PNode::Branch { key: k, val: v, left, right, .. } => {
                    let (nl, nr, nk, nv) = match key.cmp(k) {
                        std::cmp::Ordering::Equal => (left.clone(), right.clone(), k.clone(), val),
                        std::cmp::Ordering::Less => (ins(left, key, val), right.clone(), k.clone(), v.clone()),
                        std::cmp::Ordering::Greater => (left.clone(), ins(right, key, val), k.clone(), v.clone()),
                    };
                    let l_len = match &*nl { PNode::Leaf => 0, PNode::Branch { len, .. } => *len };
                    let r_len = match &*nr { PNode::Leaf => 0, PNode::Branch { len, .. } => *len };
                    Rc::new(PNode::Branch { key: nk, val: nv, left: nl, right: nr, len: 1 + l_len + r_len })
                }
            }
        }
        Self { root: ins(&self.root, key, val) }
    }
}

#[derive(Debug, Clone)]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
    pub id: u64,
}

#[derive(Debug, Clone)]
pub struct QuadTree2D {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    cap: usize,
    pts: Vec<Point2D>,
    children: Option<Box<[QuadTree2D; 4]>>,
}

impl QuadTree2D {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self { x0, y0, x1, y1, cap: 8, pts: Vec::new(), children: None }
    }

    pub fn insert(&mut self, p: Point2D) -> bool {
        if p.x < self.x0 || p.x > self.x1 || p.y < self.y0 || p.y > self.y1 {
            return false;
        }
        if self.children.is_none() && self.pts.len() < self.cap {
            self.pts.push(p);
            return true;
        }
        if self.children.is_none() {
            let mx = 0.5 * (self.x0 + self.x1);
            let my = 0.5 * (self.y0 + self.y1);
            if (self.x1 - self.x0) < 1e-9 || (self.y1 - self.y0) < 1e-9 {
                self.pts.push(p);
                return true;
            }
            let kids = Box::new([
                QuadTree2D::new(self.x0, self.y0, mx, my),
                QuadTree2D::new(mx, self.y0, self.x1, my),
                QuadTree2D::new(self.x0, my, mx, self.y1),
                QuadTree2D::new(mx, my, self.x1, self.y1),
            ]);
            self.children = Some(kids);
            let old = std::mem::take(&mut self.pts);
            for op in old {
                self.insert(op);
            }
        }
        if let Some(kids) = self.children.as_mut() {
            for k in kids.iter_mut() {
                if k.insert(p.clone()) {
                    return true;
                }
            }
        }
        false
    }

    pub fn query_rect(&self, qx0: f64, qy0: f64, qx1: f64, qy1: f64, out: &mut Vec<Point2D>) {
        if self.x1 < qx0 || self.x0 > qx1 || self.y1 < qy0 || self.y0 > qy1 {
            return;
        }
        for p in &self.pts {
            if p.x >= qx0 && p.x <= qx1 && p.y >= qy0 && p.y <= qy1 {
                out.push(p.clone());
            }
        }
        if let Some(kids) = &self.children {
            for k in kids.iter() {
                k.query_rect(qx0, qy0, qx1, qy1, out);
            }
        }
    }

    pub fn nearest(&self, x: f64, y: f64) -> Option<Point2D> {
        fn go(node: &QuadTree2D, x: f64, y: f64, best: &mut Option<(f64, Point2D)>) {
            let cx = x.clamp(node.x0, node.x1);
            let cy = y.clamp(node.y0, node.y1);
            let box_d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
            if let Some((bd2, _)) = best {
                if box_d2 > *bd2 {
                    return;
                }
            }
            for p in &node.pts {
                let d2 = (x - p.x) * (x - p.x) + (y - p.y) * (y - p.y);
                if best.as_ref().map(|(bd2, _)| d2 < *bd2).unwrap_or(true) {
                    *best = Some((d2, p.clone()));
                }
            }
            if let Some(kids) = &node.children {
                for k in kids.iter() {
                    go(k, x, y, best);
                }
            }
        }
        let mut best = None;
        go(self, x, y, &mut best);
        best.map(|(_, p)| p)
    }
}

pub struct BloomFilter {
    bits: Vec<u64>,
    m_bits: usize,
    k: usize,
}

impl BloomFilter {
    pub fn new(m_bits: usize, k: usize) -> Self {
        let m = m_bits.max(64);
        let words = (m + 63) / 64;
        Self { bits: vec![0u64; words], m_bits: words * 64, k: k.clamp(1, 16) }
    }
    fn hashes(&self, item: &[u8]) -> (u64, u64) {
        let h = sha256_bytes(item);
        let mut a = [0u8; 8];
        let mut b = [0u8; 8];
        a.copy_from_slice(&h[0..8]);
        b.copy_from_slice(&h[8..16]);
        (u64::from_le_bytes(a), u64::from_le_bytes(b) | 1)
    }
    pub fn insert(&mut self, item: &[u8]) {
        let (h1, h2) = self.hashes(item);
        for i in 0..self.k {
            let idx = (h1.wrapping_add((i as u64).wrapping_mul(h2)) as usize) % self.m_bits;
            self.bits[idx / 64] |= 1u64 << (idx % 64);
        }
    }
    pub fn might_contain(&self, item: &[u8]) -> bool {
        let (h1, h2) = self.hashes(item);
        for i in 0..self.k {
            let idx = (h1.wrapping_add((i as u64).wrapping_mul(h2)) as usize) % self.m_bits;
            if (self.bits[idx / 64] & (1u64 << (idx % 64))) == 0 {
                return false;
            }
        }
        true
    }
}

pub struct LruCache<K: Eq + std::hash::Hash + Clone, V: Clone> {
    cap: usize,
    map: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> LruCache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self { cap: cap.max(1), map: HashMap::new(), order: VecDeque::new() }
    }
    pub fn get(&mut self, k: &K) -> Option<V> {
        let v = self.map.get(k)?.clone();
        self.order.retain(|x| x != k);
        self.order.push_back(k.clone());
        Some(v)
    }
    pub fn put(&mut self, k: K, v: V) {
        if self.map.contains_key(&k) {
            self.order.retain(|x| x != &k);
        } else if self.map.len() >= self.cap {
            if let Some(evict) = self.order.pop_front() {
                self.map.remove(&evict);
            }
        }
        self.order.push_back(k.clone());
        self.map.insert(k, v);
    }
    pub fn len(&self) -> usize { self.map.len() }
}

/// Minimal in-memory relational/document table database.
#[derive(Debug, Default, Clone)]
pub struct InMemoryDb {
    tables: BTreeMap<String, Vec<Json>>,
}

impl InMemoryDb {
    pub fn new() -> Self { Self::default() }
    pub fn insert(&mut self, table: &str, row: Json) {
        self.tables.entry(table.to_string()).or_default().push(row);
    }
    pub fn select_eq(&self, table: &str, field: &str, expected: &Json) -> Vec<Json> {
        self.tables
            .get(table)
            .map(|rows| rows.iter().filter(|r| r.get(field) == Some(expected)).cloned().collect())
            .unwrap_or_default()
    }
    pub fn delete_eq(&mut self, table: &str, field: &str, expected: &Json) -> usize {
        if let Some(rows) = self.tables.get_mut(table) {
            let before = rows.len();
            rows.retain(|r| r.get(field) != Some(expected));
            before - rows.len()
        } else {
            0
        }
    }
    pub fn count(&self, table: &str) -> usize {
        self.tables.get(table).map(|r| r.len()).unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust ML Inference Primitives
// ---------------------------------------------------------------------------

pub fn relu(x: f64) -> f64 { x.max(0.0) }
pub fn sigmoid(x: f64) -> f64 { 1.0 / (1.0 + (-x).exp()) }
pub fn gelu(x: f64) -> f64 {
    let k = (2.0 / std::f64::consts::PI).sqrt();
    0.5 * x * (1.0 + (k * (x + 0.044715 * x * x * x)).tanh())
}

pub fn softmax(xs: &[f64]) -> Vec<f64> {
    if xs.is_empty() { return Vec::new(); }
    let m = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = xs.iter().map(|x| (x - m).exp()).collect();
    let sum: f64 = exps.iter().sum();
    if sum == 0.0 { vec![0.0; xs.len()] } else { exps.into_iter().map(|e| e / sum).collect() }
}

pub fn layer_norm(xs: &[f64], eps: f64) -> Vec<f64> {
    if xs.is_empty() { return Vec::new(); }
    let mean = xs.iter().sum::<f64>() / xs.len() as f64;
    let var = xs.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / xs.len() as f64;
    let inv = 1.0 / (var + eps).sqrt();
    xs.iter().map(|x| (x - mean) * inv).collect()
}

pub fn dot(a: &[f64], b: &[f64]) -> Result<f64, String> {
    if a.len() != b.len() { return Err(format!("dot dimension mismatch: {} vs {}", a.len(), b.len())); }
    Ok(a.iter().zip(b).map(|(x, y)| x * y).sum())
}

pub fn cosine_sim(a: &[f64], b: &[f64]) -> Result<f64, String> {
    let d = dot(a, b)?;
    let na = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 { Ok(0.0) } else { Ok(d / (na * nb)) }
}

pub fn argmax(xs: &[f64]) -> Option<usize> {
    xs.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i)
}

pub fn matmul_flat(a: &[f64], b: &[f64], m: usize, k: usize, n: usize) -> Result<Vec<f64>, String> {
    if a.len() != m * k || b.len() != k * n {
        return Err("matmul shape mismatch".into());
    }
    let mut c = vec![0.0f64; m * n];
    for i in 0..m {
        for p in 0..k {
            let aip = a[i * k + p];
            for j in 0..n {
                c[i * n + j] += aip * b[p * n + j];
            }
        }
    }
    Ok(c)
}

pub fn dense_forward(x: &[f64], w: &[f64], bias: &[f64], out_dim: usize) -> Result<Vec<f64>, String> {
    let in_dim = x.len();
    if w.len() != out_dim * in_dim || bias.len() != out_dim {
        return Err("dense_forward shape mismatch".into());
    }
    let mut y = vec![0.0f64; out_dim];
    for o in 0..out_dim {
        let mut s = bias[o];
        for i in 0..in_dim {
            s += w[o * in_dim + i] * x[i];
        }
        y[o] = s;
    }
    Ok(y)
}

pub fn conv1d(signal: &[f64], kernel: &[f64]) -> Vec<f64> {
    if kernel.is_empty() || signal.len() < kernel.len() {
        return Vec::new();
    }
    let out_len = signal.len() - kernel.len() + 1;
    (0..out_len)
        .map(|i| kernel.iter().enumerate().map(|(j, k)| signal[i + j] * k).sum())
        .collect()
}

// ---------------------------------------------------------------------------
// Structured Concurrency Helpers (bounded, zero data races)
// ---------------------------------------------------------------------------

pub fn bounded_channel<T>(cap: usize) -> (mpsc::SyncSender<T>, mpsc::Receiver<T>) {
    mpsc::sync_channel(cap.clamp(1, 65_536))
}

pub fn par_map<T, R, F>(items: &[T], max_threads: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    let workers = max_threads.clamp(1, 8).min(n);
    if workers == 1 || n < 4 {
        return items.iter().map(&f).collect();
    }
    let chunk_size = (n + workers - 1) / workers;
    let mut out: Vec<Vec<R>> = Vec::with_capacity(workers);
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk_size)
            .map(|ch| {
                let f_ref = &f;
                s.spawn(move || ch.iter().map(f_ref).collect::<Vec<R>>())
            })
            .collect();
        for h in handles {
            if let Ok(part) = h.join() {
                out.push(part);
            }
        }
    });
    out.into_iter().flatten().collect()
}

// ---------------------------------------------------------------------------
// HTTP/1.1 & RFC 6455 WebSocket Frame Codecs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

pub fn http_parse_request(raw: &str) -> Result<HttpRequest, String> {
    let (head, body) = raw.split_once("\r\n\r\n").or_else(|| raw.split_once("\n\n")).unwrap_or((raw, ""));
    let mut lines = head.lines();
    let start = lines.next().ok_or("empty HTTP request")?;
    let mut parts = start.split_whitespace();
    let method = parts.next().ok_or("missing HTTP method")?.to_string();
    let path = parts.next().ok_or("missing HTTP path")?.to_string();
    let version = parts.next().unwrap_or("HTTP/1.1").to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok(HttpRequest { method, path, version, headers, body: body.to_string() })
}

pub fn http_format_response(status: u16, reason: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status, reason, content_type, body.len(), body
    )
}

pub fn ws_accept_key(client_key: &str) -> String {
    let combined = format!("{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11", client_key.trim());
    base64_encode(&sha1_bytes(combined.as_bytes()))
}

pub fn ws_encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | (opcode & 0x0F));
    let n = payload.len();
    if n < 126 {
        out.push(n as u8);
    } else if n <= u16::MAX as usize {
        out.push(126);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(n as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

pub fn ws_decode_frame(data: &[u8]) -> Result<(u8, Vec<u8>, usize), String> {
    if data.len() < 2 {
        return Err("truncated WS frame".into());
    }
    let opcode = data[0] & 0x0F;
    let masked = (data[1] & 0x80) != 0;
    let mut len = (data[1] & 0x7F) as usize;
    let mut pos = 2usize;
    if len == 126 {
        if data.len() < 4 { return Err("truncated WS u16 len".into()); }
        len = u16::from_be_bytes([data[2], data[3]]) as usize;
        pos = 4;
    } else if len == 127 {
        if data.len() < 10 { return Err("truncated WS u64 len".into()); }
        let mut b = [0u8; 8];
        b.copy_from_slice(&data[2..10]);
        len = usize::try_from(u64::from_be_bytes(b)).map_err(|_| "WS frame too large")?;
        pos = 10;
    }
    let mask = if masked {
        if pos + 4 > data.len() { return Err("truncated WS mask".into()); }
        let m = [data[pos], data[pos + 1], data[pos + 2], data[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };
    if len > 16 * 1024 * 1024 || pos + len > data.len() {
        return Err("WS payload truncated or exceeds 16 MB".into());
    }
    let mut payload = data[pos..pos + len].to_vec();
    if let Some(m) = mask {
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= m[i % 4];
        }
    }
    Ok((opcode, payload, pos + len))
}

// ---------------------------------------------------------------------------
// Sandboxed Filesystem I/O & Content-Addressed Module Digests
// ---------------------------------------------------------------------------

fn resolve_fs_path(rel_or_abs: &str) -> Result<PathBuf, String> {
    let root_raw = match env::var("ALEPH_FS_ROOT") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => env::current_dir().map_err(|e| e.to_string())?,
    };
    let root = fs::canonicalize(&root_raw).map_err(|e| e.to_string())?;
    let p = Path::new(rel_or_abs);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("path traversal '..' rejected in sandboxed FS".into());
    }
    let cand = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let mut probe = cand.as_path();
    while !probe.exists() {
        match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => probe = parent,
            _ => return Err("path escapes ALEPH_FS_ROOT".into()),
        }
    }
    let probe_c = fs::canonicalize(probe).map_err(|e| e.to_string())?;
    if !probe_c.starts_with(&root) {
        return Err(format!("path '{}' escapes ALEPH_FS_ROOT", rel_or_abs));
    }
    Ok(cand)
}

pub fn sandbox_fs_read(path: &str) -> Result<String, String> {
    let p = resolve_fs_path(path)?;
    let meta = fs::metadata(&p).map_err(|e| e.to_string())?;
    if meta.len() > 16 * 1024 * 1024 {
        return Err("file exceeds 16 MB read cap".into());
    }
    fs::read_to_string(&p).map_err(|e| e.to_string())
}

pub fn sandbox_fs_write(path: &str, content: &str, overwrite: bool) -> Result<(), String> {
    if content.len() > 16 * 1024 * 1024 {
        return Err("content exceeds 16 MB write cap".into());
    }
    let p = resolve_fs_path(path)?;
    if p.exists() && !overwrite {
        return Err(format!("refusing to overwrite existing file '{}'", p.display()));
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&p, content).map_err(|e| e.to_string())
}

pub fn sandbox_fs_list(dir: &str) -> Result<Vec<String>, String> {
    let p = resolve_fs_path(dir)?;
    let mut names = Vec::new();
    for entry in fs::read_dir(&p).map_err(|e| e.to_string())? {
        let e = entry.map_err(|e| e.to_string())?;
        names.push(e.file_name().to_string_lossy().to_string());
    }
    names.sort();
    Ok(names)
}

/// Content-addressed package entry (`sha256:<hex>`).
pub fn pkg_digest(src: &str) -> String {
    format!("sha256:{}", crate::math::applied::sha256_hex(src.as_bytes()))
}

pub fn pkg_verify_digest(src: &str, expected: &str) -> bool {
    pkg_digest(src) == expected.trim()
}
