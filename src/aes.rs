//! ALEPH Effect System & Capability Injection (AES) — Phase 3.
//!
//! Builds cleanly on top of `crate::effects` (preserving `E218` and all 7 existing effect bits):
//! - Typed capability set (`Cap`: `Io`, `Fs`, `Net`, `Conc`, `Mut`, `Hole`, `Agent`, `Clock`, `Random`, `Db`, `Env`, `UnsafeFfi`).
//! - Typed failure rows (`FailureKind`: `DivZero`, `DomainError`, `AssertFail`, `IoError`, `NetError`, `TryPropagate`, `Custom`).
//! - Compile-time service injection & scoped provider verification (`C001` ceiling exceeded, `C002` missing provider).
//! - Deterministic in-memory mocks for tests (`MockFs`, `MockClock`, `MockNetwork`, `MockRng`).

use crate::ast::*;
use crate::effects::{
    infer_effects, EFF_AGENT, EFF_CONC, EFF_FS, EFF_HOLE, EFF_IO, EFF_MUT, EFF_NET,
};
use crate::json::Json;
use crate::math::applied::sha256_hex;
use crate::span::{Diagnostic, Severity, Span};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cap {
    Io,
    Fs,
    Net,
    Conc,
    Mut,
    Hole,
    Agent,
    Clock,
    Random,
    Db,
    Env,
    UnsafeFfi,
}

impl Cap {
    pub fn as_str(self) -> &'static str {
        match self {
            Cap::Io => "io",
            Cap::Fs => "fs",
            Cap::Net => "net",
            Cap::Conc => "conc",
            Cap::Mut => "mut",
            Cap::Hole => "hole",
            Cap::Agent => "agent",
            Cap::Clock => "clock",
            Cap::Random => "random",
            Cap::Db => "db",
            Cap::Env => "env",
            Cap::UnsafeFfi => "unsafe_ffi",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "io" | "stdio" => Some(Cap::Io),
            "fs" | "filesystem" => Some(Cap::Fs),
            "net" | "network" | "http" => Some(Cap::Net),
            "conc" | "concurrency" | "scheduler" => Some(Cap::Conc),
            "mut" | "state" => Some(Cap::Mut),
            "hole" => Some(Cap::Hole),
            "agent" => Some(Cap::Agent),
            "clock" | "time" => Some(Cap::Clock),
            "random" | "rng" => Some(Cap::Random),
            "db" | "database" => Some(Cap::Db),
            "env" => Some(Cap::Env),
            "unsafe_ffi" | "ffi" => Some(Cap::UnsafeFfi),
            _ => None,
        }
    }

    pub fn is_host_service(self) -> bool {
        matches!(
            self,
            Cap::Fs | Cap::Net | Cap::Clock | Cap::Random | Cap::Db | Cap::Env | Cap::UnsafeFfi
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FailureKind {
    DivZero,
    DomainError,
    AssertFail,
    IoError,
    NetError,
    TryPropagate,
    Custom(String),
}

impl FailureKind {
    pub fn label(&self) -> String {
        match self {
            FailureKind::DivZero => "div_zero".into(),
            FailureKind::DomainError => "domain_error".into(),
            FailureKind::AssertFail => "assert_fail".into(),
            FailureKind::IoError => "io_error".into(),
            FailureKind::NetError => "net_error".into(),
            FailureKind::TryPropagate => "try_propagate".into(),
            FailureKind::Custom(n) => format!("fail:{}", n),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FnCapSummary {
    pub name: String,
    pub caps: BTreeSet<Cap>,
    pub failures: BTreeSet<FailureKind>,
    pub provided_services: BTreeSet<Cap>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AesReport {
    pub functions: BTreeMap<String, FnCapSummary>,
    pub diagnostics: Vec<Diagnostic>,
}

impl AesReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn to_json(&self) -> Json {
        let fns: Vec<(String, Json)> = self
            .functions
            .iter()
            .map(|(name, s)| {
                let caps = s.caps.iter().map(|c| Json::s(c.as_str())).collect();
                let fails = s.failures.iter().map(|f| Json::s(f.label())).collect();
                let prov = s.provided_services.iter().map(|c| Json::s(c.as_str())).collect();
                (
                    name.clone(),
                    Json::obj(vec![
                        ("caps", Json::Arr(caps)),
                        ("failures", Json::Arr(fails)),
                        ("provided", Json::Arr(prov)),
                    ]),
                )
            })
            .collect();
        let diags: Vec<Json> = self
            .diagnostics
            .iter()
            .map(|d| {
                Json::obj(vec![
                    ("code", Json::s(d.code)),
                    ("severity", Json::s(format!("{:?}", d.severity))),
                    ("line", Json::Num(d.span.line as f64)),
                    ("col", Json::Num(d.span.col as f64)),
                    ("message", Json::s(&d.message)),
                ])
            })
            .collect();
        Json::obj(vec![
            ("ok", Json::Bool(!self.has_errors())),
            ("error_count", Json::Num(self.diagnostics.iter().filter(|d| d.severity == Severity::Error).count() as f64)),
            ("functions", Json::Obj(fns)),
            ("diagnostics", Json::Arr(diags)),
        ])
    }
}

fn builtin_caps_and_failures(name: &str, caps: &mut BTreeSet<Cap>, fails: &mut BTreeSet<FailureKind>) {
    match name {
        "clock_now" | "clock_ms" | "time_now" | "sleep_ms" => {
            caps.insert(Cap::Clock);
        }
        "rand_u64" | "rand_int" | "rand_float" | "random_bytes" => {
            caps.insert(Cap::Random);
        }
        "env_get" | "env_set" | "env_vars" => {
            caps.insert(Cap::Env);
        }
        "db_open" | "db_new" | "db_insert" | "db_delete" | "db_query" | "db_close" => {
            caps.insert(Cap::Db);
            fails.insert(FailureKind::IoError);
        }
        "ffi_call" | "unsafe_call" => {
            caps.insert(Cap::UnsafeFfi);
        }
        "fs_read" | "fs_write" | "fs_list" | "fs_delete" | "fs_exists" | "fs_open" | "fs_close" => {
            caps.insert(Cap::Fs);
            fails.insert(FailureKind::IoError);
        }
        "http_parse_req" | "http_format_resp" | "http_get" | "http_post" | "ws_accept_key"
        | "ws_encode_hex" | "ws_decode_hex" => {
            caps.insert(Cap::Net);
            fails.insert(FailureKind::NetError);
        }
        "sqrt" | "log" | "ln" | "acos" | "asin" => {
            fails.insert(FailureKind::DomainError);
        }
        "fail" | "panic" | "err" => {
            fails.insert(FailureKind::Custom("explicit".into()));
        }
        _ => {}
    }
}

fn scan_block(
    b: &Block,
    caps: &mut BTreeSet<Cap>,
    fails: &mut BTreeSet<FailureKind>,
    provided: &mut BTreeSet<Cap>,
    callees: &mut BTreeSet<String>,
) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => scan_expr(&l.init, caps, fails, provided, callees),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index {
                    scan_expr(i, caps, fails, provided, callees);
                }
                scan_expr(value, caps, fails, provided, callees);
            }
            Stmt::Assert { cond, .. } => {
                fails.insert(FailureKind::AssertFail);
                scan_expr(cond, caps, fails, provided, callees);
            }
            Stmt::Out { value, .. } => {
                caps.insert(Cap::Io);
                scan_expr(value, caps, fails, provided, callees);
            }
            Stmt::Return { value: Some(v), .. } | Stmt::Expr { expr: v, .. } => {
                scan_expr(v, caps, fails, provided, callees);
            }
            Stmt::For { start, end, body, .. } => {
                scan_expr(start, caps, fails, provided, callees);
                scan_expr(end, caps, fails, provided, callees);
                scan_block(body, caps, fails, provided, callees);
            }
            Stmt::While { cond, body, .. } => {
                scan_expr(cond, caps, fails, provided, callees);
                scan_block(body, caps, fails, provided, callees);
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(t) = &b.tail {
        scan_expr(t, caps, fails, provided, callees);
    }
}

fn scan_expr(
    e: &Expr,
    caps: &mut BTreeSet<Cap>,
    fails: &mut BTreeSet<FailureKind>,
    provided: &mut BTreeSet<Cap>,
    callees: &mut BTreeSet<String>,
) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            if name == "provide" {
                // `provide("fs", ...)` or `provide("clock", ...)` marks scoped service injection.
                if let Some(first) = args.first() {
                    if let ExprKind::Str(s) = &first.value.kind {
                        for part in s.split(',') {
                            if let Some(c) = Cap::parse(part) {
                                provided.insert(c);
                            }
                        }
                    }
                }
            } else {
                builtin_caps_and_failures(name, caps, fails);
                callees.insert(name.clone());
            }
            for a in args {
                scan_expr(&a.value, caps, fails, provided, callees);
            }
        }
        ExprKind::Try(inner) => {
            fails.insert(FailureKind::TryPropagate);
            scan_expr(inner, caps, fails, provided, callees);
        }
        ExprKind::Binary { op, lhs, rhs } => {
            if matches!(op, BinOp::Div | BinOp::Mod) {
                fails.insert(FailureKind::DivZero);
            }
            scan_expr(lhs, caps, fails, provided, callees);
            scan_expr(rhs, caps, fails, provided, callees);
        }
        ExprKind::Unary { expr, .. } | ExprKind::Field { target: expr, .. } => {
            scan_expr(expr, caps, fails, provided, callees);
        }
        ExprKind::Index { target, index } => {
            scan_expr(target, caps, fails, provided, callees);
            scan_expr(index, caps, fails, provided, callees);
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => {
            for x in xs {
                scan_expr(x, caps, fails, provided, callees);
            }
        }
        ExprKind::Map(pairs) => {
            for (k, v) in pairs {
                scan_expr(k, caps, fails, provided, callees);
                scan_expr(v, caps, fails, provided, callees);
            }
        }
        ExprKind::StructInit { fields, .. } => {
            for (_, v) in fields {
                scan_expr(v, caps, fails, provided, callees);
            }
        }
        ExprKind::VariantInit { args, .. } => {
            for a in args {
                scan_expr(a, caps, fails, provided, callees);
            }
        }
        ExprKind::If { cond, then_br, else_br } => {
            scan_expr(cond, caps, fails, provided, callees);
            scan_block(then_br, caps, fails, provided, callees);
            if let Some(el) = else_br {
                scan_block(el, caps, fails, provided, callees);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            scan_expr(scrutinee, caps, fails, provided, callees);
            for a in arms {
                scan_expr(&a.body, caps, fails, provided, callees);
            }
        }
        ExprKind::Block(b) => scan_block(b, caps, fails, provided, callees),
        _ => {}
    }
}

/// Analyze typed capabilities, failure rows, and service providers across `prog`.
pub fn analyze_capabilities(
    prog: &Program,
    allowed_caps: Option<&BTreeSet<Cap>>,
    root_provided: Option<&BTreeSet<Cap>>,
) -> AesReport {
    let base_effs = infer_effects(prog);
    let mut fns: BTreeMap<String, FnCapSummary> = BTreeMap::new();
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for it in &prog.items {
        if let Item::Fn(f) = it {
            let mut caps = BTreeSet::new();
            let mut fails = BTreeSet::new();
            let mut provided = BTreeSet::new();
            let mut callees = BTreeSet::new();

            if let Some(eff) = base_effs.get(&f.name).copied() {
                if eff.0 & EFF_IO != 0 { caps.insert(Cap::Io); }
                if eff.0 & EFF_FS != 0 { caps.insert(Cap::Fs); }
                if eff.0 & EFF_NET != 0 { caps.insert(Cap::Net); }
                if eff.0 & EFF_CONC != 0 { caps.insert(Cap::Conc); }
                if eff.0 & EFF_MUT != 0 { caps.insert(Cap::Mut); }
                if eff.0 & EFF_HOLE != 0 { caps.insert(Cap::Hole); }
                if eff.0 & EFF_AGENT != 0 { caps.insert(Cap::Agent); }
            }

            scan_block(&f.body, &mut caps, &mut fails, &mut provided, &mut callees);
            fns.insert(
                f.name.clone(),
                FnCapSummary {
                    name: f.name.clone(),
                    caps,
                    failures: fails,
                    provided_services: provided,
                    span: f.span,
                },
            );
            graph.insert(f.name.clone(), callees);
        }
    }

    // Fixed-point transitive propagation for capabilities and failure rows.
    let names: Vec<String> = graph.keys().cloned().collect();
    loop {
        let mut changed = false;
        for name in &names {
            let (mut caps, mut fails, prov) = match fns.get(name) {
                Some(s) => (s.caps.clone(), s.failures.clone(), s.provided_services.clone()),
                None => continue,
            };
            if let Some(callees) = graph.get(name) {
                for c in callees {
                    if let Some(cs) = fns.get(c) {
                        for cap in &cs.caps {
                            if !prov.contains(cap) {
                                caps.insert(*cap);
                            }
                        }
                        for fk in &cs.failures {
                            fails.insert(fk.clone());
                        }
                    }
                }
            }
            if let Some(slot) = fns.get_mut(name) {
                if slot.caps != caps || slot.failures != fails {
                    slot.caps = caps;
                    slot.failures = fails;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let mut diagnostics = Vec::new();
    for s in fns.values() {
        if let Some(allow) = allowed_caps {
            for c in &s.caps {
                if !allow.contains(c) {
                    diagnostics.push(
                        Diagnostic::error(
                            "C001",
                            s.span,
                            format!(
                                "function '{}' requires capability '{}' outside allowed ceiling",
                                s.name,
                                c.as_str()
                            ),
                        )
                        .with_hint("Grant the capability explicitly or remove the side effect."),
                    );
                }
            }
        }
        if let Some(root_prov) = root_provided {
            for c in &s.caps {
                if c.is_host_service() && !root_prov.contains(c) && !s.provided_services.contains(c) {
                    diagnostics.push(
                        Diagnostic::error(
                            "C002",
                            s.span,
                            format!(
                                "missing provider for host service '{}' required by '{}'",
                                c.as_str(),
                                s.name
                            ),
                        )
                        .with_hint("Inject a live or mock provider via `provide(...)` or `--provide`."),
                    );
                }
            }
        }
    }

    AesReport { functions: fns, diagnostics }
}

// ---------- Deterministic Compile-Time Injectable Service Mocks ----------

/// Deterministic SplitMix64 PRNG mock (zero OS entropy, full checkpoint/replay).
#[derive(Debug, Clone)]
pub struct MockRng {
    pub state: u64,
    pub calls: u64,
}

impl MockRng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed, calls: 0 }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.calls += 1;
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_range(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        let span = (hi as i128 - lo as i128 + 1) as u64;
        (lo as i128 + (self.next_u64() % span) as i128) as i64
    }
}

/// Deterministic virtual clock mock (zero wall-clock syscalls).
#[derive(Debug, Clone)]
pub struct MockClock {
    now_ms: u64,
    advances: u64,
}

impl MockClock {
    pub fn new(start_ms: u64) -> Self {
        Self { now_ms: start_ms, advances: 0 }
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    pub fn advance_ms(&mut self, delta: u64) {
        self.now_ms = self.now_ms.saturating_add(delta);
        self.advances += 1;
    }
}

/// In-memory sandboxed filesystem mock with traversal refusal & fault injection.
#[derive(Debug, Clone, Default)]
pub struct MockFs {
    files: BTreeMap<String, Vec<u8>>,
    pub fail_next_write: bool,
    pub ops: u64,
}

impl MockFs {
    pub fn new() -> Self {
        Self::default()
    }

    fn check_rel_path(path: &str) -> Result<String, String> {
        let p = path.trim();
        if p.is_empty() || p.starts_with('/') || p.starts_with('\\') || p.contains("..") || p.contains('\0') {
            return Err(format!("mock fs rejected unsafe path '{}'", path));
        }
        Ok(p.replace('\\', "/"))
    }

    pub fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.ops += 1;
        if self.fail_next_write {
            self.fail_next_write = false;
            return Err("injected MockFs write failure".into());
        }
        let key = Self::check_rel_path(path)?;
        self.files.insert(key, bytes.to_vec());
        Ok(())
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.ops += 1;
        let key = Self::check_rel_path(path)?;
        self.files
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("mock fs file not found: {}", key))
    }

    pub fn delete(&mut self, path: &str) -> Result<(), String> {
        self.ops += 1;
        let key = Self::check_rel_path(path)?;
        self.files.remove(&key);
        Ok(())
    }

    pub fn list(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// Canonical SHA-256 snapshot digest of entire mock filesystem state.
    pub fn state_digest(&self) -> String {
        let mut buf = Vec::new();
        for (k, v) in &self.files {
            buf.extend_from_slice(&(k.len() as u64).to_be_bytes());
            buf.extend_from_slice(k.as_bytes());
            buf.extend_from_slice(&(v.len() as u64).to_be_bytes());
            buf.extend_from_slice(v);
        }
        sha256_hex(&buf)
    }
}

/// Scripted in-memory HTTP network mock (zero real sockets).
#[derive(Debug, Clone, Default)]
pub struct MockNetwork {
    stubs: BTreeMap<(String, String), (u16, String)>,
    pub requests: Vec<(String, String)>,
}

impl MockNetwork {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stub(&mut self, method: &str, url: &str, status: u16, body: &str) {
        self.stubs.insert((method.to_ascii_uppercase(), url.to_string()), (status, body.to_string()));
    }

    pub fn request(&mut self, method: &str, url: &str) -> Result<(u16, String), String> {
        let key = (method.to_ascii_uppercase(), url.to_string());
        self.requests.push(key.clone());
        self.stubs
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("MockNetwork: no stub for {} {}", key.0, key.1))
    }
}

/// Compile-time service registry wiring live or mock providers deterministically.
#[derive(Debug, Clone)]
pub struct TestServiceEnv {
    pub fs: MockFs,
    pub clock: MockClock,
    pub net: MockNetwork,
    pub rng: MockRng,
}

impl TestServiceEnv {
    pub fn deterministic(seed: u64) -> Self {
        Self {
            fs: MockFs::new(),
            clock: MockClock::new(1_700_000_000_000),
            net: MockNetwork::new(),
            rng: MockRng::new(seed),
        }
    }

    /// Run a self-contained deterministic verification smoke check across all 4 mock services.
    pub fn run_self_test(seed: u64) -> Json {
        let mut env = Self::deterministic(seed);
        let r1 = env.rng.next_range(1, 1000);
        let r2 = env.rng.next_range(1, 1000);
        env.clock.advance_ms(250);
        let _ = env.fs.write("notes/run.txt", format!("seed={} r1={} r2={}", seed, r1, r2).as_bytes());
        env.fs.fail_next_write = true;
        let injected_err = env.fs.write("notes/fail.txt", b"x").is_err();
        env.net.stub("GET", "https://mock.local/ping", 200, "pong");
        let net_res = env.net.request("GET", "https://mock.local/ping").ok();
        let traversal_blocked = env.fs.write("../escape.txt", b"x").is_err();
        Json::obj(vec![
            ("seed", Json::Num(seed as f64)),
            ("rng_sample", Json::Arr(vec![Json::Num(r1 as f64), Json::Num(r2 as f64)])),
            ("clock_ms", Json::Num(env.clock.now_ms() as f64)),
            ("fs_digest", Json::s(env.fs.state_digest())),
            ("fs_fault_injected_ok", Json::Bool(injected_err)),
            ("fs_traversal_blocked", Json::Bool(traversal_blocked)),
            ("net_status", Json::Num(net_res.as_ref().map(|x| x.0 as f64).unwrap_or(0.0))),
            ("net_body", Json::s(net_res.as_ref().map(|x| x.1.as_str()).unwrap_or(""))),
        ])
    }
}
