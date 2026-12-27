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
