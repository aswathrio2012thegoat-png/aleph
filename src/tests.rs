use crate::domains::{mesh3d, video, web, game};
use crate::parser::parse;
use crate::printer::{format_program, pack_ai, unpack_ai};
use crate::prover::ProofStatus;
use crate::prune::distill_program;
use crate::types::verify_program;
use crate::vm::{run_program, Value};

#[test]
fn test_unit_mismatch_rejected() {
    let src = "fn bad() -> float { 10m + 5s }";
    let p = parse(src).unwrap();
    let r = verify_program(&p);
    assert!(r.has_errors(), "adding meters to seconds must be rejected");
    assert!(r.diagnostics.iter().any(|d| d.code == "E205"));
}

#[test]
fn test_unit_valid_velocity_distance() {
    let src = "fn dist(v: float m/s, t: float s) -> float m { v * t }";
    let p = parse(src).unwrap();
    let r = verify_program(&p);
    assert!(!r.has_errors(), "m/s * s == m should verify: {:?}", r.diagnostics);
}

#[test]
fn test_counterexample_refutes_false_theorem() {
    let src = "prove bad_thm(x: float[-5..5]) { x * x > 0 }";
    let p = parse(src).unwrap();
    let r = verify_program(&p);
    assert_eq!(r.refuted_count(), 1);
    let rec = &r.proofs[0];
    assert_eq!(rec.status, ProofStatus::Refuted);
    assert!(rec.detail.contains("counterexample"), "detail: {}", rec.detail);
}

#[test]
fn test_div_by_zero_caught_and_refinement_proves_safe() {
    let bad = parse("fn f(x: float) -> float { 10 / x }").unwrap();
    let rb = verify_program(&bad);
    assert!(rb.refuted_count() > 0 || rb.unproved_count() > 0);

    let good = parse("fn f(x: float { x != 0 }) -> float { 10 / x }").unwrap();
    let rg = verify_program(&good);
    assert_eq!(rg.refuted_count(), 0);
    assert_eq!(rg.unproved_count(), 0);
    assert!(rg.proved_count() >= 1);
}

#[test]
fn test_affine_linearity_catches_double_use() {
    let src = "type Buf = int\nfn bad(b: own Buf) { consume(b); consume(b) }";
    let p = parse(src).unwrap();
    let r = verify_program(&p);
    assert!(r.diagnostics.iter().any(|d| d.code == "E204"));
}

#[test]
fn test_hyper_math_proof_suite() {
    let src = include_str!("../examples/proofs.al");
    let p = parse(src).unwrap();
    let r = verify_program(&p);
    assert_eq!(r.refuted_count(), 0);
    assert_eq!(r.unproved_count(), 0);
    assert_eq!(r.diagnostics.len(), 0);
    assert!(r.proved_count() >= 15);
}

#[test]
fn test_distill_preserves_semantics_and_cuts_code() {
    let src = include_str!("../examples/bloated.al");
    let p = parse(src).unwrap();
    let d = distill_program(&p, src);
    assert!(d.line_savings_pct() >= 75.0, "lines saved: {}", d.line_savings_pct());
    assert!(d.token_savings_pct() >= 75.0, "tokens saved: {}", d.token_savings_pct());
    assert_eq!(format_program(&d.distilled).trim(), "pub fn compute(x: int[1..100]) -> int {\n  x + x + 1\n}");
    // Verify VM output matches before & after distillation!
    let orig_run = format!("{}\nfn main() {{ out compute(17) }}", src);
    let dist_run = format!("{}\nfn main() {{ out compute(17) }}", format_program(&d.distilled));
    let o1 = run_program(&parse(&orig_run).unwrap()).unwrap().outputs;
    let o2 = run_program(&parse(&dist_run).unwrap()).unwrap().outputs;
    assert_eq!(o1, vec!["35"]);
    assert_eq!(o1, o2);
}

#[test]
fn test_ai_codec_lossless_roundtrip_all_examples() {
    for src in [
        include_str!("../examples/proofs.al"),
        include_str!("../examples/app.al"),
        include_str!("../examples/game.al"),
        include_str!("../examples/model3d.al"),
        include_str!("../examples/video.al"),
    ] {
        let p = parse(src).unwrap();
        let canonical = format_program(&p);
        let packed = pack_ai(&p);
        assert!(packed.len() < canonical.len(), "packed should be smaller than canonical");
        let unpacked = unpack_ai(&packed).expect("unpack must succeed");
        assert_eq!(format_program(&unpacked), canonical, "roundtrip mismatch");
    }
}

#[test]
fn test_vm_loops_lists_and_recursion() {
    let src = r#"
      fn sum_to(n: int[0..100]) -> int {
        mut acc = 0
        for i in 1..n {
          acc = acc + i
        }
        acc
      }
      fn main() {
        let xs = [10, 20, 30]
        out xs[1] + sum_to(11)
      }
    "#;
    let p = parse(src).unwrap();
    let res = run_program(&p).unwrap();
    assert_eq!(res.outputs, vec!["75"]);
    assert!(matches!(res.value, Value::Void));
}

#[test]
fn test_all_domain_emitters_valid() {
    let app_p = parse(include_str!("../examples/app.al")).unwrap();
    let app_r = verify_program(&app_p);
    assert!(!app_r.has_errors());
    if let crate::ast::Item::Domain(d) = &app_p.items[0] {
        let html = web::build_web_html(d, &app_r);
        assert!(html.contains("Pulse Budget") && html.contains("PROVED"));
    }

    let game_p = parse(include_str!("../examples/game.al")).unwrap();
    let game_r = verify_program(&game_p);
    if let crate::ast::Item::Domain(d) = &game_p.items[0] {
        let html = game::build_game_html(d, &game_r);
        assert!(html.contains("Orb Runner") && html.contains("<canvas"));
    }

    let mesh_p = parse(include_str!("../examples/model3d.al")).unwrap();
    if let crate::ast::Item::Domain(d) = &mesh_p.items[0] {
        let m = mesh3d::build_mesh(d);
        assert!(m.triangles.len() > 1000);
        assert!(m.vertices.len() < m.triangles.len() * 3, "vertex dedup should share vertices");
        let mr = m.inspect();
        assert!(mr.watertight, "AeroCore mesh must be watertight: {}", mr.summary_line());
        assert_eq!(mr.non_manifold_edges, 0);
        let stl = m.to_stl_binary();
        assert_eq!(stl.len(), 84 + m.triangles.len() * 50);
    }

    let gf_p = parse(include_str!("../examples/sculta_gridfinity.al")).unwrap();
    if let crate::ast::Item::Domain(d) = &gf_p.items[0] {
        let m = mesh3d::build_mesh(d);
        let mr = m.inspect();
        assert!(mr.watertight, "Gridfinity bin must be watertight: {}", mr.summary_line());
        assert!(mr.bed_fit, "Gridfinity bin must fit 256x256 bed");
        assert!((mr.size_x - 83.5).abs() < 4.5, "Gridfinity width ~83.5mm, got {}", mr.size_x);
        let threemf = crate::domains::cad_export::export_3mf(&m);
        assert!(threemf.starts_with(b"PK\x03\x04"), "3MF must be valid ZIP");
        let step = crate::domains::cad_export::export_step_faceted(&m);
        assert!(step.starts_with("ISO-10303-21;") && step.contains("FACETED_BREP"));
        let svg = crate::domains::cad_export::export_blueprint_svg(&m, &mr);
        assert!(svg.starts_with("<svg") && svg.contains("WT=ok"));
    }

    let gear_p = parse(include_str!("../examples/sculta_gear.al")).unwrap();
    if let crate::ast::Item::Domain(d) = &gear_p.items[0] {
        let m = mesh3d::build_mesh(d);
        assert!(m.inspect().watertight);
    }

    let vid_p = parse(include_str!("../examples/video.al")).unwrap();
    if let crate::ast::Item::Domain(d) = &vid_p.items[0] {
        let spec = video::parse_video(d);
        let gif = video::render_gif(&spec);
        assert!(gif.starts_with(b"GIF89a") && gif.ends_with(&[0x3B]));
        let wav = video::render_wav(&spec);
        assert!(wav.starts_with(b"RIFF") && &wav[8..12] == b"WAVE");
    }
}

#[test]
fn test_sculta_pipe_general_expr() {
    let src = "fn main() { out (-16 | abs | sqrt | clamp(0, 10)) }";
    let p = parse(src).unwrap();
    let res = run_program(&p).unwrap();
    assert_eq!(res.outputs, vec!["4"]);
}

#[test]
fn test_v03_regressions_all_fixed() {
    // 1. Inclusive range `..=`
    let p = parse("fn main() { mut s = 0; for i in 1..=5 { s += i }; out s }").unwrap();
    assert_eq!(run_program(&p).unwrap().outputs, vec!["15"]);

    // 2. Unit after and before inline refinement
    for sig in [
        "fn ke(m: float { m >= 0.0 } kg, v: float mps) -> float { 0.5 * m * v * v }",
        "fn ke(m: float kg { m >= 0.0 }, v: float mps) -> float { 0.5 * m * v * v }",
    ] {
        let src = format!("{}\nfn main() {{ out ke(10.0, 20.0) }}", sig);
        let p = parse(&src).unwrap();
        assert!(!verify_program(&p).has_errors());
        assert_eq!(run_program(&p).unwrap().outputs, vec!["2000"]);
    }

    // 3. Compound assignment operators
    let p = parse("fn main() { mut s = 0; s += 10; s -= 3; s *= 2; s /= 7; out s }").unwrap();
    assert_eq!(run_program(&p).unwrap().outputs, vec!["2"]);

    // 4. Unbounded velocity kinetic energy postcondition (no bogus result=-5 witness!)
    let p = parse("fn ke(m: float { m >= 0 }, v: float) -> float post result >= 0 { 0.5 * m * v * v }").unwrap();
    let r = verify_program(&p);
    assert_eq!(r.refuted_count(), 0, "got false refutation: {:?}", r.proofs);
    assert!(r.proved_count() >= 1, "expected post result>=0 to be proved: {:?}", r.proofs);

    // 5. Path-sensitive & runtime short-circuit && / ||
    let p = parse("fn safe(b: float) -> bool { b != 0 && (10 / b > 0) }\nfn main() { out safe(0); out safe(2) }").unwrap();
    let r = verify_program(&p);
    assert_eq!(r.refuted_count(), 0, "&& must assume lhs in rhs: {:?}", r.proofs);
    assert_eq!(run_program(&p).unwrap().outputs, vec!["false", "true"]);

    // 6. Variadic min/max with extremum at last argument
    let p = parse("fn main() { out min(5, 8, 2); out max(1, 3, 9) }").unwrap();
    assert_eq!(run_program(&p).unwrap().outputs, vec!["2", "9"]);

    // 7. Distiller never drops a mut declaration targeted by a subsequent assignment
    let src = "pub fn f(x: int) -> int { mut y = 10; y = x + 1; y }";
    let d = distill_program(&parse(src).unwrap(), src);
    let dist_src = format!("{}\nfn main() {{ out f(41) }}", format_program(&d.distilled));
    assert_eq!(run_program(&parse(&dist_src).unwrap()).unwrap().outputs, vec!["42"]);

    // 8. AI codec preserves `..=` round-trip
    let inc = "fn main() { mut s = 0; for i in 1..=10 { s = s + i }; out s }";
    let p = parse(inc).unwrap();
    assert_eq!(format_program(&unpack_ai(&pack_ai(&p)).unwrap()), format_program(&p));

    // 9. Path-sensitive if-expr invariant preservation (`flash_lite` 3000-tok ledger pattern)
    let led = r#"app "L" { state bal: float[0..1000] = 500; inv bal >= 0; action spend(x: float[0..2000]) { bal = if x <= bal { bal - x } else { 0 } } }"#;
    let lr = verify_program(&parse(led).unwrap());
    assert_eq!(lr.refuted_count(), 0, "if-expr invariant refuted: {:?}", lr.proofs);
}
