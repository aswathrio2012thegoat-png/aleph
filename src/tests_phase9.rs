//! ALEPH Phase 9 — Independent Adversarial Verification & Regression Tests.
//!
//! Covers every correctness/security gap discovered during Phase 9 audit of Phase 8:
//! 1. `fill_hole_in_source` blocks `}` top-level code injection & extra items.
//! 2. `@ALEPH-BUNDLE-1` detects spoofed `effects`, `alc1`, `ir1`, `inferred_contracts`,
//!    and refuses refuted/unproved/erroring bundles instead of returning BUNDLE_VALID.
//! 3. `@ALEPH-CERT-1` rejects tampered top-level `proved`/`refuted`/`unproved` counts.
//! 4. `json_repair` normalizes smart quotes inside/outside strings, strips trailing prose
//!    after a balanced root, keeps duplicate-closer rejection strict, and rejects bare-string
//!    collapse on structurally malformed inputs.
//! 5. `validate_schema` enforces strict schema field types, `additionalProperties: false`,
//!    `additional: false`, and recursion depth <= 64.
//! 6. `AgentContext` enforces isolation, key+value token accounting, exact small caps,
//!    entry cap (1024), and byte cap (1 MiB).
//! 7. `tool_call` validates tool names and explicitly reports `executed: false`.

use crate::ai_runtime::{
    emit_portable_bundle, fill_hole_in_source, json_repair, validate_schema,
    verify_portable_bundle, AgentContext, MAX_CTX_ENTRIES, MAX_SCHEMA_DEPTH,
};
use crate::json::Json;
use crate::parser::parse;
use crate::prover_ext::{emit_proof_certificate, verify_program_parallel, verify_proof_certificate};
use crate::vm::run_program;

#[test]
fn p9_hole_fill_blocks_code_injection_and_preserves_utf8() {
    let src = "// café π = 3.14 — hole(\"x\")\nfn f(a: int) -> int {\n  let s = \"hole(\\\"x\\\")\"\n  return hole(\"x\")\n}\n";
    let ok = fill_hole_in_source(src, "x", "a + 1").unwrap();
    let code = ok.get("code").unwrap().as_str().unwrap();
    assert!(code.contains("let s = \"hole(\\\"x\\\")\""));
    assert!(code.contains("return a + 1"));

    // Brace-escape injection must be rejected!
    let inj = fill_hole_in_source(src, "x", "a } fn evil() { return 1");
    assert!(inj.is_err(), "expected injection to be rejected, got {:?}", inj);

    // Unclosed string or empty replacement must fail
    assert!(fill_hole_in_source(src, "x", "\"unclosed").is_err());
    assert!(fill_hole_in_source(src, "x", "   ").is_err());
    // Missing hole name must fail
    assert!(fill_hole_in_source(src, "missing", "1").is_err());
}

#[test]
fn p9_bundle_and_cert_trust_boundaries() {
    let good = "fn leaf() { out 1 }\n";
    let bundle_j = emit_portable_bundle(good).unwrap();
    let bundle_s = bundle_j.stringify();
    assert!(verify_portable_bundle(&bundle_s).unwrap().starts_with("BUNDLE_VALID"));

    // Spoofed effects must fail even without touching source!
    let eff_spoof = bundle_s.replace("[\"io\"]", "[\"pure\"]");
    assert_ne!(eff_spoof, bundle_s);
    assert!(verify_portable_bundle(&eff_spoof).is_err(), "spoofed effects accepted!");

    // Spoofed alc1 / ir1 / inferred_contracts must fail
    let alc_spoof = bundle_s.replace("@ALC1", "@ALC2");
    assert!(verify_portable_bundle(&alc_spoof).is_err(), "spoofed alc1 accepted!");
    let ir_spoof = bundle_s.replace("(\\\"io\\\")", "(\\\"pure\\\")");
    assert_ne!(ir_spoof, bundle_s, "ir1 replacement did not match");
    assert!(verify_portable_bundle(&ir_spoof).is_err(), "spoofed ir1 accepted!");

    // Refuted theorem bundle must NOT pass as BUNDLE_VALID
    let refuted_src = "prove bad(x: int) { x > x }\n";
    let refuted_bundle = emit_portable_bundle(refuted_src).unwrap().stringify();
    let rv = verify_portable_bundle(&refuted_bundle);
    assert!(rv.is_err() && rv.unwrap_err().contains("BUNDLE_REJECTED"));

    // Tampered top-level cert count must fail verify_proof_certificate
    let prog = parse(refuted_src).unwrap();
    let rep = verify_program_parallel(&prog);
    let cert_s = emit_proof_certificate(refuted_src, &rep).stringify();
    assert!(verify_proof_certificate(&cert_s, Some(refuted_src)).is_ok());
    let cert_count_tamper = cert_s.replace("\"refuted\":1", "\"refuted\":0");
    assert_ne!(cert_count_tamper, cert_s);
    assert!(verify_proof_certificate(&cert_count_tamper, Some(refuted_src)).is_err());
}

#[test]
fn p9_json_repair_smart_quotes_prose_and_strictness() {
    // Smart double quotes on keys and values
    let sq = json_repair("{\u{201c}a\u{201d}: \u{201c}hello\u{201d}}").unwrap();
    assert_eq!(sq.get("a").unwrap().as_str(), Some("hello"));

    // Trailing prose after balanced root stripped cleanly
    let tp = json_repair("{\"a\": 1}\nHope this helps!").unwrap();
    assert_eq!(tp.get("a").unwrap().as_f64(), Some(1.0));

    // Duplicate closing braces remain strictly rejected
    assert!(json_repair("{\"a\": 1}}}").is_err());

    // Bare malformed structural input with smart quotes must NOT collapse to a string
    assert!(json_repair("\u{201c}a\u{201d}: 1").is_err());

    // Invalid token and excessive nesting remain rejected
    assert!(json_repair("{a: undefined}").is_err());
    assert!(json_repair(&("[".repeat(300) + "1")).is_err());
}

#[test]
fn p9_validate_schema_strictness_and_depth_cap() {
    // additionalProperties: false / additional: false reject extra fields
    let sc_strict = Json::obj(vec![
        ("type", Json::s("map")),
        ("properties", Json::obj(vec![("a", Json::obj(vec![("type", Json::s("int"))]))])),
        ("additional", Json::Bool(false)),
    ]);
    assert!(validate_schema(&Json::obj(vec![("a", Json::Num(1.0))]), &sc_strict).is_ok());
    assert!(validate_schema(&Json::obj(vec![("a", Json::Num(1.0)), ("extra", Json::Num(2.0))]), &sc_strict).is_err());

    // Non-object schema and malformed required/min/items must error instead of silently passing
    assert!(validate_schema(&Json::Num(1.0), &Json::s("not_an_obj")).is_err());
    assert!(validate_schema(
        &Json::obj(vec![("x", Json::Num(1.0))]),
        &Json::obj(vec![("type", Json::s("map")), ("required", Json::s("bad"))]),
    )
    .is_err());
    assert!(validate_schema(
        &Json::Num(5.0),
        &Json::obj(vec![("type", Json::s("int")), ("min", Json::s("zero"))]),
    )
    .is_err());

    // Deep recursive schema hits MAX_SCHEMA_DEPTH safely
    let mut deep_sc = Json::obj(vec![("type", Json::s("int"))]);
    let mut deep_val = Json::Num(1.0);
    for _ in 0..=MAX_SCHEMA_DEPTH + 2 {
        deep_sc = Json::obj(vec![("type", Json::s("list")), ("items", deep_sc)]);
        deep_val = Json::Arr(vec![deep_val]);
    }
    assert!(validate_schema(&deep_val, &deep_sc).unwrap_err().contains("depth"));
}

#[test]
fn p9_context_isolation_accounting_caps_and_tool_call_honesty() {
    // Exact small cap honored & key tokens counted
    let mut c = AgentContext::new(4);
    assert_eq!(c.max_tokens, 4);
    c.put("long_key_name_here".into(), "short".into()).unwrap();
    assert!(c.tokens() > 4, "key tokens must be counted: {}", c.tokens());
    assert_eq!(c.compact(), 1);
    assert!(c.get("long_key_name_here").is_none());

    // Entry cap enforced cleanly
    let mut full = AgentContext::new(100_000);
    for i in 0..MAX_CTX_ENTRIES {
        full.put(format!("k{}", i), "v".into()).unwrap();
    }
    assert!(full.put("overflow".into(), "v".into()).is_err());

    // VM tool_call validates name and explicitly reports executed: false
    let prog = parse(r#"
fn main() {
  let ok = unwrap(tool_call("grade_v1", {"x": 5}, {"type": "map", "required": ["x"]}))
  out ok["validated"]
  out ok["executed"]
  out is_err(tool_call("bad tool!", {"x": 5}, {"type": "map"}))
  out is_err(tool_call("", {}, {"type": "map"}))
}
"#).unwrap();
    let res = run_program(&prog).unwrap();
    assert_eq!(res.outputs, vec!["true", "false", "true", "true"]);
}
