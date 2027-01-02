use crate::ir;
use crate::modules;
use crate::parser::parse;
use crate::printer::{pack_ai, unpack_ai};
use crate::prune::distill_program;
use crate::types::verify_program;
use crate::vm::{run_program, Value};
use std::fs;

fn check_and_run(src: &str) -> crate::vm::VmResult {
    let prog = parse(src).unwrap_or_else(|d| panic!("parse failed: {}", d));
    let rep = verify_program(&prog);
    assert!(
        !rep.has_errors(),
        "verification errors: {:?}",
        rep.diagnostics.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>()
    );
    run_program(&prog).unwrap_or_else(|e| panic!("vm failed: {}", e))
}

#[test]
fn v08_struct_create_access_mutate_and_units() {
    let src = r#"
struct Vec2 {
  x: float m,
  y: float m,
}

fn shift(dx: float m, dy: float m) -> float m {
  let mut p: Vec2 = Vec2 { x: 3.0m, y: 4.0m }
  p.x += dx
  p.y = p.y + dy
  return p.x + p.y
}

fn main() {
  out shift(2.0m, 1.0m)
}
"#;
    let res = check_and_run(src);
    assert_eq!(res.outputs, vec!["10"]);

    // Missing field rejected with E216
    let bad = parse(
        r#"
struct Point { x: int, y: int }
fn main() { let p = Point { x: 1 }; out p.x }
"#,
    )
    .unwrap();
    let rep = verify_program(&bad);
    assert!(rep.diagnostics.iter().any(|d| d.code == "E216"));

    // Unit mismatch on struct field rejected with E202
    let bad_u = parse(
        r#"
struct Dist { d: float m }
fn main() { let x = Dist { d: 5.0s }; out x.d }
"#,
    )
    .unwrap();
    let rep_u = verify_program(&bad_u);
    assert!(rep_u.diagnostics.iter().any(|d| d.code == "E202"));
}

#[test]
fn v08_enum_adt_and_exhaustive_match() {
    let src = r#"
enum Shape {
  Point,
  Circle(float),
  Rect(float, float),
}

fn area(s: Shape) -> float {
  return match s {
    Shape::Point => 0.0,
    Shape::Circle(r) => 3.0 * r * r,
    Shape::Rect(w, h) => w * h,
  }
}

fn main() {
  let a = area(Shape::Point)
  let b = area(Shape::Circle(2.0))
  let c = area(Shape::Rect(3.0, 5.0))
  out a + b + c
}
"#;
    let res = check_and_run(src);
    assert_eq!(res.outputs, vec!["27"]);

    // Non-exhaustive match on enum rejected with E214
    let non_exh = parse(
        r#"
enum Color { Red, Green, Blue }
fn code(c: Color) -> int {
  return match c {
    Color::Red => 1,
    Color::Green => 2,
  }
}
"#,
    )
    .unwrap();
    let rep = verify_program(&non_exh);
    assert!(
        rep.diagnostics.iter().any(|d| d.code == "E214" && d.message.contains("Color::Blue")),
        "expected E214 naming Color::Blue, got {:?}",
        rep.diagnostics
    );

    // Non-exhaustive match on bool rejected with E214
    let bad_bool = parse(
        r#"
fn f(flag: bool) -> int {
  return match flag {
    true => 1,
  }
}
"#,
    )
    .unwrap();
    let rep_b = verify_program(&bad_bool);
    assert!(rep_b.diagnostics.iter().any(|d| d.code == "E214"));
}

#[test]
fn v08_option_result_and_try_propagation() {
    let src = r#"
fn safe_div(a: int, b: int) -> Result<int, str> {
  if b == 0 {
    return Err("div_by_zero")
  }
  return Ok(a / b)
}

fn compute(a: int, b: int) -> Result<int, str> {
  let q = safe_div(a, b)?
  return Ok(q + 10)
}

fn find_val(flag: bool) -> Option<int> {
  if flag { return Some(42) }
  return None
}

fn add_opt(flag: bool) -> Option<int> {
  let v = find_val(flag)?
  return Some(v + 8)
}

fn main() {
  let r1 = compute(20, 4)
  let r2 = compute(20, 0)
  out match r1 { Ok(v) => v, Err(_) => -1 }
  out match r2 { Ok(v) => v, Err(msg) => msg }
  out unwrap_or(add_opt(true), 0)
  out is_none(add_opt(false))
}
"#;
    let res = check_and_run(src);
    assert_eq!(res.outputs, vec!["15", "div_by_zero", "50", "true"]);

    // `?` outside Option/Result fn rejected with E215
    let bad = parse(
        r#"
fn boom() -> int {
  let x = Some(1)?
  return x
}
"#,
    )
    .unwrap();
    let rep = verify_program(&bad);
    assert!(rep.diagnostics.iter().any(|d| d.code == "E215"));
}

#[test]
fn v08_maps_tuples_and_ufcs() {
    let src = r#"
fn pair_sum(t: (int, int)) -> int {
  return t.0 + t.1
}

fn main() {
  let t = (10, 32)
  out pair_sum(t)
  out match t { (a, b) => a * 10 + b, _ => 0 }

  let mut scores: map<str, int> = {"alice": 10, "bob": 20}
  scores["carol"] = 30
  out len(scores)
  out scores["bob"]
  out scores.has("alice")
  out scores.get("missing", -1)
  out len(keys(scores))

  let empty = map{}
  out len(empty)
}
"#;
    let res = check_and_run(src);
    assert_eq!(res.outputs, vec!["42", "132", "3", "20", "true", "-1", "3", "0"]);
}

#[test]
fn v08_modules_sandbox_cycles_and_roundtrip() {
    let dir = std::env::temp_dir().join("aleph_v08_mod_test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();

    fs::write(
        dir.join("sub/mathx.al"),
        "pub struct Pair { a: int, b: int }\npub fn pair_dot(p: Pair) -> int { return p.a * p.b }\n",
    )
    .unwrap();
    let main_path = dir.join("main.al");
    fs::write(
        &main_path,
        "import \"sub/mathx\"\nfn main() { let p = Pair { a: 6, b: 7 }; out pair_dot(p) }\n",
    )
    .unwrap();

    let resolved = modules::resolve_file(&main_path).unwrap();
    assert_eq!(resolved.modules.len(), 1);
    assert_eq!(resolved.modules[0].sha256.len(), 64);
    let rep = verify_program(&resolved.program);
    assert!(!rep.has_errors(), "{:?}", rep.diagnostics);
    let vm = run_program(&resolved.program).unwrap();
    assert_eq!(vm.outputs, vec!["42"]);

    // Pack/unpack + IR1 + distill round-trip
    let packed = pack_ai(&resolved.program);
    let unpacked = unpack_ai(&packed).unwrap();
    let _ = ir::lower_program(&unpacked);
    let _ = distill_program(&unpacked, "");

    // Circular import rejected with E301
    fs::write(dir.join("a.al"), "import \"b.al\"\nfn fa() -> int { return 1 }\n").unwrap();
    fs::write(dir.join("b.al"), "import \"a.al\"\nfn fb() -> int { return 2 }\n").unwrap();
    let cyc = modules::resolve_file(&dir.join("a.al")).unwrap_err();
    assert_eq!(cyc.code, "E301");

    // Traversal escape rejected with E302
    fs::write(dir.join("esc.al"), "import \"../outside.al\"\nfn main() {}\n").unwrap();
    let esc = modules::resolve_file(&dir.join("esc.al")).unwrap_err();
    assert_eq!(esc.code, "E302");

    // Sanity check Value::Enum formatting
    let v = Value::Enum { enum_name: "Option".into(), variant: "Some".into(), args: vec![Value::Int(7)] };
    assert_eq!(format!("{}", v), "Option::Some(7)");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v08_phase2_stdlib_codecs_db_spatial_and_cache() {
    let src = r#"
fn main() {
  // CBOR / MsgPack / Proto / JSON / Base64 / Hex
  let obj = {"name": "aleph", "ver": 8}
  let cbor_h = cbor_encode_hex(obj)
  let cbor_v = unwrap(cbor_decode_hex(cbor_h))
  out cbor_v["name"]

  let mp_h = msgpack_encode_hex(obj)
  let mp_v = unwrap(msgpack_decode_hex(mp_h))
  out mp_v["ver"]

  let pr_h = proto_encode_hex([(1, 42), (2, "ok")])
  let pr_v = unwrap(proto_decode_hex(pr_h))
  out pr_v[0].1
  out pr_v[1].1

  let js = json_encode({"k": 9})
  out unwrap(json_decode(js))["k"]
  out base64_encode("hi")

  // InMemoryDb
  let db = db_new()
  db_insert(db, "users", {"id": 1, "role": "admin"})
  db_insert(db, "users", {"id": 2, "role": "guest"})
  out db_count(db, "users")
  out len(db_select(db, "users", "role", "admin"))
  out db_delete(db, "users", "id", 2)
  out db_count(db, "users")

  // QuadTree2D
  let qt = qt_new(0.0, 0.0, 100.0, 100.0)
  out qt_insert(qt, 10.0, 10.0, 101)
  out qt_insert(qt, 90.0, 90.0, 202)
  out len(qt_query(qt, 0.0, 0.0, 20.0, 20.0))
  out unwrap(qt_nearest(qt, 11.0, 9.0)).2

  // PersistentMap (immutable!)
  let p0 = pmap_new()
  let p1 = pmap_set(p0, "a", 123)
  out pmap_len(p0)
  out pmap_len(p1)
  out unwrap(pmap_get(p1, "a"))

  // BloomFilter & LruCache
  let bl = bloom_new(256, 3)
  bloom_insert(bl, "alpha")
  out bloom_check(bl, "alpha")

  let lru = lru_new(2)
  lru_put(lru, "k1", 10)
  lru_put(lru, "k2", 20)
  lru_put(lru, "k3", 30)
  out lru_len(lru)
  out is_none(lru_get(lru, "k1"))
  out unwrap(lru_get(lru, "k3"))
}
"#;
    let res = check_and_run(src);
    assert_eq!(
        res.outputs,
        vec![
            "aleph", "8", "42", "ok", "9", "aGk=",
            "2", "1", "1", "1",
            "true", "true", "1", "101",
            "0", "1", "123",
            "true",
            "2", "true", "30"
        ]
    );
}

#[test]
fn v08_phase2_stdlib_ml_concurrency_net_fs_pkg() {
    let dir = std::env::temp_dir().join("aleph_v08_fs_test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    std::env::set_var("ALEPH_FS_ROOT", &dir);

    let src = r#"
fn main() {
  // Extended ML
  out len(layer_norm([1.0, 2.0, 3.0], 0.00001))
  out matmul_flat([1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0], 2, 2, 2)[0]
  out dense_forward([1.0, 2.0], [3.0, 4.0], [1.0], 1)[0]
  out conv1d([1.0, 2.0, 3.0], [1.0, 1.0])[0]

  // Concurrency
  let ch = chan_new(2)
  out chan_send(ch, 77)
  out unwrap(chan_recv(ch))
  out is_none(chan_recv(ch))
  let primes = par_apply("is_prime", [2, 4, 17, 18])
  out primes[2]

  // Net & WebSocket
  let req = unwrap(http_parse_req("GET /hello HTTP/1.1\r\nHost: example.com\r\n\r\nhi"))
  out req["method"]
  out req["path"]
  out len(ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="))
  let frame = ws_encode_hex(1, "ping")
  out unwrap(ws_decode_hex(frame)).1

  // Sandboxed FS
  out unwrap(fs_write("hello.txt", "world", true))
  out unwrap(fs_read("hello.txt"))
  out is_err(fs_read("../escape.txt"))
  out len(unwrap(fs_list(".")))

  // Pkg digest
  let d = pkg_digest("fn main() {}")
  out pkg_verify_digest("fn main() {}", d)
}
"#;
    let res = check_and_run(src);
    assert_eq!(
        res.outputs,
        vec![
            "3", "19", "12", "3",
            "true", "77", "true", "true",
            "GET", "/hello", "28", "ping",
            "true", "world", "true", "1",
            "true"
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v08_phase3_codegen_parity_rust_py_ts_c() {
    use crate::codegen;
    use std::process::Command;

    let src_rs = r#"
struct Vec2 { x: int, y: int }
enum Kind { Zero, Val(int) }

fn make_sum(dx: int) -> int {
  let mut p: Vec2 = Vec2 { x: 10, y: 20 }
  p.x = p.x + dx
  let mut arr: list<int> = [1, 2, 3]
  arr[1] = p.x
  let t: (int, int) = (p.y, arr[1])
  let m: map<str, int> = {"a": 5}
  let _k: Kind = Kind::Val(7)
  return t.0 + t.1 + len(arr) + len(m)
}

fn main() {
  out make_sum(4)
}
"#;
    let prog_rs = parse(src_rs).unwrap();
    // C backend must fail cleanly on aggregates instead of emitting invalid void* code
    let c_err = codegen::emit_c(&prog_rs).unwrap_err();
    assert!(c_err.contains("struct") || c_err.contains("aggregate"), "unexpected C err: {}", c_err);

    // Rust backend emits structs, enums, maps, tuples, lists, field/index mutation and runs via rustc
    let rs = codegen::emit_rust(&prog_rs).unwrap();
    assert!(rs.contains("struct Vec2") && rs.contains("enum Kind") && rs.contains("BTreeMap::from"));
    let dir = std::env::temp_dir().join(format!("aleph_v08_p3_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let rs_path = dir.join("out.rs");
    let rs_bin = dir.join("out_rs");
    fs::write(&rs_path, &rs).unwrap();
    let rc = Command::new("rustc").args(["-O", "--edition=2021"]).arg(&rs_path).arg("-o").arg(&rs_bin).status().unwrap();
    assert!(rc.success(), "rustc failed on:\n{}", rs);
    let ro = Command::new(&rs_bin).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&ro.stdout).trim(), "38");

    // Python backend emits @dataclass, lists, tuples, maps, field/index mutation and runs via python3
    let src_py = r#"
struct Vec2 { x: int, y: int }

fn calc(dx: int) -> int {
  let p = Vec2 { x: 10, y: 20 }
  p.x = p.x + dx
  let arr = [1, 2, 3]
  arr[1] = p.x
  let m = {"k": 5}
  let t = (p.y, arr[1])
  return t.0 + t.1 + len(arr) + m["k"]
}

fn main() {
  out calc(4)
}
"#;
    let prog_py = parse(src_py).unwrap();
    let py = codegen::emit_python(&prog_py).unwrap();
    assert!(py.contains("@dataclass") && py.contains("class Vec2:"));
    let py_path = dir.join("out.py");
    fs::write(&py_path, &py).unwrap();
    let po = Command::new("python3").arg(&py_path).output().unwrap();
    assert!(po.status.success(), "python3 failed:\n{}\n{}", py, String::from_utf8_lossy(&po.stderr));
    assert_eq!(String::from_utf8_lossy(&po.stdout).trim(), "42");

    // TypeScript backend emits interface, discriminated union, field/index mutation, Record & len
    let ts = codegen::emit_typescript(&prog_rs).unwrap();
    assert!(
        ts.contains("export interface Vec2")
            && ts.contains("export type Kind = { tag: \"Zero\" } | { tag: \"Val\"; args: [number] }")
            && ts.contains("p.x =")
            && ts.contains("arr[1] =")
            && ts.contains(".length"),
        "unexpected TS output:\n{}",
        ts
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v08_phase3_wasm_linear_memory_strings_lists_and_trap() {
    use crate::codegen;
    use std::process::Command;

    let src = r#"
fn greeting() -> str {
  return "aleph-wasm"
}

fn str_len_demo() -> int {
  let s = "hello!"
  return len(s)
}

fn list_ops(idx: int) -> int {
  let mut xs = [10, 20, 30, 40]
  xs[2] = 99
  return xs[idx] + len(xs) * 100
}

fn list_f64(idx: int) -> float {
  let xs = [5, 7]
  return xs[idx] + 0.5
}
"#;
    let prog = parse(src).unwrap();
    let wasm = codegen::emit_wasm(&prog).unwrap();
    let wat = codegen::emit_wat(&prog).unwrap();
    assert!(wat.contains("(memory (export \"memory\") 1)") && wat.contains("(global $heap (mut i32))"));

    let dir = std::env::temp_dir().join(format!("aleph_v08_wasm_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let wasm_path = dir.join("mod.wasm");
    fs::write(&wasm_path, &wasm).unwrap();

    let js = format!(
        r#"
const fs = require('fs');
const bytes = fs.readFileSync({});
WebAssembly.instantiate(bytes).then(({{ instance }}) => {{
  const ex = instance.exports;
  const mem = new Uint8Array(ex.memory.buffer);
  const fat = ex.greeting();
  const off = Number(fat >> 32n);
  const len = Number(fat & 0xffffffffn);
  const s = new TextDecoder().decode(mem.slice(off, off + len));
  if (s !== 'aleph-wasm') throw new Error('bad str: ' + s);
  if (ex.str_len_demo() !== 6n) throw new Error('bad str len');
  if (ex.list_ops(2n) !== 499n) throw new Error('bad list_ops(2): ' + ex.list_ops(2n));
  if (ex.list_ops(0n) !== 410n) throw new Error('bad list_ops(0)');
  if (ex.list_f64(1n) !== 7.5) throw new Error('bad list_f64(1): ' + ex.list_f64(1n));
  let trapped = false;
  try {{ ex.list_ops(4n); }} catch (e) {{ trapped = true; }}
  if (!trapped) throw new Error('expected OOB trap for idx=4');
  let trappedNeg = false;
  try {{ ex.list_ops(-1n); }} catch (e) {{ trappedNeg = true; }}
  if (!trappedNeg) throw new Error('expected OOB trap for idx=-1');
  console.log('WASM_OK');
}}).catch(e => {{ console.error(e); process.exit(1); }});
"#,
        serde_path(&wasm_path)
    );
    let no = Command::new("node").args(["-e", &js]).output().unwrap();
    assert!(
        no.status.success() && String::from_utf8_lossy(&no.stdout).trim() == "WASM_OK",
        "node wasm test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&no.stdout),
        String::from_utf8_lossy(&no.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

fn serde_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", s)
}

#[test]
fn v08_phase4_richer_prover_inference() {
    use crate::prover_ext;

    let src = r#"
fn id_val(x: int) -> int {
  x
}

fn inc_one(x: int) -> int {
  x + 1
}

fn clamp_i(x: int, lo: int, hi: int) -> int pre lo <= hi {
  if x < lo { lo } else { if x > hi { hi } else { x } }
}

fn neg_sq(x: float[1..5]) -> float {
  -(x * x)
}

fn sym_and_monotone(n: int[1..20], base: int) -> int {
  let mut acc = base
  for i in 0..n {
    acc = acc + 2
  }
  let mut rem = n
  while rem > 0 {
    rem = rem - 1
  }
  return acc + rem
}
"#;
    let prog = parse(src).unwrap();
    let inferred = prover_ext::infer_contracts(&prog);
    let has = |target: &str, formula: &str| {
        inferred.iter().any(|c| c.target == target && c.formula == formula)
    };
    assert!(has("id_val", "result == x"), "inferred={:?}", inferred);
    assert!(has("inc_one", "result > x"), "inferred={:?}", inferred);
    assert!(has("clamp_i", "result >= lo"), "inferred={:?}", inferred);
    assert!(has("clamp_i", "result <= hi"), "inferred={:?}", inferred);
    assert!(has("neg_sq", "result < 0"), "inferred={:?}", inferred);
    assert!(has("sym_and_monotone::for(i)", "i >= 0 && i < n"), "inferred={:?}", inferred);
    assert!(has("sym_and_monotone::for(i)", "acc >= base"), "inferred={:?}", inferred);
    assert!(has("sym_and_monotone::while", "rem <= n"), "inferred={:?}", inferred);
}

#[test]
fn v08_phase4_repl_and_lsp() {
    use crate::json::{parse_json, Json};
    use crate::repl_lsp;

    // REPL multi-line function, persistent let, expression eval, :infer, :check
    let outputs = repl_lsp::eval_repl_lines(&[
        "fn double(x: int) -> int {",
        "  return x * 2",
        "}",
        "let base = 11",
        "double(base) + 20",
        ":check",
        ":clear",
        "1 + 2",
        ":quit",
    ]);
    assert!(outputs[0].starts_with("ok ("), "outputs={:?}", outputs);
    assert_eq!(outputs[1], "42", "outputs={:?}", outputs);
    assert!(outputs[2].contains("summary:"), "outputs={:?}", outputs);
    assert_eq!(outputs[3], "session cleared", "outputs={:?}", outputs);
    assert_eq!(outputs[4], "3", "outputs={:?}", outputs);

    // LSP initialize -> didOpen (error) -> didChange (ok) -> hover -> documentSymbol -> shutdown -> exit
    let mut state = repl_lsp::LspState::new();
    let init = parse_json(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).unwrap();
    let init_r = repl_lsp::handle_lsp_message(&mut state, &init);
    assert_eq!(init_r.len(), 1);
    assert_eq!(init_r[0].get("result").unwrap().get("serverInfo").unwrap().get("name").unwrap().as_str(), Some("aleph-lsp"));

    let bad_open = Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("method", Json::s("textDocument/didOpen")),
        (
            "params",
            Json::obj(vec![(
                "textDocument",
                Json::obj(vec![
                    ("uri", Json::s("file:///t.al")),
                    ("text", Json::s("struct P { x: int, y: int }\nfn main() { let p = P { x: 1 }; out p.x }\n")),
                ]),
            )]),
        ),
    ]);
    let d1 = repl_lsp::handle_lsp_message(&mut state, &bad_open);
    assert_eq!(d1.len(), 1);
    let arr1 = d1[0].get("params").unwrap().get("diagnostics").unwrap().as_arr().unwrap();
    assert!(!arr1.is_empty() && arr1[0].get("code").unwrap().as_str() == Some("E216"), "d1={:?}", d1);

    let good_src = "struct P { x: int, y: int }\nfn add_p(p: P) -> int { return p.x + p.y }\n";
    let good_chg = Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("method", Json::s("textDocument/didChange")),
        (
            "params",
            Json::obj(vec![
                ("textDocument", Json::obj(vec![("uri", Json::s("file:///t.al"))])),
                ("contentChanges", Json::Arr(vec![Json::obj(vec![("text", Json::s(good_src))])])),
            ]),
        ),
    ]);
    let d2 = repl_lsp::handle_lsp_message(&mut state, &good_chg);
    let arr2 = d2[0].get("params").unwrap().get("diagnostics").unwrap().as_arr().unwrap();
    assert!(arr2.iter().all(|d| d.get("severity").and_then(|v| v.as_f64()) != Some(1.0)), "unexpected error in d2={:?}", d2);

    let hover = parse_json(r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///t.al"},"position":{"line":1,"character":4}}}"#).unwrap();
    let hr = repl_lsp::handle_lsp_message(&mut state, &hover);
    let md = hr[0].get("result").unwrap().get("contents").unwrap().get("value").unwrap().as_str().unwrap();
    assert!(md.contains("fn add_p(p: P) -> int"), "hover md={}", md);

    let syms = parse_json(r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///t.al"}}}"#).unwrap();
    let sr = repl_lsp::handle_lsp_message(&mut state, &syms);
    assert_eq!(sr[0].get("result").unwrap().as_arr().unwrap().len(), 2);

    let sd = parse_json(r#"{"jsonrpc":"2.0","id":4,"method":"shutdown","params":null}"#).unwrap();
    assert_eq!(repl_lsp::handle_lsp_message(&mut state, &sd).len(), 1);
    let ex = parse_json(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#).unwrap();
    let _ = repl_lsp::handle_lsp_message(&mut state, &ex);
    assert_eq!(state.exit_code, Some(0));
}

#[test]
fn v08_phase5_effects_holes_lsp_grammar_and_mcp() {
    use crate::agent;
    use crate::effects;
    use crate::json::{parse_json, Json};
    use crate::mcp;
    use crate::repl_lsp;

    let src = r#"
fn pure_sum(n: int[1..10]) -> int {
  let mut s = 0
  for i in 0..n {
    s = s + i
  }
  return s
}

fn leaf_fs() -> Result<str, str> {
  return fs_read("data.txt")
}

fn caller_fs() -> Result<str, str> {
  return leaf_fs()
}

fn emit_out(x: int) {
  out pure_sum(x)
}

fn with_hole(flag: bool) -> int {
  return match flag {
    true => hole("then_branch"),
    false => 0,
  }
}
"#;
    let prog = parse(src).unwrap();
    let effs = effects::infer_effects(&prog);
    assert!(effs["pure_sum"].is_pure(), "pure_sum={:?}", effs["pure_sum"]);
    assert_eq!(effs["leaf_fs"].names(), vec!["fs"]);
    assert_eq!(effs["caller_fs"].names(), vec!["fs"], "transitive fs propagation failed");
    assert_eq!(effs["emit_out"].names(), vec!["io"]);
    assert_eq!(effs["with_hole"].names(), vec!["hole"]);

    // --require-pure enforcement emits E218 for impure functions and passes pure ones
    assert!(effects::check_require_pure(&prog, &["pure_sum".into()]).is_empty());
    let viols = effects::check_require_pure(&prog, &["caller_fs".into()]);
    assert_eq!(viols.len(), 1);
    assert_eq!(viols[0].code, "E218");
    assert!(viols[0].message.contains("fs"));

    // Hole scanning now enters match arms, structs, tuples, maps, and records fn_ret context
    let holes = agent::find_holes(&prog);
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0].get("name").unwrap().as_str(), Some("then_branch"));
    assert_eq!(holes[0].get("fn_ret").unwrap().as_str(), Some("int"));

    // LSP hover shows inferred static effects and inferred postconditions
    let hov_src = "fn inc(x: int) -> int {\n  x + 1\n}\nfn loud(x: int) {\n  out inc(x)\n}\n";
    let md_inc = repl_lsp::lsp_hover_markdown(hov_src, 0, 3).unwrap();
    assert!(md_inc.contains("effects: pure") && md_inc.contains("inferred post: result > x"), "md={}", md_inc);
    let md_loud = repl_lsp::lsp_hover_markdown(hov_src, 3, 3).unwrap();
    assert!(md_loud.contains("effects: io"), "md={}", md_loud);

    // MCP exposes 23+ tools (27 in Phase 8) + aleph://spec/grammar resource + working new tool handlers
    let tools = mcp::tools_list_json();
    assert!(tools.as_arr().unwrap().len() >= 23);

    let (eff_out, eff_err) = mcp::dispatch_tool(
        "aleph_effects",
        &Json::obj(vec![
            ("code", Json::s(src)),
            ("require_pure", Json::Arr(vec![Json::s("caller_fs")])),
        ]),
    );
    assert!(eff_err && eff_out.contains("E218"), "eff_out={}", eff_out);

    let (repl_out, repl_err) = mcp::dispatch_tool(
        "aleph_repl_eval",
        &Json::obj(vec![("lines", Json::Arr(vec![Json::s("let x = 20"), Json::s("x + 22")]))]),
    );
    assert!(!repl_err && repl_out.contains("42"), "repl_out={}", repl_out);

    let (hv_out, hv_err) = mcp::dispatch_tool(
        "aleph_lsp_hover",
        &Json::obj(vec![("code", Json::s(hov_src)), ("line", Json::Num(0.0)), ("col", Json::Num(3.0))]),
    );
    assert!(!hv_err && hv_out.contains("effects: pure"), "hv_out={}", hv_out);

    let (gr_out, gr_err) = mcp::dispatch_tool("aleph_grammar", &Json::obj(vec![]));
    assert!(!gr_err && gr_out.contains("ALEPH v0.8.0") && gr_out.len() < 4096);

    let res = parse_json(&mcp::handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":9,"method":"resources/read","params":{"uri":"aleph://spec/grammar"}}"#).unwrap()).unwrap();
    assert!(res.get("result").unwrap().get("contents").unwrap().as_arr().unwrap()[0].get("text").unwrap().as_str().unwrap().contains("E214"));
}

#[test]
fn v08_phase6_c11_structs_enums_ir_effects_and_corpus() {
    use crate::agent;
    use crate::codegen;
    use crate::json::parse_json;
    use std::process::Command;

    // 1. C11 backend emits real typedef structs, tagged-union enums, field mutation & switch-match, executed via gcc
    let src_c = r#"
struct Vec2 { x: int, y: int }
enum Shape { Point, Rect(int, int) }

fn area(s: Shape) -> int {
  return match s {
    Shape::Point => 0,
    Shape::Rect(w, h) => w * h,
  }
}

fn shift_sum(dx: int) -> int {
  let mut p: Vec2 = Vec2 { x: 10, y: 20 }
  p.x = p.x + dx
  return p.x + p.y
}

fn main() {
  let r: Shape = Shape::Rect(6, 7)
  out area(r)
  out area(Shape::Point)
  out shift_sum(5)
}
"#;
    let prog_c = parse(src_c).unwrap();
    let c_code = codegen::emit_c(&prog_c).unwrap();
    assert!(c_code.contains("typedef struct") && c_code.contains("enum Shape_Tag") && c_code.contains("switch ("));

    let dir = std::env::temp_dir().join(format!("aleph_v08_p6_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let c_path = dir.join("prog.c");
    let c_bin = dir.join("prog_c");
    fs::write(&c_path, &c_code).unwrap();
    let cc = Command::new("gcc").args(["-std=c11", "-O2"]).arg(&c_path).arg("-o").arg(&c_bin).arg("-lm").status().unwrap();
    assert!(cc.success(), "gcc failed on:\n{}", c_code);
    let co = Command::new(&c_bin).output().unwrap();
    assert!(co.status.success());
    assert_eq!(String::from_utf8_lossy(&co.stdout).trim().lines().collect::<Vec<_>>(), vec!["42", "0", "35"]);
    let _ = fs::remove_dir_all(&dir);

    // 2. IR1 embeds static effects + match pattern labels and round-trips losslessly
    let ir_prog = ir::lower_program(&prog_c);
    let ir_txt = ir::emit_compact(&ir_prog);
    assert!(ir_txt.contains("(\"pure\")") && ir_txt.contains("(\"io\")") && ir_txt.contains("arm:Shape::Rect(w, h)"), "ir={}", ir_txt);
    let ir_rt = ir::parse_compact(&ir_txt).unwrap();
    assert_eq!(ir_prog, ir_rt);

    // 3. Verified corpus now generates all 12 categories including v0.8.0 structs/enums/Result/?/maps + effects
    let lines = agent::generate_verified_corpus(24);
    assert_eq!(lines.len(), 24);
    let mut saw_struct = false;
    let mut saw_enum = false;
    let mut saw_result = false;
    let mut saw_map = false;
    for l in &lines {
        let j = parse_json(l).unwrap();
        assert!(j.get("effects").is_some());
        let code = j.get("code").unwrap().as_str().unwrap();
        if code.contains("struct Vec2_") { saw_struct = true; }
        if code.contains("enum Shape_") { saw_enum = true; }
        if code.contains("Result<int, str>") { saw_result = true; }
        if code.contains("map<str, int>") { saw_map = true; }
    }
    assert!(saw_struct && saw_enum && saw_result && saw_map, "missing v0.8 corpus categories");
}

#[test]
fn v08_phase8_ai_agent_runtime_bundle_and_mcp() {
    use crate::ai_runtime;
    use crate::effects;
    use crate::json::{parse_json, Json};
    use crate::mcp;

    // 1. VM builtins: json_repair, validate_schema, tool_call, ctx_new/put/get/tokens/compact + agent effect
    let src = r#"
fn agent_demo() -> int {
  let repaired = unwrap(json_repair("```json\n{name: 'aleph', score: 42, // note\n}\n```"))
  let schema = {
    "type": "map",
    "required": ["name", "score"],
    "properties": {
      "name": {"type": "str"},
      "score": {"type": "int", "min": 0, "max": 100}
    }
  }
  let ok_call = tool_call("grade", repaired, schema)
  let bad_call = tool_call("grade", {"name": "aleph", "score": 999}, schema)
  out is_ok(ok_call)
  out is_err(bad_call)

  let ctx = ctx_new(16)
  ctx_put(ctx, "old", "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty")
  ctx_put(ctx, "new", "keep me")
  out ctx_compact(ctx) >= 1
  out is_none(ctx_get(ctx, "old"))
  out unwrap(ctx_get(ctx, "new"))
  return repaired["score"]
}

fn main() {
  out agent_demo()
}
"#;
    let prog = parse(src).unwrap();
    let effs = effects::infer_effects(&prog);
    let names = effs["agent_demo"].names();
    assert!(names.contains(&"agent") && names.contains(&"io"), "effs={:?}", names);
    let res = check_and_run(src);
    assert_eq!(res.outputs, vec!["true", "true", "true", "true", "keep me", "42"]);

    // 2. Closed-loop hole fill: fill hole -> verify -> zero remaining holes -> valid cert digest
    let hole_src = "fn inc(x: int[0..10]) -> int post result > x {\n  return hole(\"body\")\n}\n";
    let filled = ai_runtime::fill_hole_in_source(hole_src, "body", "x + 1").unwrap();
    assert_eq!(filled.get("remaining_holes").unwrap().as_arr().unwrap().len(), 0);
    assert_eq!(filled.get("verification").unwrap().get("ok").unwrap().as_bool(), Some(true));
    assert!(filled.get("certificate_sha256").unwrap().as_str().unwrap().len() == 64);

    // 3. IR1 query engine (pure_fns, with_effect, match_arms, fold)
    let q_src = "enum E { A, B(int) }\nfn f(e: E) -> int { return match e { E::A => 1 + 2, E::B(x) => x } }\nfn g() { out f(E::A) }\n";
    let q_pure = ai_runtime::ir_query(q_src, "pure_fns", None).unwrap();
    assert_eq!(q_pure.get("pure_fns").unwrap().as_arr().unwrap().len(), 1);
    let q_io = ai_runtime::ir_query(q_src, "with_effect", Some("io")).unwrap();
    assert_eq!(q_io.get("functions").unwrap().as_arr().unwrap()[0].as_str(), Some("g"));
    let q_match = ai_runtime::ir_query(q_src, "match_arms", None).unwrap();
    assert_eq!(q_match.get("match_sites").unwrap().as_arr().unwrap().len(), 1);
    let q_fold = ai_runtime::ir_query(q_src, "fold", None).unwrap();
    assert!(q_fold.get("folded_nodes").unwrap().as_f64().unwrap() >= 1.0);

    // 4. Portable self-verifying @ALEPH-BUNDLE-1 + tamper rejection
    let b_src = "fn sq(x: int[1..5]) -> int post result >= 1 { x * x }\n";
    let bundle = ai_runtime::emit_portable_bundle(b_src).unwrap().stringify();
    assert!(ai_runtime::verify_portable_bundle(&bundle).unwrap().starts_with("BUNDLE_VALID"));
    let tampered = bundle.replace("x * x", "x + x");
    assert!(ai_runtime::verify_portable_bundle(&tampered).is_err());

    // 5. MCP now exposes 27 tools incl. aleph_hole_fill, aleph_json_repair, aleph_ir_query, aleph_bundle
    assert_eq!(mcp::tools_list_json().as_arr().unwrap().len(), 27);
    let (jr, jr_err) = mcp::dispatch_tool("aleph_json_repair", &Json::obj(vec![("raw", Json::s("{a: 1, b: [2, 3,]"))]));
    assert!(!jr_err && parse_json(&jr).unwrap().get("a").unwrap().as_f64() == Some(1.0), "jr={}", jr);
    let (hf, hf_err) = mcp::dispatch_tool(
        "aleph_hole_fill",
        &Json::obj(vec![("code", Json::s(hole_src)), ("hole", Json::s("body")), ("expr", Json::s("x + 1"))]),
    );
    assert!(!hf_err && hf.contains("\"ok\":true"), "hf={}", hf);
    let (bv, bv_err) = mcp::dispatch_tool("aleph_bundle", &Json::obj(vec![("bundle", Json::s(&bundle))]));
    assert!(!bv_err && bv.starts_with("BUNDLE_VALID"), "bv={}", bv);
}





