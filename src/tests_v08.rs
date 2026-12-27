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
