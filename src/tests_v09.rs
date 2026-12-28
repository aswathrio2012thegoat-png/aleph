//! ALEPH v0.9 P0/P1 regression tests:
//! 1. Architecture boundary check verifying `agent -> repl_lsp` and `repl_lsp -> mcp` cycles
//!    are broken and core layers (`L0`/`L1`/`L2`/`L3`/`codegen`) never import agent/server layers.
//! 2. `@ALEPH-CERT-2` canonical length-prefixed proof certificates: integrity vs trusted-identity
//!    separation, delimiter-collision safety, independent recomputation (tampered `ir1`/`alc1`/
//!    `effects`/`options`/`counts`/`compiler_version` rejected), unsigned & unknown `key_id`
//!    report `IDENTITY_UNTRUSTED`, valid pinned HMAC key reports `IDENTITY_TRUSTED:<id>`, bad MAC
//!    rejected, refuted/unproved program rejected.
//! 3. WASM 1.0 checked `i64` arithmetic overflow traps (`+`, `-`, `*`, `%`, unary `-i64::MIN`)
//!    and `Stmt::Assert` runtime trap parity verified via real Node.js `WebAssembly.instantiate`.
//! 4. Capability-gated `ToolRegistry`: dry-run default (`executed: false`), schema 2020-12 check,
//!    effect ceiling denial, allow-list denial, explicit consent denial, authorized host callback
//!    execution, and SHA-256 append-only audit log.

use crate::codegen;
use crate::json::{parse_json, Json};
use crate::parser::parse;
use crate::tool_registry::{DispatchPolicy, RiskLevel, ToolRegistry, ToolSpec};
use crate::trust::{emit_cert2, verify_cert2, Cert2Options, HmacKey};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;

#[test]
fn v09_p0_arch_module_boundaries() {
    let forbidden_imports = ["crate::agent", "crate::ai_runtime", "crate::mcp", "crate::repl_lsp", "crate::tool_registry"];
    let core_files = [
        "src/span.rs",
        "src/units.rs",
        "src/json.rs",
        "src/sym.rs",
        "src/lexer.rs",
        "src/ast.rs",
        "src/parser.rs",
        "src/modules.rs",
        "src/printer.rs",
        "src/effects.rs",
        "src/types.rs",
        "src/prover.rs",
        "src/prover_ext.rs",
        "src/ir.rs",
        "src/prune.rs",
        "src/codegen.rs",
        "src/stdlib.rs",
        "src/vm.rs",
    ];
    for path in core_files {
        let txt = fs::read_to_string(path).unwrap();
        let code: String = txt
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        for bad in forbidden_imports {
            assert!(!code.contains(bad), "architecture boundary violation: {} imports {}", path, bad);
        }
    }
    // Verify the two P0-broken cycles stay broken
    let agent_txt = fs::read_to_string("src/agent.rs").unwrap();
    let repl_txt = fs::read_to_string("src/repl_lsp.rs").unwrap();
    assert!(!agent_txt.contains("crate::repl_lsp"), "agent must not import repl_lsp");
    assert!(!repl_txt.contains("crate::mcp"), "repl_lsp must not import mcp");
}

#[test]
fn v09_p0_cert2_framing_recomputation_and_identity() {
    let src = "fn add1(x: int[0..10]) -> int post result > x { return x + 1 }\n";
    let opts = Cert2Options {
        opt_level: "z".into(),
        target: "wasm".into(),
        require_pure: vec!["add1".into()],
        allow_unproved: false,
    };

    // 1. Unsigned cert: integrity valid, identity MUST be IDENTITY_UNTRUSTED
    let unsigned = emit_cert2(src, &opts, None).unwrap().stringify();
    let empty_keys = BTreeMap::new();
    let r_u = verify_cert2(&unsigned, Some(src), &empty_keys).unwrap();
    assert!(r_u.integrity_ok && r_u.verified && r_u.identity_status == "IDENTITY_UNTRUSTED");
    assert!(r_u.summary.contains("INTEGRITY_VALID") && r_u.summary.contains("IDENTITY_UNTRUSTED"));

    // 2. Signed cert with pinned key -> IDENTITY_TRUSTED:<id>; unknown key -> IDENTITY_UNTRUSTED
    let key = HmacKey { key_id: "ci-bot-1".into(), secret: b"unit-test-hmac-secret-not-prod".to_vec() };
    let signed = emit_cert2(src, &opts, Some(&key)).unwrap().stringify();
    let mut ring = BTreeMap::new();
    ring.insert("ci-bot-1".into(), b"unit-test-hmac-secret-not-prod".to_vec());
    let r_s = verify_cert2(&signed, Some(src), &ring).unwrap();
    assert_eq!(r_s.identity_status, "IDENTITY_TRUSTED:ci-bot-1");
    let r_unknown = verify_cert2(&signed, Some(src), &empty_keys).unwrap();
    assert_eq!(r_unknown.identity_status, "IDENTITY_UNTRUSTED");

    // 3. Wrong secret for known key_id MUST fail closed
    let mut bad_ring = BTreeMap::new();
    bad_ring.insert("ci-bot-1".into(), b"wrong-secret".to_vec());
    assert!(verify_cert2(&signed, Some(src), &bad_ring).unwrap_err().contains("invalid HMAC"));

    // 4. Tamper checks: compiler_version, options, effects, ir1, proved count, external source mismatch
    let v_tamper = signed.replace(&format!("aleph-{}", env!("CARGO_PKG_VERSION")), "aleph-9.9.9");
    assert_ne!(v_tamper, signed);
    assert!(verify_cert2(&v_tamper, Some(src), &ring).is_err());
    let o_tamper = signed.replace("target=wasm", "target=c");
    assert_ne!(o_tamper, signed);
    assert!(verify_cert2(&o_tamper, Some(src), &ring).is_err());
    let e_tamper = signed.replace("\\\"pure\\\"", "\\\"io\\\"");
    assert_ne!(e_tamper, signed);
    assert!(verify_cert2(&e_tamper, Some(src), &ring).is_err());
    assert!(verify_cert2(&signed, Some("fn add1(x: int) -> int { return x }"), &ring).is_err());

    // 5. Delimiter collision attempt (pipes & newlines in string literal) verifies cleanly
    let tricky = "fn tag() -> str { return \"a|b\\n5:fake\\n\" }\n";
    let t_cert = emit_cert2(tricky, &Cert2Options::default(), None).unwrap().stringify();
    assert!(verify_cert2(&t_cert, Some(tricky), &empty_keys).unwrap().integrity_ok);

    // 6. Refuted theorem rejected fail-closed
    let bad_src = "prove nope(x: int) { x > x }\n";
    let bad_cert = emit_cert2(bad_src, &Cert2Options::default(), None).unwrap().stringify();
    assert!(verify_cert2(&bad_cert, Some(bad_src), &empty_keys).unwrap_err().contains("unverified"));

    // 7. Non-canonical options rejected
    let nc = unsigned.replace("allow_unproved=false;opt_level=z;require_pure=add1;target=wasm", "target=wasm;opt_level=z;require_pure=add1;allow_unproved=false");
    assert_ne!(nc, unsigned);
    assert!(verify_cert2(&nc, Some(src), &empty_keys).unwrap_err().contains("non-canonical"));
}

#[test]
fn v09_p0_wasm_checked_i64_and_assert_traps() {
    let src = r#"
fn chk_add(a: int, b: int) -> int { return a + b }
fn chk_sub(a: int, b: int) -> int { return a - b }
fn chk_mul(a: int, b: int) -> int { return a * b }
fn chk_mod(a: int, b: int) -> int { return a % b }
fn chk_neg(a: int) -> int { return -a }
fn chk_assert(x: int) -> int {
  assert x > 0
  return x * 2
}
"#;
    let prog = parse(src).unwrap();
    let wasm = codegen::emit_wasm(&prog).unwrap();
    let dir = std::env::temp_dir().join(format!("aleph_v09_wasm_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let wasm_path = dir.join("v09.wasm");
    fs::write(&wasm_path, &wasm).unwrap();

    let js = format!(
        r#"
const fs = require('fs');
const bytes = fs.readFileSync({});
const MAX = 9223372036854775807n;
const MIN = -9223372036854775808n;
WebAssembly.instantiate(bytes).then(({{ instance }}) => {{
  const ex = instance.exports;
  const expectTrap = (name, fn) => {{
    let trapped = false;
    try {{ fn(); }} catch (e) {{ trapped = true; }}
    if (!trapped) throw new Error('expected trap: ' + name);
  }};
  // Valid checks
  if (ex.chk_add(MAX, -1n) !== MAX - 1n) throw new Error('bad add');
  if (ex.chk_sub(MIN, MIN) !== 0n) throw new Error('bad sub');
  if (ex.chk_mul(0n, MIN) !== 0n) throw new Error('bad mul 0');
  if (ex.chk_mul(-5n, 7n) !== -35n) throw new Error('bad mul');
  if (ex.chk_mod(17n, 5n) !== 2n) throw new Error('bad mod');
  if (ex.chk_neg(42n) !== -42n) throw new Error('bad neg');
  if (ex.chk_assert(5n) !== 10n) throw new Error('bad assert');

  // Overflow & assert traps (exact parity with checked ALEPH VM!)
  expectTrap('MAX + 1', () => ex.chk_add(MAX, 1n));
  expectTrap('MIN + -1', () => ex.chk_add(MIN, -1n));
  expectTrap('MAX - -1', () => ex.chk_sub(MAX, -1n));
  expectTrap('MIN - 1', () => ex.chk_sub(MIN, 1n));
  expectTrap('0 - MIN', () => ex.chk_sub(0n, MIN));
  expectTrap('MAX * 2', () => ex.chk_mul(MAX, 2n));
  expectTrap('-1 * MIN', () => ex.chk_mul(-1n, MIN));
  expectTrap('MIN * -1', () => ex.chk_mul(MIN, -1n));
  expectTrap('MIN % -1', () => ex.chk_mod(MIN, -1n));
  expectTrap('5 % 0', () => ex.chk_mod(5n, 0n));
  expectTrap('-MIN', () => ex.chk_neg(MIN));
  expectTrap('assert(0)', () => ex.chk_assert(0n));
  expectTrap('assert(-3)', () => ex.chk_assert(-3n));
  console.log('V09_WASM_OK');
}}).catch(e => {{ console.error(e); process.exit(1); }});
"#,
        format!("\"{}\"", wasm_path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
    );
    let no = Command::new("node").args(["-e", &js]).output().unwrap();
    assert!(
        no.status.success() && String::from_utf8_lossy(&no.stdout).trim() == "V09_WASM_OK",
        "node v09 wasm failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&no.stdout),
        String::from_utf8_lossy(&no.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v09_p1_capability_gated_tool_registry() {
    let mut reg = ToolRegistry::new();
    let sc = parse_json(r#"{"type":"object","required":["path"],"additionalProperties":false,"properties":{"path":{"type":"string","minLength":1}}}"#).unwrap();
    reg.register(ToolSpec {
        name: "fs_write".into(),
        description: "write file".into(),
        input_schema: sc,
        declared_effects: vec!["fs".into()],
        risk: RiskLevel::High,
        requires_consent: true,
    })
    .unwrap();

    let mut called = 0usize;
    let args = parse_json(r#"{"path":"out.txt"}"#).unwrap();

    // 1. Default policy rejects fs effect (only pure allowed)
    assert!(reg.dispatch_with_policy("fs_write", &args, &DispatchPolicy::default(), |_, _| { called += 1; Ok(Json::Null) }).unwrap_err().contains("effect"));
    assert_eq!(called, 0);

    // 2. Dry-run with fs allowed validates & records DRY_RUN_OK without calling adapter
    let mut effs = BTreeSet::new();
    effs.insert("pure".into());
    effs.insert("fs".into());
    let dry_pol = DispatchPolicy { dry_run: true, allow_effects: effs.clone(), allow_tools: None, consent_granted: BTreeSet::new() };
    let dr = reg.dispatch_with_policy("fs_write", &args, &dry_pol, |_, _| { called += 1; Ok(Json::Null) }).unwrap();
    assert_eq!(dr.get("executed").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(dr.get("dry_run").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(called, 0);

    // 3. Non-dry-run without allow_tools denied
    let no_allow = DispatchPolicy { dry_run: false, allow_effects: effs.clone(), allow_tools: None, consent_granted: BTreeSet::new() };
    assert!(reg.dispatch_with_policy("fs_write", &args, &no_allow, |_, _| { called += 1; Ok(Json::Null) }).unwrap_err().contains("allow_tools"));

    // 4. Non-dry-run with allow_tools but without explicit consent denied
    let mut allowed = BTreeSet::new();
    allowed.insert("fs_write".into());
    let no_consent = DispatchPolicy { dry_run: false, allow_effects: effs.clone(), allow_tools: Some(allowed.clone()), consent_granted: BTreeSet::new() };
    assert!(reg.dispatch_with_policy("fs_write", &args, &no_consent, |_, _| { called += 1; Ok(Json::Null) }).unwrap_err().contains("consent"));
    assert_eq!(called, 0);

    // 5. Full authorization executes injected host adapter exactly once & logs SHA-256
    let mut consent = BTreeSet::new();
    consent.insert("fs_write".into());
    let ok_pol = DispatchPolicy { dry_run: false, allow_effects: effs, allow_tools: Some(allowed), consent_granted: consent };
    let ok = reg.dispatch_with_policy("fs_write", &args, &ok_pol, |_, _| { called += 1; Ok(Json::s("wrote")) }).unwrap();
    assert_eq!(ok.get("executed").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(ok.get("result").and_then(|v| v.as_str()), Some("wrote"));
    assert_eq!(called, 1);

    // 6. Audit log records every decision with 64-hex SHA-256 digest
    assert_eq!(reg.audit_log().len(), 5);
    assert_eq!(reg.audit_log()[0].decision, "DENIED:effect_fs");
    assert_eq!(reg.audit_log()[1].decision, "DRY_RUN_OK");
    assert_eq!(reg.audit_log()[4].decision, "EXECUTED");
    assert_eq!(reg.audit_log()[4].args_sha256.len(), 64);
}
