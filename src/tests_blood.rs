//! Comprehensive unit & adversarial tests for ALEPH Blood Capability Acquisition (Phases 1–6).

use crate::aes::{analyze_capabilities, Cap, MockClock, MockFs, MockNetwork, MockRng, TestServiceEnv};
use crate::aie::{cache_prune, incremental_check, KeyBuilder};
use crate::asme::{analyze_program, verify_with_ir};
use crate::avf::{
    check_property_i64, explore_model, shrink_i64, shrink_string, shrink_vec_i64,
    CounterModel, DeadlockModel, MutexModel, ReachGoal, ReachTracker, ReplayTape, Verdict,
};
use crate::dx::{expand_derives, format_check, lint_program, run_scoped_tasks, verify_package_manifest};
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use std::collections::BTreeSet;
use std::fs;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("aleph_blood_{}_{}", tag, ns));
    let _ = fs::create_dir_all(&d);
    d
}

// ---------- Phase 1: AIE Tests ----------

#[test]
fn aie_key_framing_prevents_delimiter_collision() {
    let mut a = KeyBuilder::new("test");
    a.str("ab").str("c");
    let mut b = KeyBuilder::new("test");
    b.str("a").str("bc");
    assert_ne!(a.finish_hex(), b.finish_hex());

    let mut c = KeyBuilder::new("test");
    c.opt_str(None);
    let mut d = KeyBuilder::new("test");
    d.opt_str(Some(""));
    assert_ne!(c.finish_hex(), d.finish_hex());
}

#[test]
fn aie_incremental_cache_hits_and_selective_invalidation() {
    let dir = unique_tmp_dir("aie_inc");
    let v1 = r#"
fn alpha(x: int[1..10]) -> int[2..20] { return x + x; }
fn beta(y: int[1..5]) -> int[1..25] { return y * y; }
fn caller(z: int[1..10]) -> int[2..20] { return alpha(z); }
"#;
    // Cold run: all 3 miss.
    let r1 = incremental_check(v1, &dir, 2).expect("cold aie");
    assert_eq!(r1.total_items, 3);
    assert_eq!(r1.hits, 0);
    assert_eq!(r1.misses, 3);
    assert!(!r1.has_errors());

    // Warm run (plus comment churn only): all 3 HIT!
    let v1_comments = format!("// comment added\n{}", v1);
    let r2 = incremental_check(&v1_comments, &dir, 2).expect("warm aie");
    assert_eq!(r2.hits, 3);
    assert_eq!(r2.misses, 0);

    // Edit ONLY alpha: alpha + caller invalidate; beta stays HIT!
    let v2 = r#"
fn alpha(x: int[1..10]) -> int[2..21] { return x + x + 1; }
fn beta(y: int[1..5]) -> int[1..25] { return y * y; }
fn caller(z: int[1..10]) -> int[2..20] { return alpha(z); }
"#;
    let r3 = incremental_check(v2, &dir, 2).expect("incremental aie");
    assert!(r3.hit_items.contains(&"beta".to_string()), "beta should hit: {:?}", r3.hit_items);
    assert!(r3.miss_items.contains(&"alpha".to_string()));
    assert!(r3.miss_items.contains(&"caller".to_string()));

    // Corrupt an active cached JSON entry for `beta`: engine must discard & recompute cleanly.
    let beta_key = r3
        .items
        .iter()
        .find(|v| v.item_name == "beta")
        .expect("beta in r3")
        .key_hex
        .clone();
    fs::write(dir.join(format!("{}.json", beta_key)), b"{corrupt").unwrap();
    let r4 = incremental_check(v2, &dir, 2).expect("recover corrupt cache");
    assert!(r4.miss_items.contains(&"beta".to_string()), "corrupt beta must recompute: {:?}", r4.miss_items);

    // Prune cleans cache.
    let pr = cache_prune(&dir).expect("prune");
    assert!(pr.get("removed_entries").unwrap().as_f64().unwrap() >= 1.0);
    let _ = fs::remove_dir_all(&dir);
}

// ---------- Phase 2: ASME Tests ----------

#[test]
fn asme_detects_use_after_move_and_allows_reassign() {
    let bad = parse(r#"
fn f(x: int) -> int {
    consume(x);
    return x + 1;
}
"#).unwrap();
    let rep = analyze_program(&bad);
    assert!(rep.diagnostics.iter().any(|d| d.code == "S001"), "expected S001: {:?}", rep.diagnostics);

    let ok = parse(r#"
fn f(x: int) -> int {
    let mut y = x;
    consume(y);
    y = 42;
    return y;
}
"#).unwrap();
    assert!(!analyze_program(&ok).has_errors());
}

#[test]
fn asme_field_sensitive_borrow_and_disjoint_mutation() {
    let ok = parse(r#"
struct Game { name: str, score: int }
fn f(g: Game) -> int {
    let v = g.name;
    g.score = 99;
    out v;
    return 1;
}
"#).unwrap();
    let r_ok = analyze_program(&ok);
    assert!(!r_ok.has_errors(), "disjoint field mutation should pass: {:?}", r_ok.diagnostics);

    let bad = parse(r#"
struct Game { name: str, score: int }
fn f(g: Game) -> int {
    let v = g.name;
    g.name = "changed";
    out v;
    return 1;
}
"#).unwrap();
    let r_bad = analyze_program(&bad);
    assert!(r_bad.diagnostics.iter().any(|d| d.code == "S002"), "expected S002: {:?}", r_bad.diagnostics);
}

#[test]
fn asme_interprocedural_s003_s004_s005_s006_s007_s009() {
    // S003: mutating call conflicts with live view of same field (positional param_order!)
    let p3 = parse(r#"
struct Rec { a: int, b: int }
fn touch_a(unused: int, r: Rec) -> int {
    r.a = 5;
    return 0;
}
fn bad(r: Rec) -> int {
    let v = r.a;
    touch_a(0, r);
    return v;
}
fn good(r: Rec) -> int {
    let v = r.b;
    touch_a(0, r);
    return v;
}
"#).unwrap();
    let r3 = analyze_program(&p3);
    assert!(r3.diagnostics.iter().any(|d| d.code == "S003"), "expected S003: {:?}", r3.diagnostics);
    assert_eq!(r3.diagnostics.iter().filter(|d| d.code == "S003").count(), 1, "good() must not trigger S003");

    // S004: aliased mutable args
    let p4 = parse(r#"
struct Boxed { x: int }
fn bump(a: Boxed, b: Boxed) -> int { a.x = b.x + 1; return 0; }
fn caller(z: Boxed) -> int { return bump(z, z); }
"#).unwrap();
    assert!(analyze_program(&p4).diagnostics.iter().any(|d| d.code == "S004"));

    // S005: move from index
    let p5 = parse(r#"
fn f(xs: list<int>) -> int { consume(xs[0]); return 0; }
"#).unwrap();
    assert!(analyze_program(&p5).diagnostics.iter().any(|d| d.code == "S005"));

    // S006: local view escape return
    let p6 = parse(r#"
struct S { v: int }
fn f() -> int {
    let local = S { v: 1 };
    return view_of(local);
}
"#).unwrap();
    assert!(analyze_program(&p6).diagnostics.iter().any(|d| d.code == "S006"));

    // S007: region escape
    let p7 = parse(r#"
fn f() -> int {
    let tmp = arena_alloc(16);
    return tmp;
}
"#).unwrap();
    assert!(analyze_program(&p7).diagnostics.iter().any(|d| d.code == "S007"));

    // S009: linear handle leak vs clean close
    let p9_bad = parse(r#"
fn f() -> int { let db = db_open("x"); return 0; }
"#).unwrap();
    assert!(analyze_program(&p9_bad).diagnostics.iter().any(|d| d.code == "S009"));

    let p9_ok = parse(r#"
fn f() -> int { let db = db_open("x"); db_close(db); return 0; }
"#).unwrap();
    assert!(!analyze_program(&p9_ok).has_errors());

    // IR integration check
    let ir_rep = verify_with_ir(&p9_ok);
    assert!(ir_rep.ok());
}

// ---------- Phase 3: AES Tests ----------

#[test]
fn aes_capabilities_ceilings_providers_and_mocks() {
    let prog = parse(r#"
fn read_cfg() -> str { return fs_read("cfg.json"); }
fn worker() -> str { return read_cfg(); }
fn pure_add(a: int, b: int) -> int { return a + b; }
"#).unwrap();
    let mut allow = BTreeSet::new();
    allow.insert(Cap::Io);
    let rep = analyze_capabilities(&prog, Some(&allow), None);
    assert!(rep.diagnostics.iter().any(|d| d.code == "C001"), "fs should breach allow=[io]");

    let prov_empty = BTreeSet::new();
    let rep_prov = analyze_capabilities(&prog, None, Some(&prov_empty));
    assert!(rep_prov.diagnostics.iter().any(|d| d.code == "C002"), "missing fs provider");

    let mut prov_fs = BTreeSet::new();
    prov_fs.insert(Cap::Fs);
    assert!(!analyze_capabilities(&prog, None, Some(&prov_fs)).has_errors());

    // Deterministic mocks
    let j1 = TestServiceEnv::run_self_test(1337);
    let j2 = TestServiceEnv::run_self_test(1337);
    assert_eq!(j1.stringify(), j2.stringify(), "mocks must be 100% deterministic");
    assert_eq!(j1.get("fs_traversal_blocked").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(j1.get("fs_fault_injected_ok").and_then(|v| v.as_bool()), Some(true));

    let mut fs = MockFs::new();
    assert!(fs.write("/etc/passwd", b"no").is_err());
    assert!(fs.write("a/../b", b"no").is_err());
    fs.write("ok.txt", b"hi").unwrap();
    assert_eq!(fs.read("ok.txt").unwrap(), b"hi");
    let mut clk = MockClock::new(100);
    clk.advance_ms(50);
    assert_eq!(clk.now_ms(), 150);
    let mut net = MockNetwork::new();
    net.stub("get", "https://ex/a", 200, "ok");
    assert_eq!(net.request("GET", "https://ex/a").unwrap(), (200, "ok".into()));
    let mut r1 = MockRng::new(9);
    let mut r2 = MockRng::new(9);
    assert_eq!(r1.next_u64(), r2.next_u64());
}

// ---------- Phase 4: AVF Tests ----------

#[test]
fn avf_replay_tape_shrinking_reach_and_model_checking() {
    // Property fails for x > 1000, shrinks all the way down to 1001!
    let res = check_property_i64("bounded_1000", 7, 500, 0, 100_000, None, |x| x <= 1000);
    assert_eq!(res.verdict, Verdict::Violated);
    assert_eq!(res.shrunk_counterexample.as_deref(), Some("1001"));
    let tok = res.replay_token.clone().expect("token");
    // Exact replay reproduces Violated!
    let replay = check_property_i64("bounded_1000", 0, 1, 0, 100_000, Some(&tok), |x| x <= 1000);
    assert_eq!(replay.verdict, Verdict::Violated);
    assert_eq!(replay.raw_counterexample, res.raw_counterexample);
    // Tampered token fails closed!
    let bad_tok = format!("{}0", &tok[..tok.len() - 1]);
    assert!(ReplayTape::decode_token(&bad_tok).is_err());

    assert_eq!(shrink_i64(9999, |x| x < 50), 50);
    assert_eq!(shrink_vec_i64(vec![10, 20, 30, 40], |xs| !xs.iter().any(|&v| v >= 25)), vec![25]);
    assert_eq!(shrink_string("zz!zz".into(), |s| !s.contains('!')), "!");

    let mut rt = ReachTracker::new();
    rt.expect(ReachGoal::Sometimes, "hit_zero");
    assert_eq!(rt.evaluate().0, Verdict::Violated, "vacuous pass must be caught");
    rt.record("hit_zero", true);
    assert_eq!(rt.evaluate().0, Verdict::Sampled);

    // Exhaustive model checking verdicts
    let m_ok = explore_model("mutex", &MutexModel, 500, 20);
    assert_eq!(m_ok.verdict, Verdict::Proved);

    let m_dead = explore_model("deadlock", &DeadlockModel, 500, 20);
    assert_eq!(m_dead.verdict, Verdict::Violated);
    assert!(!m_dead.trace.is_empty());

    let m_bnd = explore_model("counter", &CounterModel { limit: 100 }, 5, 100);
    assert_eq!(m_bnd.verdict, Verdict::Bounded);
}

// ---------- Phase 5 & 6: DX + Self-Host Tests ----------

#[test]
fn dx_concurrency_derive_fmt_lint_and_pkg_verifier() {
    // Structured concurrency deterministic ordering
    let jobs: Vec<_> = (0..12)
        .map(|i| move |_c: &AtomicBool| Ok(i * i))
        .collect();
    let sr = run_scoped_tasks(jobs, 4, true);
    let vals: Vec<i32> = sr.results.into_iter().map(|r| r.unwrap()).collect();
    assert_eq!(vals, (0..12).map(|i| i * i).collect::<Vec<_>>());

    // @derive expansion
    let src = "struct Point { x: int, y: int }\n";
    let derived = expand_derives(src, "Point", &["Eq", "Clone", "Default", "Show"]).unwrap();
    assert!(derived.contains("point_eq") && derived.contains("point_clone") && derived.contains("point_default") && derived.contains("point_schema"));

    // Formatter check
    let (clean, formatted) = format_check("fn a(x:int)->int{return x;}").unwrap();
    assert!(!clean);
    assert!(format_check(&formatted).unwrap().0);

    // Linter L001, L002, L006
    let lint_src = parse(r#"
fn unused_priv() -> int { let dead = 1; return 0; }
fn pure_bad() -> int { out 1; return 0; }
"#).unwrap();
    let ldiags = lint_program(&lint_src);
    assert!(ldiags.iter().any(|d| d.code == "L001"));
    assert!(ldiags.iter().any(|d| d.code == "L002"));
    assert!(ldiags.iter().any(|d| d.code == "L006"));

    // Offline package manifest & SHA-256 lockfile verification
    let dir = unique_tmp_dir("pkg");
    let lib_bytes = b"pub fn helper() -> int { return 7; }\n";
    fs::write(dir.join("lib.al"), lib_bytes).unwrap();
    let digest = sha256_hex(lib_bytes);
    let ok_manifest = format!(
        r#"{{"name":"demo","version":"0.1.0","caps":["io"],"deps":[{{"name":"lib","path":"lib.al","caps":["io"],"sha256":"{}"}}]}}"#,
        digest
    );
    fs::write(dir.join("aleph.pkg.json"), ok_manifest).unwrap();
    let v_ok = verify_package_manifest(&dir.join("aleph.pkg.json")).unwrap();
    assert_eq!(v_ok.get("ok").and_then(|v| v.as_bool()), Some(true));

    let bad_manifest = r#"{"name":"demo","caps":["io"],"deps":[{"name":"lib","path":"lib.al","caps":["net"]}]}"#;
    fs::write(dir.join("bad.json"), bad_manifest).unwrap();
    let v_bad = verify_package_manifest(&dir.join("bad.json")).unwrap();
    assert_eq!(v_bad.get("ok").and_then(|v| v.as_bool()), Some(false));

    let trav_manifest = r#"{"name":"demo","caps":[],"deps":[{"name":"x","path":"../evil.al"}]}"#;
    fs::write(dir.join("trav.json"), trav_manifest).unwrap();
    assert!(verify_package_manifest(&dir.join("trav.json")).is_err());
    let _ = fs::remove_dir_all(&dir);

    // Phase 6 Stage-0 self-host seed module parses cleanly
    let stage0 = fs::read_to_string("selfhost/stage0_lexer_subset.al").expect("stage0 exists");
    assert!(parse(&stage0).is_ok());
}
