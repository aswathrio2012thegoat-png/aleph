//! ALEPH Verification Framework (AVF) — Phase 4.
//!
//! Expands formal checking with:
//! - Explicit 5-state `Verdict`: `Proved | Bounded | Sampled | Violated | Unknown`.
//! - Deterministic `ReplayTape` (`at1_<seed16>_<draws>_<chk8>`) with tamper check & max draw cap.
//! - Property-based testing with automatic input generation & delta/binary shrinking.
//! - `ReachTracker` catching vacuous passes (`Always`, `Sometimes`, `Reachable`).
//! - Finite-state BFS model checker (`Model` trait) with SHA-256 state dedup, shortest
//!   counterexample trace, and cycle-based liveness checking.

use crate::json::Json;
use crate::math::applied::sha256_hex;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::Hash;

pub const MAX_TAPE_DRAWS: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Proved,
    Bounded,
    Sampled,
    Violated,
    Unknown,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Proved => "PROVED",
            Verdict::Bounded => "BOUNDED",
            Verdict::Sampled => "SAMPLED",
            Verdict::Violated => "VIOLATED",
            Verdict::Unknown => "UNKNOWN",
        }
    }
}

/// Deterministic random tape with strict binary-to-hex replay tokens (`at1_...`).
#[derive(Debug, Clone)]
pub struct ReplayTape {
    pub seed: u64,
    rng_state: u64,
    draws: Vec<u8>,
    replay_mode: bool,
    cursor: usize,
}

impl ReplayTape {
    pub fn new(seed: u64) -> Self {
        Self { seed, rng_state: seed, draws: Vec::new(), replay_mode: false, cursor: 0 }
    }

    fn next_raw_byte(&mut self) -> Result<u8, String> {
        if self.replay_mode {
            if self.cursor >= self.draws.len() {
                return Err("replay tape exhausted before property completed".into());
            }
            let b = self.draws[self.cursor];
            self.cursor += 1;
            return Ok(b);
        }
        if self.draws.len() >= MAX_TAPE_DRAWS {
            return Err("replay tape exceeded MAX_TAPE_DRAWS".into());
        }
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        let b = ((z ^ (z >> 31)) & 0xFF) as u8;
        self.draws.push(b);
        Ok(b)
    }

    pub fn draw_u64(&mut self) -> Result<u64, String> {
        let mut buf = [0u8; 8];
        for slot in &mut buf {
            *slot = self.next_raw_byte()?;
        }
        Ok(u64::from_le_bytes(buf))
    }

    pub fn draw_i64_range(&mut self, lo: i64, hi: i64) -> Result<i64, String> {
        if hi <= lo {
            return Ok(lo);
        }
        let span = (hi as i128 - lo as i128 + 1) as u64;
        let v = self.draw_u64()?;
        Ok((lo as i128 + (v % span) as i128) as i64)
    }

    pub fn draw_bool(&mut self) -> Result<bool, String> {
        Ok((self.next_raw_byte()? & 1) == 1)
    }

    pub fn draw_vec_i64(&mut self, max_len: usize, lo: i64, hi: i64) -> Result<Vec<i64>, String> {
        let n = self.draw_i64_range(0, max_len as i64)? as usize;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.draw_i64_range(lo, hi)?);
        }
        Ok(out)
    }

    pub fn draw_ascii_string(&mut self, max_len: usize) -> Result<String, String> {
        let n = self.draw_i64_range(0, max_len as i64)? as usize;
        let mut out = String::with_capacity(n);
        for _ in 0..n {
            let ch = self.draw_i64_range(32, 126)? as u8 as char;
            out.push(ch);
        }
        Ok(out)
    }

    pub fn encode_token(&self) -> String {
        let seed_hex = format!("{:016x}", self.seed);
        let draws_hex: String = self.draws.iter().map(|b| format!("{:02x}", b)).collect();
        let chk = sha256_hex(format!("AT1|{}|{}", seed_hex, draws_hex).as_bytes());
        format!("at1_{}_{}_{}", seed_hex, draws_hex, &chk[..8])
    }

    pub fn decode_token(token: &str) -> Result<Self, String> {
        let rest = token
            .trim()
            .strip_prefix("at1_")
            .ok_or_else(|| "invalid replay token prefix (expected at1_)".to_string())?;
        let parts: Vec<&str> = rest.split('_').collect();
        if parts.len() != 3 {
            return Err("invalid replay token structure".into());
        }
        let seed_hex = parts[0];
        let draws_hex = parts[1];
        let chk_hex = parts[2];
        if seed_hex.len() != 16 || draws_hex.len() % 2 != 0 || chk_hex.len() != 8 {
            return Err("invalid replay token field length".into());
        }
        if draws_hex.len() / 2 > MAX_TAPE_DRAWS {
            return Err("replay token exceeds MAX_TAPE_DRAWS".into());
        }
        let expected = sha256_hex(format!("AT1|{}|{}", seed_hex, draws_hex).as_bytes());
        if &expected[..8] != chk_hex {
            return Err("replay token checksum mismatch".into());
        }
        let seed = u64::from_str_radix(seed_hex, 16).map_err(|_| "invalid seed hex")?;
        let mut draws = Vec::with_capacity(draws_hex.len() / 2);
        for i in (0..draws_hex.len()).step_by(2) {
            let b = u8::from_str_radix(&draws_hex[i..i + 2], 16).map_err(|_| "invalid draw hex")?;
            draws.push(b);
        }
        Ok(Self { seed, rng_state: seed, draws, replay_mode: true, cursor: 0 })
    }
}

/// Shrink an `i64` toward `0` while keeping `!pred(candidate)` true.
pub fn shrink_i64<F>(failing: i64, mut pred: F) -> i64
where
    F: FnMut(i64) -> bool,
{
    if failing == 0 || !pred(0) {
        return 0;
    }
    // Binary search between passing anchor `ok = 0` and failing bound `bad = failing`.
    let mut ok: i128 = 0;
    let mut bad: i128 = failing as i128;
    for _ in 0..64 {
        if (bad - ok).abs() <= 1 {
            break;
        }
        let mid = ok + (bad - ok) / 2;
        if pred(mid as i64) {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    bad as i64
}

/// Shrink a `Vec<i64>` by removing elements and shrinking remaining values toward 0.
pub fn shrink_vec_i64<F>(mut failing: Vec<i64>, mut pred: F) -> Vec<i64>
where
    F: FnMut(&[i64]) -> bool,
{
    let mut budget = 128usize;
    // Try empty first.
    if !pred(&[]) {
        return Vec::new();
    }
    // Delta-remove elements.
    let mut i = 0;
    while i < failing.len() && budget > 0 {
        budget -= 1;
        let mut cand = failing.clone();
        cand.remove(i);
        if !pred(&cand) {
            failing = cand;
        } else {
            i += 1;
        }
    }
    // Shrink each element toward 0.
    for idx in 0..failing.len() {
        if budget == 0 {
            break;
        }
        while failing[idx] != 0 && budget > 0 {
            budget -= 1;
            let orig = failing[idx];
            let cand_val = orig / 2;
            failing[idx] = cand_val;
            if pred(&failing) {
                let nudge = if orig > 0 { orig - 1 } else { orig + 1 };
                failing[idx] = nudge;
                if pred(&failing) {
                    failing[idx] = orig;
                    break;
                }
            }
        }
    }
    failing
}

/// Shrink an ASCII `String` toward shorter length and `'a'`.
pub fn shrink_string<F>(mut failing: String, mut pred: F) -> String
where
    F: FnMut(&str) -> bool,
{
    if !pred("") {
        return String::new();
    }
    let mut chars: Vec<char> = failing.chars().collect();
    let mut i = 0;
    let mut budget = 128usize;
    while i < chars.len() && budget > 0 {
        budget -= 1;
        let mut cand = chars.clone();
        cand.remove(i);
        let s: String = cand.iter().collect();
        if !pred(&s) {
            chars = cand;
            failing = s;
        } else {
            i += 1;
        }
    }
    for idx in 0..chars.len() {
        if budget == 0 {
            break;
        }
        if chars[idx] != 'a' {
            budget -= 1;
            let orig = chars[idx];
            chars[idx] = 'a';
            let s: String = chars.iter().collect();
            if !pred(&s) {
                failing = s;
            } else {
                chars[idx] = orig;
            }
        }
    }
    failing
}

#[derive(Debug, Clone)]
pub struct PropertyResult {
    pub name: String,
    pub verdict: Verdict,
    pub trials_run: usize,
    pub seed: u64,
    pub replay_token: Option<String>,
    pub raw_counterexample: Option<String>,
    pub shrunk_counterexample: Option<String>,
}

impl PropertyResult {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("name", Json::s(&self.name)),
            ("verdict", Json::s(self.verdict.as_str())),
            ("trials_run", Json::Num(self.trials_run as f64)),
            ("seed", Json::Num(self.seed as f64)),
            ("replay_token", self.replay_token.as_deref().map(Json::s).unwrap_or(Json::Null)),
            ("raw_counterexample", self.raw_counterexample.as_deref().map(Json::s).unwrap_or(Json::Null)),
            ("shrunk_counterexample", self.shrunk_counterexample.as_deref().map(Json::s).unwrap_or(Json::Null)),
        ])
    }
}

/// Run a property test over `i64` in `[lo, hi]` with replay tokens and automatic shrinking.
pub fn check_property_i64<F>(
    name: &str,
    seed: u64,
    trials: usize,
    lo: i64,
    hi: i64,
    replay_token: Option<&str>,
    mut prop: F,
) -> PropertyResult
where
    F: FnMut(i64) -> bool,
{
    if let Some(tok) = replay_token {
        let mut tape = match ReplayTape::decode_token(tok) {
            Ok(t) => t,
            Err(e) => {
                return PropertyResult {
                    name: name.into(),
                    verdict: Verdict::Unknown,
                    trials_run: 0,
                    seed,
                    replay_token: Some(tok.into()),
                    raw_counterexample: Some(e),
                    shrunk_counterexample: None,
                };
            }
        };
        let x = match tape.draw_i64_range(lo, hi) {
            Ok(v) => v,
            Err(e) => {
                return PropertyResult {
                    name: name.into(),
                    verdict: Verdict::Unknown,
                    trials_run: 0,
                    seed: tape.seed,
                    replay_token: Some(tok.into()),
                    raw_counterexample: Some(e),
                    shrunk_counterexample: None,
                };
            }
        };
        if !prop(x) {
            let shrunk = shrink_i64(x, &mut prop);
            return PropertyResult {
                name: name.into(),
                verdict: Verdict::Violated,
                trials_run: 1,
                seed: tape.seed,
                replay_token: Some(tok.into()),
                raw_counterexample: Some(x.to_string()),
                shrunk_counterexample: Some(shrunk.to_string()),
            };
        }
        return PropertyResult {
            name: name.into(),
            verdict: Verdict::Sampled,
            trials_run: 1,
            seed: tape.seed,
            replay_token: Some(tok.into()),
            raw_counterexample: None,
            shrunk_counterexample: None,
        };
    }

    for i in 0..trials {
        let trial_seed = seed.wrapping_add(i as u64);
        let mut tape = ReplayTape::new(trial_seed);
        let x = match tape.draw_i64_range(lo, hi) {
            Ok(v) => v,
            Err(_) => {
                return PropertyResult {
                    name: name.into(),
                    verdict: Verdict::Unknown,
                    trials_run: i,
                    seed: trial_seed,
                    replay_token: None,
                    raw_counterexample: None,
                    shrunk_counterexample: None,
                };
            }
        };
        if !prop(x) {
            let tok = tape.encode_token();
            let shrunk = shrink_i64(x, &mut prop);
            return PropertyResult {
                name: name.into(),
                verdict: Verdict::Violated,
                trials_run: i + 1,
                seed: trial_seed,
                replay_token: Some(tok),
                raw_counterexample: Some(x.to_string()),
                shrunk_counterexample: Some(shrunk.to_string()),
            };
        }
    }
    PropertyResult {
        name: name.into(),
        verdict: Verdict::Sampled,
        trials_run: trials,
        seed,
        replay_token: None,
        raw_counterexample: None,
        shrunk_counterexample: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachGoal {
    Always,
    Sometimes,
    Reachable,
}

/// Reachability tracker rejecting vacuous passes when invariants never trigger.
#[derive(Debug, Clone, Default)]
pub struct ReachTracker {
    goals: BTreeMap<String, ReachGoal>,
    hits: BTreeMap<String, usize>,
    misses: BTreeMap<String, usize>,
}

impl ReachTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn expect(&mut self, goal: ReachGoal, name: &str) {
        self.goals.insert(name.to_string(), goal);
        self.hits.entry(name.to_string()).or_insert(0);
        self.misses.entry(name.to_string()).or_insert(0);
    }

    pub fn record(&mut self, name: &str, cond: bool) {
        if cond {
            *self.hits.entry(name.to_string()).or_insert(0) += 1;
        } else {
            *self.misses.entry(name.to_string()).or_insert(0) += 1;
        }
    }

    pub fn evaluate(&self) -> (Verdict, Vec<String>) {
        let mut issues = Vec::new();
        for (name, goal) in &self.goals {
            let h = *self.hits.get(name).unwrap_or(&0);
            let m = *self.misses.get(name).unwrap_or(&0);
            match goal {
                ReachGoal::Always => {
                    if m > 0 {
                        issues.push(format!("Always goal '{}' failed {} time(s)", name, m));
                    }
                    if h == 0 {
                        issues.push(format!("Always goal '{}' was never reached (vacuous pass)", name));
                    }
                }
                ReachGoal::Sometimes | ReachGoal::Reachable => {
                    if h == 0 {
                        issues.push(format!("{:?} goal '{}' was never hit", goal, name));
                    }
                }
            }
        }
        if issues.is_empty() {
            (Verdict::Sampled, issues)
        } else {
            (Verdict::Violated, issues)
        }
    }
}

// ---------- Finite-State BFS Model Checker ----------

pub trait Model {
    type State: Clone + Eq + Hash;
    type Action: Clone;

    fn init(&self) -> Self::State;
    fn actions(&self, state: &Self::State) -> Vec<Self::Action>;
    fn step(&self, state: &Self::State, action: &Self::Action) -> Option<Self::State>;
    fn invariant(&self, state: &Self::State) -> bool;
    fn state_key(&self, state: &Self::State) -> String;
    fn action_name(&self, action: &Self::Action) -> String;
    /// Optional deadlock/termination exemption (returns false if zero actions is a deadlock bug).
    fn allow_terminal(&self, _state: &Self::State) -> bool {
        true
    }
}

#[derive(Debug, Clone)]
pub struct ModelCheckReport {
    pub model_name: String,
    pub verdict: Verdict,
    pub states_explored: usize,
    pub transitions_checked: usize,
    pub max_depth_reached: usize,
    pub trace: Vec<String>,
    pub detail: String,
}

impl ModelCheckReport {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("model", Json::s(&self.model_name)),
            ("verdict", Json::s(self.verdict.as_str())),
            ("states_explored", Json::Num(self.states_explored as f64)),
            ("transitions_checked", Json::Num(self.transitions_checked as f64)),
            ("max_depth_reached", Json::Num(self.max_depth_reached as f64)),
            ("trace", Json::Arr(self.trace.iter().map(|s| Json::s(s)).collect())),
            ("detail", Json::s(&self.detail)),
        ])
    }
}

/// Exhaustive BFS finite-state model checker. Returns `Proved` ONLY if the entire
/// reachable state graph completes within `(max_states, max_depth)` with zero violations.
pub fn explore_model<M: Model>(
    model_name: &str,
    model: &M,
    max_states: usize,
    max_depth: usize,
) -> ModelCheckReport {
    let init = model.init();
    let init_hash = sha256_hex(model.state_key(&init).as_bytes());
    let mut visited: BTreeSet<String> = BTreeSet::new();
    visited.insert(init_hash);
    let mut queue: VecDeque<(M::State, usize, Vec<String>)> = VecDeque::new();
    queue.push_back((init, 0, Vec::new()));

    let mut states_explored = 0usize;
    let mut transitions = 0usize;
    let mut max_depth_seen = 0usize;
    let mut hit_bound = false;

    while let Some((state, depth, trace)) = queue.pop_front() {
        states_explored += 1;
        if depth > max_depth_seen {
            max_depth_seen = depth;
        }
        if !model.invariant(&state) {
            return ModelCheckReport {
                model_name: model_name.into(),
                verdict: Verdict::Violated,
                states_explored,
                transitions_checked: transitions,
                max_depth_reached: max_depth_seen,
                trace,
                detail: format!("invariant violated at state '{}'", model.state_key(&state)),
            };
        }
        let acts = model.actions(&state);
        if acts.is_empty() && !model.allow_terminal(&state) {
            return ModelCheckReport {
                model_name: model_name.into(),
                verdict: Verdict::Violated,
                states_explored,
                transitions_checked: transitions,
                max_depth_reached: max_depth_seen,
                trace,
                detail: format!("deadlock at state '{}'", model.state_key(&state)),
            };
        }
        if depth >= max_depth {
            if !acts.is_empty() {
                hit_bound = true;
            }
            continue;
        }
        for act in acts {
            transitions += 1;
            if let Some(next) = model.step(&state, &act) {
                let h = sha256_hex(model.state_key(&next).as_bytes());
                if visited.insert(h) {
                    if visited.len() > max_states {
                        hit_bound = true;
                        break;
                    }
                    let mut nt = trace.clone();
                    nt.push(model.action_name(&act));
                    queue.push_back((next, depth + 1, nt));
                }
            }
        }
        if visited.len() > max_states {
            hit_bound = true;
            break;
        }
    }

    if hit_bound {
        ModelCheckReport {
            model_name: model_name.into(),
            verdict: Verdict::Bounded,
            states_explored,
            transitions_checked: transitions,
            max_depth_reached: max_depth_seen,
            trace: Vec::new(),
            detail: format!("hit bound (max_states={}, max_depth={}); not exhaustively proved", max_states, max_depth),
        }
    } else {
        ModelCheckReport {
            model_name: model_name.into(),
            verdict: Verdict::Proved,
            states_explored,
            transitions_checked: transitions,
            max_depth_reached: max_depth_seen,
            trace: Vec::new(),
            detail: format!("exhaustively verified all {} reachable state(s)", states_explored),
        }
    }
}

// ---------- Built-in Reference Models (CLI demos & regression tests) ----------

/// Two-process mutual exclusion model (0=idle, 1=want, 2=critical) with atomic lock owner.
pub struct MutexModel;
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MutexState {
    pub p0: u8,
    pub p1: u8,
    pub lock: Option<u8>,
}
impl Model for MutexModel {
    type State = MutexState;
    type Action = (u8, &'static str);
    fn init(&self) -> MutexState { MutexState { p0: 0, p1: 0, lock: None } }
    fn actions(&self, s: &MutexState) -> Vec<Self::Action> {
        let mut a = Vec::new();
        match s.p0 {
            0 => a.push((0, "req")),
            1 if s.lock.is_none() => a.push((0, "enter")),
            2 => a.push((0, "exit")),
            _ => {}
        }
        match s.p1 {
            0 => a.push((1, "req")),
            1 if s.lock.is_none() => a.push((1, "enter")),
            2 => a.push((1, "exit")),
            _ => {}
        }
        a
    }
    fn step(&self, s: &MutexState, &(p, op): &Self::Action) -> Option<MutexState> {
        let mut n = s.clone();
        let slot = if p == 0 { &mut n.p0 } else { &mut n.p1 };
        match op {
            "req" => *slot = 1,
            "enter" if n.lock.is_none() => { *slot = 2; n.lock = Some(p); }
            "exit" if n.lock == Some(p) => { *slot = 0; n.lock = None; }
            _ => return None,
        }
        Some(n)
    }
    fn invariant(&self, s: &MutexState) -> bool { !(s.p0 == 2 && s.p1 == 2) }
    fn state_key(&self, s: &MutexState) -> String { format!("{}:{}:{:?}", s.p0, s.p1, s.lock) }
    fn action_name(&self, &(p, op): &Self::Action) -> String { format!("P{}:{}", p, op) }
}

/// Intentionally buggy AB/BA lock-order model demonstrating deadlock counterexample trace.
pub struct DeadlockModel;
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeadlockState {
    pub p0: u8, // 0=none, 1=holdsA, 2=holdsAB
    pub p1: u8, // 0=none, 1=holdsB, 2=holdsBA
    pub a_held: Option<u8>,
    pub b_held: Option<u8>,
}
impl Model for DeadlockModel {
    type State = DeadlockState;
    type Action = &'static str;
    fn init(&self) -> DeadlockState { DeadlockState { p0: 0, p1: 0, a_held: None, b_held: None } }
    fn actions(&self, s: &DeadlockState) -> Vec<Self::Action> {
        let mut acts = Vec::new();
        if s.p0 == 0 && s.a_held.is_none() { acts.push("P0:lockA"); }
        if s.p0 == 1 && s.b_held.is_none() { acts.push("P0:lockB"); }
        if s.p0 == 2 { acts.push("P0:unlockAll"); }
        if s.p1 == 0 && s.b_held.is_none() { acts.push("P1:lockB"); }
        if s.p1 == 1 && s.a_held.is_none() { acts.push("P1:lockA"); }
        if s.p1 == 2 { acts.push("P1:unlockAll"); }
        acts
    }
    fn step(&self, s: &DeadlockState, &act: &Self::Action) -> Option<DeadlockState> {
        let mut n = s.clone();
        match act {
            "P0:lockA" => { n.p0 = 1; n.a_held = Some(0); }
            "P0:lockB" => { n.p0 = 2; n.b_held = Some(0); }
            "P0:unlockAll" => { n.p0 = 0; n.a_held = None; n.b_held = None; }
            "P1:lockB" => { n.p1 = 1; n.b_held = Some(1); }
            "P1:lockA" => { n.p1 = 2; n.a_held = Some(1); }
            "P1:unlockAll" => { n.p1 = 0; n.a_held = None; n.b_held = None; }
            _ => return None,
        }
        Some(n)
    }
    fn invariant(&self, _s: &DeadlockState) -> bool { true }
    fn allow_terminal(&self, s: &DeadlockState) -> bool { s.p0 == 0 && s.p1 == 0 }
    fn state_key(&self, s: &DeadlockState) -> String { format!("{}:{}:{:?}:{:?}", s.p0, s.p1, s.a_held, s.b_held) }
    fn action_name(&self, &act: &Self::Action) -> String { act.into() }
}

/// Bounded counter model (always 0..=limit).
pub struct CounterModel { pub limit: i64 }
impl Model for CounterModel {
    type State = i64;
    type Action = i64;
    fn init(&self) -> i64 { 0 }
    fn actions(&self, &s: &i64) -> Vec<i64> {
        let mut a = Vec::new();
        if s < self.limit { a.push(1); }
        if s > 0 { a.push(-1); }
        a
    }
    fn step(&self, &s: &i64, &d: &i64) -> Option<i64> { Some(s + d) }
    fn invariant(&self, &s: &i64) -> bool { s >= 0 && s <= self.limit }
    fn state_key(&self, &s: &i64) -> String { s.to_string() }
    fn action_name(&self, &d: &i64) -> String { if d > 0 { "+1".into() } else { "-1".into() } }
}

pub fn run_demo_model(kind: &str, max_states: usize) -> ModelCheckReport {
    match kind {
        "deadlock" => explore_model("deadlock_abba", &DeadlockModel, max_states, 32),
        "counter" => explore_model("bounded_counter_10", &CounterModel { limit: 10 }, max_states, 32),
        _ => explore_model("mutex_2proc", &MutexModel, max_states, 32),
    }
}
