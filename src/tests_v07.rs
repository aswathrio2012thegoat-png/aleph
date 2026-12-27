//! Comprehensive end-to-end tests for ALEPH v0.7.0 upgrades:
//! - Expanded stdlib (CBOR, MsgPack, Proto, PersistentMap, QuadTree2D, BloomFilter,
//!   LruCache, InMemoryDb, ML inference, bounded channels, par_map, HTTP/WS, sandboxed FS, pkg_digest)
//! - Multi-target codegen (real gcc C11, rustc Rust 2021, Node binary WASM, python3 Python, TS, WAT)
//! - Prover extensions (infer_contracts, bounded quantifiers, parallel determinism, @ALEPH-CERT-1)
//! - Agent tooling (--json repair hints, typed holes, refine, fuzz, search, compat, verified corpus)
//! - VM optimization correctness (recursive fib, for-loop exact ints, ML builtins, hole guard)

use crate::agent;
use crate::codegen;
use crate::json::{parse_json, Json};
use crate::mcp;
use crate::parser::parse;
use crate::prover_ext;
use crate::stdlib;
use crate::types::verify_program;
use crate::vm::run_program;
use std::fs;
use std::process::Command;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("aleph_v07_test_{}_{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn test_stdlib_cbor_msgpack_proto_roundtrip() {
    let sample = Json::obj(vec![
        ("name", Json::s("aleph")),
        ("ver", Json::Num(7.0)),
        ("neg", Json::Num(-42.0)),
        ("pi", Json::Num(3.14159)),
        ("ok", Json::Bool(true)),
        ("empty", Json::Null),
        ("arr", Json::Arr(vec![Json::Num(1.0), Json::s("two"), Json::Bool(false)])),
    ]);

    let cbor = stdlib::cbor_encode(&sample).unwrap();
    let cbor_rt = stdlib::cbor_decode(&cbor).unwrap();
    assert_eq!(cbor_rt.get("name").unwrap().as_str(), Some("aleph"));
    assert_eq!(cbor_rt.get("neg").unwrap().as_f64(), Some(-42.0));
    assert_eq!(cbor_rt.get("ok").unwrap().as_bool(), Some(true));
    assert_eq!(cbor_rt.get("arr").unwrap().as_arr().unwrap().len(), 3);

    let mp = stdlib::msgpack_encode(&sample).unwrap();
    let mp_rt = stdlib::msgpack_decode(&mp).unwrap();
    assert_eq!(mp_rt.get("name").unwrap().as_str(), Some("aleph"));
    assert_eq!(mp_rt.get("neg").unwrap().as_f64(), Some(-42.0));
    assert!((mp_rt.get("pi").unwrap().as_f64().unwrap() - 3.14159).abs() < 1e-12);
    assert_eq!(mp_rt.get("arr").unwrap().as_arr().unwrap().len(), 3);

    let fields = vec![
        (1, stdlib::ProtoValue::Varint(300)),
        (2, stdlib::ProtoValue::Fixed64(3.25)),
        (3, stdlib::ProtoValue::Bytes(b"hello-proto".to_vec())),
    ];
    let wire = stdlib::proto_encode(&fields);
    let dec = stdlib::proto_decode(&wire).unwrap();
    assert_eq!(dec, fields);

    // Reject deeply nested or truncated malformed inputs
    assert!(stdlib::cbor_decode(&[0x9f]).is_err());
    assert!(stdlib::msgpack_decode(&[0x93, 0x01]).is_err());
    assert!(stdlib::proto_decode(&[0x08, 0x80]).is_err());
}

#[test]
fn test_stdlib_collections_and_db() {
    // PersistentMap keeps previous snapshot immutable
    let m0: stdlib::PersistentMap<String, i64> = stdlib::PersistentMap::new();
    let m1 = m0.insert("a".into(), 10);
    let m2 = m1.insert("b".into(), 20);
    let m3 = m2.insert("a".into(), 99);
    assert_eq!(m0.len(), 0);
    assert_eq!(m1.get(&"a".into()), Some(&10));
    assert_eq!(m1.get(&"b".into()), None);
    assert_eq!(m2.get(&"a".into()), Some(&10));
    assert_eq!(m3.get(&"a".into()), Some(&99));

    // QuadTree2D range query & nearest neighbor
    let mut qt = stdlib::QuadTree2D::new(0.0, 0.0, 100.0, 100.0);
    qt.insert(stdlib::Point2D { x: 10.0, y: 10.0, id: 1 });
    qt.insert(stdlib::Point2D { x: 12.0, y: 15.0, id: 2 });
    qt.insert(stdlib::Point2D { x: 85.0, y: 90.0, id: 3 });
    let mut hits = Vec::new();
    qt.query_rect(0.0, 0.0, 20.0, 20.0, &mut hits);
    assert_eq!(hits.len(), 2);
    let nn = qt.nearest(11.0, 11.0).unwrap();
    assert_eq!(nn.id, 1);

    // BloomFilter
    let mut bf = stdlib::BloomFilter::new(256, 3);
    bf.insert(b"aleph");
    bf.insert(b"sculta");
    assert!(bf.might_contain(b"aleph"));
    assert!(bf.might_contain(b"sculta"));

    // LruCache eviction order
    let mut lru = stdlib::LruCache::new(2);
    lru.put("k1", 1);
    lru.put("k2", 2);
    assert_eq!(lru.get(&"k1"), Some(1)); // k1 now most recent
    lru.put("k3", 3); // evicts k2
    assert_eq!(lru.get(&"k2"), None);
    assert_eq!(lru.get(&"k1"), Some(1));
    assert_eq!(lru.get(&"k3"), Some(3));

    // InMemoryDb insert/select/delete
    let mut db = stdlib::InMemoryDb::new();
    db.insert("users", Json::obj(vec![("role", Json::s("admin")), ("name", Json::s("ada"))]));
    db.insert("users", Json::obj(vec![("role", Json::s("user")), ("name", Json::s("bob"))]));
    assert_eq!(db.count("users"), 2);
    let admins = db.select_eq("users", "role", &Json::s("admin"));
    assert_eq!(admins.len(), 1);
    assert_eq!(admins[0].get("name").unwrap().as_str(), Some("ada"));
    assert_eq!(db.delete_eq("users", "role", &Json::s("user")), 1);
    assert_eq!(db.count("users"), 1);
}

#[test]
fn test_stdlib_ml_concurrency_net_fs_pkg() {
    // ML primitives
    assert_eq!(stdlib::relu(-3.0), 0.0);
    assert_eq!(stdlib::relu(4.5), 4.5);
    assert!((stdlib::sigmoid(0.0) - 0.5).abs() < 1e-12);
    assert!((stdlib::gelu(0.0)).abs() < 1e-12);
    let sm = stdlib::softmax(&[1.0, 2.0, 3.0]);
    let sm_sum: f64 = sm.iter().sum();
    assert!((sm_sum - 1.0).abs() < 1e-12);
    assert_eq!(stdlib::argmax(&sm), Some(2));
    let ln = stdlib::layer_norm(&[1.0, 2.0, 3.0], 1e-5);
    let mean: f64 = ln.iter().sum::<f64>() / ln.len() as f64;
    assert!(mean.abs() < 1e-9);
    assert!((stdlib::dot(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]).unwrap() - 32.0).abs() < 1e-12);
    assert!((stdlib::cosine_sim(&[1.0, 0.0], &[0.0, 1.0]).unwrap()).abs() < 1e-12);
    let mm = stdlib::matmul_flat(&[1.0, 2.0, 3.0, 4.0], &[5.0, 6.0, 7.0, 8.0], 2, 2, 2).unwrap();
    assert_eq!(mm, vec![19.0, 22.0, 43.0, 50.0]);
    let dense = stdlib::dense_forward(&[1.0, 2.0], &[1.0, 2.0, 3.0, 4.0], &[0.5, -0.5], 2).unwrap();
    assert_eq!(dense, vec![5.5, 10.5]);
    assert_eq!(stdlib::conv1d(&[1.0, 2.0, 3.0], &[1.0, 1.0]), vec![3.0, 5.0]);

    // Concurrency: bounded channel + par_map
    let (tx, rx) = stdlib::bounded_channel(4);
    tx.send(7).unwrap();
    tx.send(11).unwrap();
    assert_eq!(rx.recv().unwrap(), 7);
    assert_eq!(rx.recv().unwrap(), 11);
    let sq = stdlib::par_map(&[1, 2, 3, 4, 5, 6, 7, 8], 4, |x| x * x);
    assert_eq!(sq, vec![1, 4, 9, 16, 25, 36, 49, 64]);

    // HTTP parse/format
    let raw_req = "GET /health?v=1 HTTP/1.1\r\nHost: localhost\r\nX-Test: ok\r\n\r\nhi";
    let req = stdlib::http_parse_request(raw_req).unwrap();
    assert_eq!(req.method, "GET");
    assert_eq!(req.path, "/health?v=1");
    assert!(req.headers.iter().any(|(k, v)| k == "x-test" && v == "ok"));
    assert_eq!(req.body, "hi");
    let resp = stdlib::http_format_response(200, "OK", "text/plain", "pong");
    assert!(resp.starts_with("HTTP/1.1 200 OK\r\n") && resp.ends_with("\r\n\r\npong"));

    // RFC 6455 official WebSocket accept key test vector
    assert_eq!(
        stdlib::ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
    let frame = stdlib::ws_encode_frame(1, b"aleph-ws");
    let (op, payload, used) = stdlib::ws_decode_frame(&frame).unwrap();
    assert_eq!(op, 1);
    assert_eq!(payload, b"aleph-ws");
    assert_eq!(used, frame.len());
    // Masked client->server frame
    let mask = [0x37u8, 0xfa, 0x21, 0x3d];
    let mut masked = vec![0x81, 0x80 | 5];
    masked.extend_from_slice(&mask);
    for (i, b) in b"Hello".iter().enumerate() {
        masked.push(b ^ mask[i % 4]);
    }
    let (op2, pay2, _) = stdlib::ws_decode_frame(&masked).unwrap();
    assert_eq!(op2, 1);
    assert_eq!(pay2, b"Hello");

    // Sandboxed FS traversal protection
    assert!(stdlib::sandbox_fs_read("../etc/passwd").is_err());
    assert!(stdlib::sandbox_fs_write("../escape.txt", "x", true).is_err());

    // Content-addressed digest
    let d = stdlib::pkg_digest("fn main() { out 1 }");
    assert!(d.starts_with("sha256:") && d.len() == 71);
    assert!(stdlib::pkg_verify_digest("fn main() { out 1 }", &d));
    assert!(!stdlib::pkg_verify_digest("fn main() { out 2 }", &d));
}

#[test]
fn test_codegen_all_targets_execute() {
    let src = r#"
fn fib(n: int[0..40]) -> int decreases n {
    if n <= 1 {
        return n
    } else {
        return fib(n - 1) + fib(n - 2)
    }
}

fn sum_to(n: int[0..1000]) -> int {
    mut acc = 0
    for i in 1..=n {
        acc += i
    }
    return acc
}

fn main() {
    out fib(15)
    out sum_to(10)
}
"#;
    let prog = parse(src).unwrap();
    let dir = tmp_dir("codegen");

    // 1. C11 compiled & executed via gcc
    let c_src = codegen::emit_c(&prog).unwrap();
    let c_path = dir.join("prog.c");
    let c_bin = dir.join("prog_c");
    fs::write(&c_path, &c_src).unwrap();
    let gcc_ok = Command::new("gcc")
        .args(["-O2", "-std=c11", c_path.to_str().unwrap(), "-lm", "-o", c_bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(gcc_ok.status.success(), "gcc failed: {}", String::from_utf8_lossy(&gcc_ok.stderr));
    let c_out = Command::new(&c_bin).output().unwrap();
    assert!(c_out.status.success());
    let c_txt = String::from_utf8_lossy(&c_out.stdout);
    assert_eq!(c_txt.trim().lines().collect::<Vec<_>>(), vec!["610", "55"]);

    // 2. Rust 2021 compiled & executed via rustc
    let rs_src = codegen::emit_rust(&prog).unwrap();
    let rs_path = dir.join("prog.rs");
    let rs_bin = dir.join("prog_rs");
    fs::write(&rs_path, &rs_src).unwrap();
    let rustc_ok = Command::new("rustc")
        .args(["-O", "--edition=2021", rs_path.to_str().unwrap(), "-o", rs_bin.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(rustc_ok.status.success(), "rustc failed: {}", String::from_utf8_lossy(&rustc_ok.stderr));
    let rs_out = Command::new(&rs_bin).output().unwrap();
    assert!(rs_out.status.success());
    let rs_txt = String::from_utf8_lossy(&rs_out.stdout);
    assert_eq!(rs_txt.trim().lines().collect::<Vec<_>>(), vec!["610", "55"]);

    // 3. Real WebAssembly 1.0 binary instantiated & executed via Node
    let wasm = codegen::emit_wasm(&prog).unwrap();
    assert_eq!(&wasm[..4], b"\0asm");
    let wasm_path = dir.join("prog.wasm");
    fs::write(&wasm_path, &wasm).unwrap();
    let js = format!(
        "const fs = require('fs'); \
         const buf = fs.readFileSync({}); \
         WebAssembly.instantiate(buf).then(({{instance}}) => {{ \
           const f = instance.exports.fib(25n); \
           const s = instance.exports.sum_to(10n); \
           console.log(f.toString() + ',' + s.toString()); \
         }});",
        Json::s(wasm_path.to_str().unwrap()).stringify()
    );
    let node_out = Command::new("node").args(["-e", &js]).output().unwrap();
    assert!(node_out.status.success(), "node wasm failed: {}", String::from_utf8_lossy(&node_out.stderr));
    assert_eq!(String::from_utf8_lossy(&node_out.stdout).trim(), "75025,55");

    // 4. Python executed via python3
    let py_src = codegen::emit_python(&prog).unwrap();
    let py_path = dir.join("prog.py");
    fs::write(&py_path, &py_src).unwrap();
    let py_out = Command::new("python3").arg(&py_path).output().unwrap();
    assert!(py_out.status.success(), "python3 failed: {}", String::from_utf8_lossy(&py_out.stderr));
    assert_eq!(String::from_utf8_lossy(&py_out.stdout).trim().lines().collect::<Vec<_>>(), vec!["610", "55"]);

    // 5. TypeScript & WAT structure check (including integer truncating division)
    let ts_src = codegen::emit_typescript(&prog).unwrap();
    assert!(ts_src.contains("function fib(") && ts_src.contains("function sum_to("));
    let div_prog = parse("fn idiv(a: int, b: int[1..10]) -> int { return a / b }\n").unwrap();
    let div_ts = codegen::emit_typescript(&div_prog).unwrap();
    assert!(div_ts.contains("Math.trunc"), "ts={}", div_ts);
    let wat = codegen::emit_wat(&prog).unwrap();
    assert!(wat.contains("(module") && wat.contains("fib"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_prover_ext_infer_quant_parallel_and_cert() {
    let src = r#"
fn sq_pos(x: float[1..10]) -> float {
    x * x
}

fn loop_acc(n: int[1..20]) -> int {
    mut s = 0
    for i in 0..n {
        s = s + 1
    }
    return s
}

prove p1(x: float[-5..5]) { x * x >= 0 }
prove p2(a: float[0..10], b: float[0..10]) { (a + b) * (a + b) == a * a + 2 * a * b + b * b }
prove p3(x: float[2..8]) { x > 0 }
"#;
    let prog = parse(src).unwrap();
    let inferred = prover_ext::infer_contracts(&prog);
    assert!(inferred.iter().any(|c| c.target == "sq_pos" && c.formula == "result > 0"), "inferred={:?}", inferred);
    assert!(inferred.iter().any(|c| c.kind == "loop_inv" && c.target.contains("loop_acc")), "inferred={:?}", inferred);

    // Bounded quantifiers
    let env0 = crate::prover::Env::default();
    let q1 = parse("prove _q(i: int) { i * i >= i }").unwrap();
    let e1 = match &q1.items[0] { crate::ast::Item::Prove(p) => &p.goal, _ => unreachable!() };
    assert_eq!(prover_ext::check_bounded_quantifier("i", 1, 50, true, false, e1, &env0).status, crate::prover::ProofStatus::Proved);
    let q2 = parse("prove _q(i: int) { i < 5 }").unwrap();
    let e2 = match &q2.items[0] { crate::ast::Item::Prove(p) => &p.goal, _ => unreachable!() };
    assert_eq!(prover_ext::check_bounded_quantifier("i", 1, 10, true, false, e2, &env0).status, crate::prover::ProofStatus::Refuted);
    let q3 = parse("prove _q(i: int) { i == 7 }").unwrap();
    let e3 = match &q3.items[0] { crate::ast::Item::Prove(p) => &p.goal, _ => unreachable!() };
    assert_eq!(prover_ext::check_bounded_quantifier("i", 1, 10, true, true, e3, &env0).status, crate::prover::ProofStatus::Proved);
    let q4 = parse("prove _q(i: int) { i == 99 }").unwrap();
    let e4 = match &q4.items[0] { crate::ast::Item::Prove(p) => &p.goal, _ => unreachable!() };
    assert_eq!(prover_ext::check_bounded_quantifier("i", 1, 10, true, true, e4, &env0).status, crate::prover::ProofStatus::Refuted);

    // Parallel verification matches sequential deterministically
    let seq = verify_program(&prog);
    let par = prover_ext::verify_program_parallel(&prog);
    assert_eq!(seq.proved_count(), par.proved_count());
    assert_eq!(seq.refuted_count(), par.refuted_count());
    assert_eq!(seq.proofs.len(), par.proofs.len());
    for (a, b) in seq.proofs.iter().zip(par.proofs.iter()) {
        assert_eq!(a.label, b.label);
        assert_eq!(a.status, b.status);
    }

    // Proof certificate emit, verify, and tamper detection
    let cert_json = prover_ext::emit_proof_certificate(src, &par).stringify();
    assert!(prover_ext::verify_proof_certificate(&cert_json, Some(src)).is_ok());
    // Tampering source must fail
    assert!(prover_ext::verify_proof_certificate(&cert_json, Some("prove fake { 1 == 2 }")).is_err());
    // Tampering status inside certificate JSON must fail chain verification
    let tampered = cert_json.replace("PROVED", "REFUTED");
    if tampered != cert_json {
        assert!(prover_ext::verify_proof_certificate(&tampered, Some(src)).is_err());
    }
}

#[test]
fn test_agent_tooling_holes_fuzz_compat_and_corpus() {
    // Holes + structured JSON report
    let partial = "fn todo_fn(x: int[0..10]) -> int { return hole(\"compute\") }\nfn main() { out todo_fn(1) }\n";
    let p_prog = parse(partial).unwrap();
    let p_rep = verify_program(&p_prog);
    let j = agent::report_to_json(partial, &p_rep, Some(&p_prog));
    assert_eq!(j.get("ok").unwrap().as_bool(), Some(false));
    assert_eq!(j.get("holes").unwrap().as_arr().unwrap().len(), 1);
    assert!(run_program(&p_prog).is_err()); // VM must refuse executing hole()

    // Refine pipeline
    let clean = "fn dbl(x: int[1..50]) -> int post result > x { return x * 2 }\nfn main() { out dbl(7) }\n";
    let refined = agent::refine_pipeline(clean).unwrap();
    assert_eq!(refined.get("verification").unwrap().get("ok").unwrap().as_bool(), Some(true));
    assert!(refined.get("certificate_sha256").and_then(|v| v.as_str()).map(|s| s.len() == 64).unwrap_or(false));
    assert!(refined.get("packed_alc1").and_then(|v| v.as_str()).map(|s| s.starts_with("@ALC1")).unwrap_or(false));

    // Fuzzing catches broken refinement / runtime errors and passes valid fn
    let fuzz_ok = agent::fuzz_program(clean, Some("dbl"), 24).unwrap();
    assert_eq!(fuzz_ok.get("passed").unwrap().as_f64(), Some(24.0));
    assert!(fuzz_ok.get("failures").unwrap().as_arr().unwrap().is_empty());

    // Project search inside sandboxed ALEPH root
    let hits = agent::project_search("ALEPH-CERT-1", 5).unwrap();
    assert!(!hits.get("hits").unwrap().as_arr().unwrap().is_empty());

    // Compat front-end lowering
    let py_math = "def sq(x):\n  return x ** 2 if x ≥ 0 else 0\n";
    let lowered = agent::lower_compat(py_math);
    assert!(lowered.contains("fn sq(") && lowered.contains(">="));

    // Synthetic verified corpus (every entry parsed & proved!)
    let corpus = agent::generate_verified_corpus(32);
    assert_eq!(corpus.len(), 32);
    let mut total_proved = 0.0;
    for line in &corpus {
        let obj = parse_json(line).unwrap();
        let pv = obj.get("proved").and_then(|v| v.as_f64()).unwrap();
        total_proved += pv;
        assert!(obj.get("alc1").and_then(|v| v.as_str()).map(|s| s.starts_with("@ALC1")).unwrap_or(false));
        assert!(obj.get("ir1").and_then(|v| v.as_str()).map(|s| s.starts_with("@IR1")).unwrap_or(false));
        assert!(obj.get("sha256").and_then(|v| v.as_str()).map(|s| s.len() == 64).unwrap_or(false));
        let code = obj.get("code").unwrap().as_str().unwrap();
        let cp = parse(code).unwrap();
        let cr = verify_program(&cp);
        assert!(!cr.has_errors() && cr.unproved_count() == 0, "corpus entry failed: {}", code);
    }
    assert!(total_proved >= 20.0, "expected >= 20 total proofs in corpus, got {}", total_proved);

    // MCP exposes all 19+ tools including the 7 v0.7.0 tools
    let tools = mcp::tools_list_json();
    let arr = tools.as_arr().unwrap();
    assert!(arr.len() >= 19, "expected >= 19 MCP tools, got {}", arr.len());
    let names: Vec<&str> = arr.iter().filter_map(|t| t.get("name").and_then(|v| v.as_str())).collect();
    for expected in ["aleph_emit", "aleph_infer", "aleph_cert", "aleph_refine", "aleph_fuzz", "aleph_search", "aleph_stdlib"] {
        assert!(names.contains(&expected), "missing MCP tool {}", expected);
    }
}

#[test]
fn test_vm_ml_builtins_and_for_exact_ints() {
    let src = r#"
fn main() {
    mut sum = 0
    for i in 1..=10 {
        sum += i
    }
    out sum
    out relu(-2.5)
    out argmax([0.1, 2.5, 1.2])
    out dot([1, 2, 3], [4, 5, 6])
}
"#;
    let prog = parse(src).unwrap();
    let rep = verify_program(&prog);
    assert!(!rep.has_errors());
    let res = run_program(&prog).unwrap();
    assert_eq!(res.outputs, vec!["55", "0", "1", "32"]);
}
