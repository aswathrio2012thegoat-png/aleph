//! ALEPH Incremental Engine (AIE) — Phase 1.
//!
//! Pure, content-addressed, item-level compilation/verification cache with:
//! - Full 256-bit SHA-256 length-framed, variant-tagged cache keys (no `stat` metadata).
//! - Item-level dependency graph (`fn`, `struct`, `enum`, `prove`, `type`, `domain`, `import`).
//! - Deterministic transitive invalidation (editing one `fn` preserves unrelated cache hits).
//! - Persistent atomic on-disk cache (`tmp` -> `rename`, symlink refusal, self-checksum).
//! - Parallel independent query execution via `std::thread::scope` (zero external crates).

use crate::ast::*;
use crate::effects::{infer_effects, EffectSet};
use crate::json::{parse_json, Json};
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use crate::printer::format_program;
use crate::prover::ProofStatus;
use crate::span::Severity;
use crate::types::verify_program;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub const AIE_FORMAT_VERSION: u32 = 1;

/// Canonical length-framed, variant-tagged key builder hashed with full SHA-256.
pub struct KeyBuilder {
    buf: Vec<u8>,
}

impl KeyBuilder {
    pub fn new(domain: &str) -> Self {
        let mut kb = Self { buf: Vec::with_capacity(256) };
        kb.tag(0x01).bytes(b"AIE").u32(AIE_FORMAT_VERSION).str(domain);
        kb
    }

    pub fn tag(&mut self, t: u8) -> &mut Self {
        self.buf.push(t);
        self
    }

    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.push(0x02);
        self.buf.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.push(0x03);
        self.buf.extend_from_slice(&(b.len() as u64).to_be_bytes());
        self.buf.extend_from_slice(b);
        self
    }

    pub fn str(&mut self, s: &str) -> &mut Self {
        self.tag(0x04).bytes(s.as_bytes())
    }

    pub fn opt_str(&mut self, s: Option<&str>) -> &mut Self {
        match s {
            None => self.tag(0x10),
            Some(v) => self.tag(0x11).str(v),
        }
    }

    pub fn finish_hex(&self) -> String {
        sha256_hex(&self.buf)
    }
}

#[derive(Debug, Clone)]
pub struct ItemUnit {
    pub key_name: String,
    pub kind: &'static str,
    pub self_hash: String,
    pub closure_hash: String,
    pub direct_deps: BTreeSet<String>,
    pub item: Item,
}

#[derive(Debug, Clone)]
pub struct CachedVerdict {
    pub key_hex: String,
    pub item_name: String,
    pub item_kind: String,
    pub closure_hash: String,
    pub proved: usize,
    pub refuted: usize,
    pub unproved: usize,
    pub errors: usize,
    pub warnings: usize,
    pub effects: Vec<String>,
    pub diagnostics: Vec<String>,
}

impl CachedVerdict {
    fn payload_string(&self) -> String {
        let mut kb = KeyBuilder::new("verdict-checksum");
        kb.str(&self.key_hex)
            .str(&self.item_name)
            .str(&self.item_kind)
            .str(&self.closure_hash)
            .u32(self.proved as u32)
            .u32(self.refuted as u32)
            .u32(self.unproved as u32)
            .u32(self.errors as u32)
            .u32(self.warnings as u32);
        for e in &self.effects {
            kb.tag(0x20).str(e);
        }
        for d in &self.diagnostics {
            kb.tag(0x21).str(d);
        }
        kb.finish_hex()
    }

    pub fn to_json(&self) -> Json {
        let checksum = self.payload_string();
        Json::obj(vec![
            ("format_version", Json::Num(AIE_FORMAT_VERSION as f64)),
            ("key_hex", Json::s(&self.key_hex)),
            ("item_name", Json::s(&self.item_name)),
            ("item_kind", Json::s(&self.item_kind)),
            ("closure_hash", Json::s(&self.closure_hash)),
            ("proved", Json::Num(self.proved as f64)),
            ("refuted", Json::Num(self.refuted as f64)),
            ("unproved", Json::Num(self.unproved as f64)),
            ("errors", Json::Num(self.errors as f64)),
            ("warnings", Json::Num(self.warnings as f64)),
            ("effects", Json::Arr(self.effects.iter().map(|s| Json::s(s)).collect())),
            ("diagnostics", Json::Arr(self.diagnostics.iter().map(|s| Json::s(s)).collect())),
            ("checksum", Json::s(checksum)),
        ])
    }

    fn from_json(j: &Json) -> Option<Self> {
        if j.get("format_version")?.as_f64()? as u32 != AIE_FORMAT_VERSION {
            return None;
        }
        let v = Self {
            key_hex: j.get("key_hex")?.as_str()?.to_string(),
            item_name: j.get("item_name")?.as_str()?.to_string(),
            item_kind: j.get("item_kind")?.as_str()?.to_string(),
            closure_hash: j.get("closure_hash")?.as_str()?.to_string(),
            proved: j.get("proved")?.as_f64()? as usize,
            refuted: j.get("refuted")?.as_f64()? as usize,
            unproved: j.get("unproved")?.as_f64()? as usize,
            errors: j.get("errors")?.as_f64()? as usize,
            warnings: j.get("warnings")?.as_f64()? as usize,
            effects: j
                .get("effects")?
                .as_arr()?
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect(),
            diagnostics: j
                .get("diagnostics")?
                .as_arr()?
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect(),
        };
        let stored_chk = j.get("checksum")?.as_str()?;
        if stored_chk != v.payload_string() {
            return None;
        }
        Some(v)
    }
}

#[derive(Debug, Clone)]
pub struct AieRunReport {
    pub cache_dir: String,
    pub total_items: usize,
    pub hits: usize,
    pub misses: usize,
    pub jobs_used: usize,
    pub elapsed_ms: f64,
    pub proved: usize,
    pub refuted: usize,
    pub unproved: usize,
    pub errors: usize,
    pub warnings: usize,
    pub allow_unproved: bool,
    pub cache_bytes: u64,
    pub items: Vec<CachedVerdict>,
    pub hit_items: Vec<String>,
    pub miss_items: Vec<String>,
}

impl AieRunReport {
    pub fn hit_rate(&self) -> f64 {
        if self.total_items == 0 {
            0.0
        } else {
            self.hits as f64 / self.total_items as f64
        }
    }

    pub fn has_failure(&self, allow_unproved: bool) -> bool {
        self.errors > 0 || self.refuted > 0 || (!allow_unproved && self.unproved > 0)
    }

    pub fn has_errors(&self) -> bool {
        self.has_failure(self.allow_unproved)
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("format_version", Json::Num(AIE_FORMAT_VERSION as f64)),
            ("ok", Json::Bool(!self.has_errors())),
            ("allow_unproved", Json::Bool(self.allow_unproved)),
            ("cache_dir", Json::s(&self.cache_dir)),
            ("total_items", Json::Num(self.total_items as f64)),
            ("hits", Json::Num(self.hits as f64)),
            ("misses", Json::Num(self.misses as f64)),
            ("hit_rate", Json::Num(self.hit_rate())),
            ("jobs_used", Json::Num(self.jobs_used as f64)),
            ("elapsed_ms", Json::Num(self.elapsed_ms)),
            ("proved", Json::Num(self.proved as f64)),
            ("refuted", Json::Num(self.refuted as f64)),
            ("unproved", Json::Num(self.unproved as f64)),
            ("errors", Json::Num(self.errors as f64)),
            ("warnings", Json::Num(self.warnings as f64)),
            ("cache_bytes", Json::Num(self.cache_bytes as f64)),
            ("hit_items", Json::Arr(self.hit_items.iter().map(|s| Json::s(s)).collect())),
            ("miss_items", Json::Arr(self.miss_items.iter().map(|s| Json::s(s)).collect())),
            ("items", Json::Arr(self.items.iter().map(|v| v.to_json()).collect())),
        ])
    }
}

pub fn default_cache_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("ALEPH_CACHE_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".cache").join("aleph").join("aie-v1")
}

fn is_symlink_path(p: &Path) -> bool {
    fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(false)
}

fn is_valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn cache_entry_get(dir: &Path, key_hex: &str) -> Option<CachedVerdict> {
    if !is_valid_hex64(key_hex) || is_symlink_path(dir) {
        return None;
    }
    let p = dir.join(format!("{}.json", key_hex));
    if is_symlink_path(&p) || !p.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&p).ok()?;
    let j = parse_json(&raw).ok()?;
    let v = CachedVerdict::from_json(&j)?;
    if v.key_hex != key_hex {
        return None;
    }
    Some(v)
}

fn cache_entry_put(dir: &Path, v: &CachedVerdict) -> Result<(), String> {
    if !is_valid_hex64(&v.key_hex) {
        return Err("invalid cache key digest".into());
    }
    if is_symlink_path(dir) {
        return Err("refusing to write cache through symlink directory".into());
    }
    fs::create_dir_all(dir).map_err(|e| format!("cannot create cache dir: {}", e))?;
    let target = dir.join(format!("{}.json", v.key_hex));
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{}.{}.{}.json.tmp", v.key_hex, std::process::id(), seq));
    if is_symlink_path(&target) || is_symlink_path(&tmp) {
        return Err("refusing to overwrite symlink cache entry".into());
    }
    let content = v.to_json().stringify();
    fs::write(&tmp, content.as_bytes()).map_err(|e| format!("cache write failed: {}", e))?;
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cache atomic rename failed: {}", e));
    }
    Ok(())
}

pub fn cache_stats(dir: &Path) -> Json {
    if is_symlink_path(dir) || !dir.is_dir() {
        return Json::obj(vec![
            ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
            ("entries", Json::Num(0.0)),
            ("bytes", Json::Num(0.0)),
            ("tmp_files", Json::Num(0.0)),
        ]);
    }
    let mut entries = 0usize;
    let mut tmp_files = 0usize;
    let mut bytes = 0u64;
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if is_symlink_path(&p) || !p.is_file() {
                continue;
            }
            let sz = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with(".json") {
                entries += 1;
                bytes += sz;
            } else if name.ends_with(".tmp") {
                tmp_files += 1;
                bytes += sz;
            }
        }
    }
    Json::obj(vec![
        ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
        ("entries", Json::Num(entries as f64)),
        ("bytes", Json::Num(bytes as f64)),
        ("tmp_files", Json::Num(tmp_files as f64)),
    ])
}

pub fn cache_prune(dir: &Path) -> Result<Json, String> {
    if is_symlink_path(dir) {
        return Err("refusing to prune symlink cache directory".into());
    }
    if !dir.exists() {
        return Ok(Json::obj(vec![
            ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
            ("removed_entries", Json::Num(0.0)),
            ("freed_bytes", Json::Num(0.0)),
        ]));
    }
    let mut removed = 0usize;
    let mut freed = 0u64;
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if is_symlink_path(&p) || !p.is_file() {
                continue;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with(".json") || name.ends_with(".tmp") {
                let sz = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&p).is_ok() {
                    removed += 1;
                    freed += sz;
                }
            }
        }
    }
    Ok(Json::obj(vec![
        ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
        ("removed_entries", Json::Num(removed as f64)),
        ("freed_bytes", Json::Num(freed as f64)),
    ]))
}

/// Evict oldest-modified cache entries (`.json` / `.tmp`) until total size is <= `max_bytes`.
/// Uses `symlink_metadata` exclusively so symlinks are skipped and symlink cache dirs are refused.
pub fn cache_prune_to_max_bytes(dir: &Path, max_bytes: u64) -> Result<Json, String> {
    if is_symlink_path(dir) {
        return Err("refusing to prune symlink cache directory".into());
    }
    if !dir.exists() {
        return Ok(Json::obj(vec![
            ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
            ("max_bytes", Json::Num(max_bytes as f64)),
            ("removed_entries", Json::Num(0.0)),
            ("freed_bytes", Json::Num(0.0)),
            ("remaining_entries", Json::Num(0.0)),
            ("remaining_bytes", Json::Num(0.0)),
        ]));
    }
    if !dir.is_dir() {
        return Err("cache path is not a directory".into());
    }

    let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    let mut total_bytes: u64 = 0;
    let rd = fs::read_dir(dir).map_err(|e| format!("cannot read cache dir: {}", e))?;
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !(name.ends_with(".json") || name.ends_with(".tmp")) {
            continue;
        }
        let sz = meta.len();
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(sz);
        files.push((mtime, p, sz));
    }

    // Oldest modification time first; deterministic path tie-breaker.
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut removed = 0usize;
    let mut freed = 0u64;
    let mut remaining_bytes = total_bytes;
    let mut remaining_entries = files.len();

    for (_, p, sz) in files {
        if remaining_bytes <= max_bytes {
            break;
        }
        if is_symlink_path(&p) {
            continue;
        }
        if fs::remove_file(&p).is_ok() {
            removed += 1;
            freed = freed.saturating_add(sz);
            remaining_bytes = remaining_bytes.saturating_sub(sz);
            remaining_entries = remaining_entries.saturating_sub(1);
        }
    }

    Ok(Json::obj(vec![
        ("cache_dir", Json::s(dir.to_string_lossy().as_ref())),
        ("max_bytes", Json::Num(max_bytes as f64)),
        ("removed_entries", Json::Num(removed as f64)),
        ("freed_bytes", Json::Num(freed as f64)),
        ("remaining_entries", Json::Num(remaining_entries as f64)),
        ("remaining_bytes", Json::Num(remaining_bytes as f64)),
    ]))
}

fn item_identity(it: &Item, idx: usize) -> (&'static str, String) {
    match it {
        Item::Fn(f) => ("fn", f.name.clone()),
        Item::Prove(p) => ("prove", format!("prove::{}", p.name)),
        Item::Struct(s) => ("struct", format!("struct::{}", s.name)),
        Item::Enum(e) => ("enum", format!("enum::{}", e.name)),
        Item::TypeAlias(t) => ("type", format!("type::{}", t.name)),
        Item::Import(i) => ("import", format!("import::{}", i.path)),
        Item::GlobalLet(l) => ("let", format!("let::{}", l.name)),
        Item::Domain(d) => ("domain", format!("domain::{}::{}", d.name, idx)),
    }
}

fn collect_type_deps(ty: &TypeExpr, known: &BTreeSet<String>, deps: &mut BTreeSet<String>) {
    match &ty.kind {
        TypeKind::Named(n) => {
            if known.contains(&format!("struct::{}", n)) {
                deps.insert(format!("struct::{}", n));
            }
            if known.contains(&format!("enum::{}", n)) {
                deps.insert(format!("enum::{}", n));
            }
            if known.contains(&format!("type::{}", n)) {
                deps.insert(format!("type::{}", n));
            }
        }
        TypeKind::List(t) | TypeKind::Option(t) => collect_type_deps(t, known, deps),
        TypeKind::Map(k, v) | TypeKind::Result(k, v) => {
            collect_type_deps(k, known, deps);
            collect_type_deps(v, known, deps);
        }
        TypeKind::Tuple(ts) => {
            for t in ts {
                collect_type_deps(t, known, deps);
            }
        }
        _ => {}
    }
}

fn collect_expr_deps(e: &Expr, known: &BTreeSet<String>, deps: &mut BTreeSet<String>) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            if known.contains(name) {
                deps.insert(name.clone());
            }
            for a in args {
                collect_expr_deps(&a.value, known, deps);
            }
        }
        ExprKind::StructInit { name, fields } => {
            let k = format!("struct::{}", name);
            if known.contains(&k) {
                deps.insert(k);
            }
            for (_, v) in fields {
                collect_expr_deps(v, known, deps);
            }
        }
        ExprKind::VariantInit { enum_name, args, .. } => {
            let k = format!("enum::{}", enum_name);
            if known.contains(&k) {
                deps.insert(k);
            }
            for a in args {
                collect_expr_deps(a, known, deps);
            }
        }
        ExprKind::Var(v) => {
            let k = format!("let::{}", v);
            if known.contains(&k) {
                deps.insert(k);
            }
        }
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::Range(lhs, rhs)
        | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_expr_deps(lhs, known, deps);
            collect_expr_deps(rhs, known, deps);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) | ExprKind::Field { target: expr, .. } => {
            collect_expr_deps(expr, known, deps);
        }
        ExprKind::Index { target, index } => {
            collect_expr_deps(target, known, deps);
            collect_expr_deps(index, known, deps);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                collect_expr_deps(x, known, deps);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                collect_expr_deps(k, known, deps);
                collect_expr_deps(v, known, deps);
            }
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_deps(cond, known, deps);
            collect_block_deps(then_br, known, deps);
            if let Some(el) = else_br {
                collect_block_deps(el, known, deps);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_expr_deps(scrutinee, known, deps);
            for a in arms {
                collect_expr_deps(&a.body, known, deps);
            }
        }
        ExprKind::Block(b) => collect_block_deps(b, known, deps),
        _ => {}
    }
}

fn collect_block_deps(b: &Block, known: &BTreeSet<String>, deps: &mut BTreeSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => {
                if let Some(ty) = &l.ty {
                    collect_type_deps(ty, known, deps);
                }
                collect_expr_deps(&l.init, known, deps);
            }
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index {
                    collect_expr_deps(i, known, deps);
                }
                collect_expr_deps(value, known, deps);
            }
            Stmt::Assert { cond, .. } => collect_expr_deps(cond, known, deps),
            Stmt::Return { value: Some(v), .. } | Stmt::Out { value: v, .. } | Stmt::Expr { expr: v, .. } => {
                collect_expr_deps(v, known, deps);
            }
            Stmt::For { start, end, inv, body, .. } => {
                collect_expr_deps(start, known, deps);
                collect_expr_deps(end, known, deps);
                if let Some(i) = inv {
                    collect_expr_deps(i, known, deps);
                }
                collect_block_deps(body, known, deps);
            }
            Stmt::While { cond, inv, body, .. } => {
                collect_expr_deps(cond, known, deps);
                if let Some(i) = inv {
                    collect_expr_deps(i, known, deps);
                }
                collect_block_deps(body, known, deps);
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_deps(t, known, deps);
    }
}

fn collect_item_deps(it: &Item, known: &BTreeSet<String>) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    match it {
        Item::Fn(f) => {
            for p in &f.params {
                collect_type_deps(&p.ty, known, &mut deps);
            }
            if let Some(r) = &f.ret {
                collect_type_deps(r, known, &mut deps);
            }
            for e in &f.pres {
                collect_expr_deps(e, known, &mut deps);
            }
            for e in &f.posts {
                collect_expr_deps(e, known, &mut deps);
            }
            if let Some(d) = &f.decreases {
                collect_expr_deps(d, known, &mut deps);
            }
            collect_block_deps(&f.body, known, &mut deps);
            deps.remove(&f.name);
        }
        Item::Prove(p) => {
            for pr in &p.params {
                collect_type_deps(&pr.ty, known, &mut deps);
            }
            for e in &p.pres {
                collect_expr_deps(e, known, &mut deps);
            }
            collect_expr_deps(&p.goal, known, &mut deps);
        }
        Item::Struct(s) => {
            for f in &s.fields {
                collect_type_deps(&f.ty, known, &mut deps);
            }
            deps.remove(&format!("struct::{}", s.name));
        }
        Item::Enum(e) => {
            for v in &e.variants {
                for t in &v.payload {
                    collect_type_deps(t, known, &mut deps);
                }
            }
            deps.remove(&format!("enum::{}", e.name));
        }
        Item::TypeAlias(t) => collect_type_deps(&t.ty, known, &mut deps),
        Item::GlobalLet(l) => {
            if let Some(ty) = &l.ty {
                collect_type_deps(ty, known, &mut deps);
            }
            collect_expr_deps(&l.init, known, &mut deps);
        }
        Item::Domain(d) => {
            for ent in &d.entries {
                if let DomainEntry::Action { body, .. } | DomainEntry::Handler { body, .. } = ent {
                    collect_block_deps(body, known, &mut deps);
                } else if let DomainEntry::State { init, .. } = ent {
                    collect_expr_deps(init, known, &mut deps);
                }
            }
        }
        Item::Import(_) => {}
    }
    deps
}

/// Build item units with AST-canonical self hashes (immune to comment/whitespace churn)
/// and transitive dependency closure hashes via fixed-point iteration.
pub fn build_item_units(prog: &Program) -> Vec<ItemUnit> {
    let mut known = BTreeSet::new();
    let mut meta: Vec<(&'static str, String, Item)> = Vec::with_capacity(prog.items.len());
    for (idx, it) in prog.items.iter().enumerate() {
        let (kind, name) = item_identity(it, idx);
        known.insert(name.clone());
        meta.push((kind, name, it.clone()));
    }

    let mut units: Vec<ItemUnit> = meta
        .into_iter()
        .map(|(kind, key_name, item)| {
            let canon = format_program(&Program { items: vec![item.clone()] });
            let mut kb = KeyBuilder::new("item-self");
            kb.str(kind).str(&key_name).str(&canon);
            let self_hash = kb.finish_hex();
            let direct_deps = collect_item_deps(&item, &known);
            ItemUnit {
                key_name,
                kind,
                self_hash: self_hash.clone(),
                closure_hash: self_hash,
                direct_deps,
                item,
            }
        })
        .collect();

    // Fixed-point transitive closure digest (handles recursion & SCCs deterministically).
    let max_rounds = units.len().saturating_add(1).min(64);
    for _ in 0..max_rounds {
        let snapshot: BTreeMap<String, String> = units
            .iter()
            .map(|u| (u.key_name.clone(), u.closure_hash.clone()))
            .collect();
        let mut changed = false;
        for u in &mut units {
            let mut kb = KeyBuilder::new("item-closure");
            kb.str(u.kind).str(&u.key_name).str(&u.self_hash);
            for d in &u.direct_deps {
                let dh = snapshot.get(d).map(String::as_str).unwrap_or("");
                kb.tag(0x30).str(d).str(dh);
            }
            let next = kb.finish_hex();
            if next != u.closure_hash {
                u.closure_hash = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    units
}

fn collect_transitive_deps<'a>(
    start: &str,
    by_name: &'a BTreeMap<String, ItemUnit>,
    out: &mut BTreeSet<String>,
) {
    if !out.insert(start.to_string()) {
        return;
    }
    if let Some(u) = by_name.get(start) {
        for d in &u.direct_deps {
            collect_transitive_deps(d, by_name, out);
        }
    }
}

fn verify_single_unit(unit: &ItemUnit, by_name: &BTreeMap<String, ItemUnit>) -> CachedVerdict {
    // Build minimal closed slice program containing only this unit and its transitive deps.
    let mut needed = BTreeSet::new();
    collect_transitive_deps(&unit.key_name, by_name, &mut needed);
    let mut items = Vec::with_capacity(needed.len());
    for (name, u) in by_name {
        if needed.contains(name) {
            items.push(u.item.clone());
        }
    }
    let slice_prog = Program { items };
    let vrep = verify_program(&slice_prog);
    let effs = infer_effects(&slice_prog);
    let target_eff = effs.get(&unit.key_name).copied().unwrap_or(EffectSet::PURE);

    // Count proofs/diagnostics attributed to this item (or global when single item).
    let proved = vrep.proofs.iter().filter(|p| p.status == ProofStatus::Proved).count();
    let refuted = vrep.proofs.iter().filter(|p| p.status == ProofStatus::Refuted).count();
    let unproved = vrep.proofs.iter().filter(|p| p.status == ProofStatus::Unproved).count();
    let errors = vrep.diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = vrep.diagnostics.iter().filter(|d| d.severity == Severity::Warning).count();
    let diagnostics: Vec<String> = vrep.diagnostics.iter().map(|d| d.to_string()).collect();

    CachedVerdict {
        key_hex: unit.closure_hash.clone(),
        item_name: unit.key_name.clone(),
        item_kind: unit.kind.to_string(),
        closure_hash: unit.closure_hash.clone(),
        proved,
        refuted,
        unproved,
        errors,
        warnings,
        effects: target_eff.names().into_iter().map(String::from).collect(),
        diagnostics,
    }
}

/// Run incremental item-level verification with persistent disk cache and parallel workers.
/// Keeps backward-compatible behavior (`allow_unproved = true`); use [`incremental_check_with_policy`]
/// with `allow_unproved = false` (or [`AieRunReport::has_failure`]) to fail closed on unproved items.
pub fn incremental_check(src: &str, cache_dir: &Path, jobs: usize) -> Result<AieRunReport, String> {
    incremental_check_with_policy(src, cache_dir, jobs, true)
}

/// Run incremental item-level verification with explicit `allow_unproved` fail-closed policy.
/// Rejects symlink cache directories immediately.
pub fn incremental_check_with_policy(
    src: &str,
    cache_dir: &Path,
    jobs: usize,
    allow_unproved: bool,
) -> Result<AieRunReport, String> {
    if is_symlink_path(cache_dir) {
        return Err("refusing to use symlink cache directory".into());
    }
    let t0 = Instant::now();
    let prog = parse(src).map_err(|d| d.to_string())?;
    let units = build_item_units(&prog);
    let by_name: BTreeMap<String, ItemUnit> = units
        .iter()
        .map(|u| (u.key_name.clone(), u.clone()))
        .collect();

    let mut hit_map: BTreeMap<String, CachedVerdict> = BTreeMap::new();
    let mut miss_units: Vec<ItemUnit> = Vec::new();
    let mut hit_items = Vec::new();
    let mut miss_items = Vec::new();

    for u in &units {
        if let Some(cached) = cache_entry_get(cache_dir, &u.closure_hash) {
            hit_items.push(u.key_name.clone());
            hit_map.insert(u.key_name.clone(), cached);
        } else {
            miss_items.push(u.key_name.clone());
            miss_units.push(u.clone());
        }
    }

    let eff_jobs = jobs.clamp(1, 16).min(miss_units.len().max(1));
    if !miss_units.is_empty() {
        let mut computed: Vec<CachedVerdict> = Vec::with_capacity(miss_units.len());
        if eff_jobs <= 1 || miss_units.len() <= 1 {
            for u in &miss_units {
                computed.push(verify_single_unit(u, &by_name));
            }
        } else {
            let chunk_size = (miss_units.len() + eff_jobs - 1) / eff_jobs;
            let partial_vecs: Vec<Vec<CachedVerdict>> = std::thread::scope(|s| {
                let handles: Vec<_> = miss_units
                    .chunks(chunk_size)
                    .map(|chunk| {
                        let by_ref = &by_name;
                        s.spawn(move || {
                            chunk.iter().map(|u| verify_single_unit(u, by_ref)).collect::<Vec<_>>()
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
            });
            for pv in partial_vecs {
                computed.extend(pv);
            }
        }
        for v in computed {
            let _ = cache_entry_put(cache_dir, &v);
            hit_map.insert(v.item_name.clone(), v);
        }
    }

    // Preserve deterministic unit order.
    let mut items = Vec::with_capacity(units.len());
    let (mut proved, mut refuted, mut unproved, mut errors, mut warnings) = (0, 0, 0, 0, 0);
    for u in &units {
        if let Some(v) = hit_map.remove(&u.key_name) {
            proved += v.proved;
            refuted += v.refuted;
            unproved += v.unproved;
            errors += v.errors;
            warnings += v.warnings;
            items.push(v);
        }
    }

    let st = cache_stats(cache_dir);
    let cache_bytes = st.get("bytes").and_then(|x| x.as_f64()).unwrap_or(0.0) as u64;
    Ok(AieRunReport {
        cache_dir: cache_dir.to_string_lossy().to_string(),
        total_items: units.len(),
        hits: hit_items.len(),
        misses: miss_items.len(),
        jobs_used: eff_jobs,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        proved,
        refuted,
        unproved,
        errors,
        warnings,
        allow_unproved,
        cache_bytes,
        items,
        hit_items,
        miss_items,
    })
}

/// Fail-closed parallel multi-file workspace incremental checker via `std::thread::scope`.
/// Rejects symlink cache directories and symlink input files.
pub fn incremental_check_files(
    paths: &[PathBuf],
    cache_dir: &Path,
    jobs: usize,
) -> Result<Json, String> {
    incremental_check_files_with_policy(paths, cache_dir, jobs, false)
}

/// Parallel multi-file workspace incremental checker with explicit `allow_unproved` policy.
pub fn incremental_check_files_with_policy(
    paths: &[PathBuf],
    cache_dir: &Path,
    jobs: usize,
    allow_unproved: bool,
) -> Result<Json, String> {
    if is_symlink_path(cache_dir) {
        return Err("refusing to use symlink cache directory".into());
    }
    let t0 = Instant::now();
    if paths.is_empty() {
        let st = cache_stats(cache_dir);
        let cache_bytes = st.get("bytes").and_then(|x| x.as_f64()).unwrap_or(0.0) as u64;
        return Ok(Json::obj(vec![
            ("format_version", Json::Num(AIE_FORMAT_VERSION as f64)),
            ("ok", Json::Bool(true)),
            ("allow_unproved", Json::Bool(allow_unproved)),
            ("cache_dir", Json::s(cache_dir.to_string_lossy().as_ref())),
            ("files_checked", Json::Num(0.0)),
            ("jobs_used", Json::Num(0.0)),
            ("total_items", Json::Num(0.0)),
            ("hits", Json::Num(0.0)),
            ("misses", Json::Num(0.0)),
            ("hit_rate", Json::Num(0.0)),
            ("proved", Json::Num(0.0)),
            ("refuted", Json::Num(0.0)),
            ("unproved", Json::Num(0.0)),
            ("errors", Json::Num(0.0)),
            ("warnings", Json::Num(0.0)),
            ("io_errors", Json::Num(0.0)),
            ("elapsed_ms", Json::Num(t0.elapsed().as_secs_f64() * 1000.0)),
            ("cache_bytes", Json::Num(cache_bytes as f64)),
            ("files", Json::Arr(Vec::new())),
        ]));
    }

    fn check_one_file(path: &Path, cache_dir: &Path, allow_unproved: bool) -> Result<AieRunReport, String> {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("cannot stat '{}': {}", path.display(), e))?;
        if meta.file_type().is_symlink() {
            return Err(format!("refusing to read symlink source file '{}'", path.display()));
        }
        if !meta.file_type().is_file() {
            return Err(format!("source path is not a regular file '{}'", path.display()));
        }
        let src = fs::read_to_string(path)
            .map_err(|e| format!("failed to read '{}': {}", path.display(), e))?;
        incremental_check_with_policy(&src, cache_dir, 1, allow_unproved)
    }

    let indexed: Vec<(usize, &PathBuf)> = paths.iter().enumerate().collect();
    let eff_jobs = jobs.clamp(1, 16).min(indexed.len());
    let mut outcomes: Vec<(usize, String, Result<AieRunReport, String>)> =
        Vec::with_capacity(indexed.len());

    if eff_jobs <= 1 || indexed.len() <= 1 {
        for (idx, p) in indexed {
            outcomes.push((idx, p.to_string_lossy().to_string(), check_one_file(p, cache_dir, allow_unproved)));
        }
    } else {
        let chunk_size = (indexed.len() + eff_jobs - 1) / eff_jobs;
        let parts: Vec<Vec<(usize, String, Result<AieRunReport, String>)>> =
            std::thread::scope(|s| {
                let handles: Vec<_> = indexed
                    .chunks(chunk_size)
                    .map(|chunk| {
                        let chunk_vec: Vec<(usize, PathBuf)> =
                            chunk.iter().map(|(i, p)| (*i, (*p).clone())).collect();
                        s.spawn(move || {
                            chunk_vec
                                .into_iter()
                                .map(|(idx, p)| {
                                    let res = check_one_file(&p, cache_dir, allow_unproved);
                                    (idx, p.to_string_lossy().to_string(), res)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .enumerate()
                    .map(|(ci, h)| {
                        h.join().unwrap_or_else(|_| {
                            indexed
                                .chunks(chunk_size)
                                .nth(ci)
                                .unwrap_or(&[])
                                .iter()
                                .map(|(idx, p)| {
                                    (
                                        *idx,
                                        p.to_string_lossy().to_string(),
                                        Err("worker thread panicked".into()),
                                    )
                                })
                                .collect()
                        })
                    })
                    .collect()
            });
        for pv in parts {
            outcomes.extend(pv);
        }
    }

    outcomes.sort_by_key(|(idx, _, _)| *idx);

    let mut total_items = 0usize;
    let mut total_hits = 0usize;
    let mut total_misses = 0usize;
    let mut total_proved = 0usize;
    let mut total_refuted = 0usize;
    let mut total_unproved = 0usize;
    let mut total_errors = 0usize;
    let mut total_warnings = 0usize;
    let mut io_errors = 0usize;
    let mut file_entries = Vec::with_capacity(outcomes.len());

    for (_, path_str, res) in outcomes {
        match res {
            Ok(rep) => {
                let file_ok = !rep.has_failure(allow_unproved);
                total_items += rep.total_items;
                total_hits += rep.hits;
                total_misses += rep.misses;
                total_proved += rep.proved;
                total_refuted += rep.refuted;
                total_unproved += rep.unproved;
                total_errors += rep.errors;
                total_warnings += rep.warnings;
                file_entries.push(Json::obj(vec![
                    ("path", Json::s(path_str)),
                    ("ok", Json::Bool(file_ok)),
                    ("report", rep.to_json()),
                ]));
            }
            Err(err) => {
                io_errors += 1;
                file_entries.push(Json::obj(vec![
                    ("path", Json::s(path_str)),
                    ("ok", Json::Bool(false)),
                    ("error", Json::s(err)),
                ]));
            }
        }
    }

    let hit_rate = if total_items == 0 {
        0.0
    } else {
        total_hits as f64 / total_items as f64
    };
    let ok = io_errors == 0
        && total_errors == 0
        && total_refuted == 0
        && (allow_unproved || total_unproved == 0);
    let st = cache_stats(cache_dir);
    let cache_bytes = st.get("bytes").and_then(|x| x.as_f64()).unwrap_or(0.0) as u64;

    Ok(Json::obj(vec![
        ("format_version", Json::Num(AIE_FORMAT_VERSION as f64)),
        ("ok", Json::Bool(ok)),
        ("allow_unproved", Json::Bool(allow_unproved)),
        ("cache_dir", Json::s(cache_dir.to_string_lossy().as_ref())),
        ("files_checked", Json::Num(paths.len() as f64)),
        ("jobs_used", Json::Num(eff_jobs as f64)),
        ("total_items", Json::Num(total_items as f64)),
        ("hits", Json::Num(total_hits as f64)),
        ("misses", Json::Num(total_misses as f64)),
        ("hit_rate", Json::Num(hit_rate)),
        ("proved", Json::Num(total_proved as f64)),
        ("refuted", Json::Num(total_refuted as f64)),
        ("unproved", Json::Num(total_unproved as f64)),
        ("errors", Json::Num(total_errors as f64)),
        ("warnings", Json::Num(total_warnings as f64)),
        ("io_errors", Json::Num(io_errors as f64)),
        ("elapsed_ms", Json::Num(t0.elapsed().as_secs_f64() * 1000.0)),
        ("cache_bytes", Json::Num(cache_bytes as f64)),
        ("files", Json::Arr(file_entries)),
    ]))
}
