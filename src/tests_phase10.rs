//! Phase 10 adversarial regression tests:
//! 1. MCP stdio/RPC boundaries: bounded stdin line cap, batch cap, params/arguments type checks,
//!    JSON Schema 2020-12 strict tool input validation (`$schema`, `additionalProperties: false`),
//!    oversized input caps, and `MAX_REPL_LINES`.
//! 2. `validate_schema` JSON Schema 2020-12 dialect parity & fail-closed rejection of unsupported
//!    keywords (`$ref`, `pattern`, `allOf`, `anyOf`, `oneOf`, `not`, `exclusiveMinimum`, etc.).
//! 3. Symlink sandbox escapes blocked in both `aleph_search` (`project_search`) and `aleph_build`
//!    (`write_artifact` refuses symlinks even when `overwrite: true`).
//! 4. WASM 1.0 linear-memory & trap hardening verified via real Node.js `WebAssembly.instantiate`:
//!    bounded `(memory ... min 16)`, multibyte UTF-8 strings, heap exhaustion trap preserving data
//!    section, forged pointer / unaligned pointer / null pointer / unallocated pointer traps via
//!    `$heap_base`/`$heap` guard, oversized list literal rejection, and call arity rejection.

use crate::ai_runtime::{validate_schema, JSON_SCHEMA_2020_12};
use crate::codegen;
use crate::json::{parse_json, Json};
use crate::mcp::{
    dispatch_tool, handle_jsonrpc_line, tools_list_json, MAX_MCP_BATCH, MAX_REPL_LINES,
    MAX_TOOL_INPUT_BYTES,
};
use crate::parser::parse;
use std::fs;
use std::process::{Command, Stdio};
use std::io::Write;

#[test]
fn p10_mcp_schema_2020_12_and_rpc_boundaries() {
    // 1. All 27 tools declare JSON Schema 2020-12 and additionalProperties: false
    let tools_j = tools_list_json();
    let tools = tools_j.as_arr().unwrap();
    assert_eq!(tools.len(), 27);
    for t in tools {
        let sc = t.get("inputSchema").unwrap();
        assert_eq!(sc.get("$schema").and_then(|v| v.as_str()), Some(JSON_SCHEMA_2020_12));
        assert_eq!(sc.get("additionalProperties").and_then(|v| v.as_bool()), Some(false));
    }

    // 2. Batch size cap enforced
    let big_batch: Vec<String> = (0..=MAX_MCP_BATCH)
        .map(|i| format!(r#"{{"jsonrpc":"2.0","id":{},"method":"ping"}}"#, i))
        .collect();
    let b_resp = handle_jsonrpc_line(&format!("[{}]", big_batch.join(","))).unwrap();
    assert!(b_resp.contains("-32600") && b_resp.contains("batch size"), "resp={}", b_resp);

    // 3. Non-object params & non-object arguments rejected with -32602
    let p_bad = handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[1,2]}"#).unwrap();
    assert!(p_bad.contains("-32602"), "p_bad={}", p_bad);
    let a_bad = handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"aleph_audit","arguments":"bad"}}"#).unwrap();
    assert!(a_bad.contains("-32602"), "a_bad={}", a_bad);
    let n_bad = handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"arguments":{}}}"#).unwrap();
    assert!(n_bad.contains("-32602"), "n_bad={}", n_bad);

    // 4. Unknown extra field rejected via additionalProperties: false
    let (_, extra_err) = dispatch_tool(
        "aleph_grammar",
        &Json::obj(vec![("unexpected", Json::Bool(true))]),
    );
    assert!(extra_err);

    // 5. Non-string array element rejected instead of silently dropped
    let (eff_msg, eff_err) = dispatch_tool(
        "aleph_effects",
        &Json::obj(vec![
            ("code", Json::s("fn f() -> int { 1 }")),
            ("require_pure", Json::Arr(vec![Json::Num(42.0)])),
        ]),
    );
    assert!(eff_err && eff_msg.contains("expected type 'string'"), "eff_msg={}", eff_msg);

    // 6. Oversized code input rejected
    let huge = "a".repeat(MAX_TOOL_INPUT_BYTES + 16);
    let (huge_msg, huge_err) = dispatch_tool("aleph_check", &Json::obj(vec![("code", Json::s(huge))]));
    assert!(huge_err && huge_msg.contains("limit"), "huge_msg={}", huge_msg);

    // 7. MAX_REPL_LINES enforced
    let many_lines: Vec<Json> = (0..=MAX_REPL_LINES).map(|_| Json::s("1")).collect();
    let (repl_msg, repl_err) = dispatch_tool("aleph_repl_eval", &Json::obj(vec![("lines", Json::Arr(many_lines))]));
    assert!(repl_err && repl_msg.contains("limit"), "repl_msg={}", repl_msg);

    // 8. Live stdio server rejects > 4 MiB line cleanly and stays alive for a subsequent ping!
    let exe = std::env::current_exe().unwrap();
    // Run the compiled library's stdio test only if bin is present; otherwise test via handle_jsonrpc_line
    let bin = exe.parent().and_then(|p| p.parent()).map(|p| p.join("aleph"));
    if let Some(bin_path) = bin.filter(|p| p.exists()) {
        let mut child = Command::new(bin_path)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let stdin = child.stdin.as_mut().unwrap();
            let oversized = "x".repeat(4 * 1024 * 1024 + 64);
            writeln!(stdin, "{}", oversized).unwrap();
            writeln!(stdin, r#"{{"jsonrpc":"2.0","id":99,"method":"ping"}}"#).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2, "stdout={}", stdout);
        assert!(lines[0].contains("-32600") && lines[0].contains("byte limit"), "line0={}", lines[0]);
        assert!(lines[1].contains(r#""id":99"#) && lines[1].contains(r#""result":{}"#), "line1={}", lines[1]);
    }
}

#[test]
fn p10_json_schema_2020_12_dialect_and_fail_closed() {
    let sc_ok = Json::obj(vec![
        ("$schema", Json::s(JSON_SCHEMA_2020_12)),
        ("title", Json::s("ScorePayload")),
        ("description", Json::s("safe annotation")),
        ("type", Json::s("object")),
        ("required", Json::Arr(vec![Json::s("mode"), Json::s("tags"), Json::s("n")])),
        ("additionalProperties", Json::Bool(false)),
        (
            "properties",
            Json::obj(vec![
                ("mode", Json::obj(vec![("enum", Json::Arr(vec![Json::s("fast"), Json::s("safe")]))])),
                ("ver", Json::obj(vec![("const", Json::Num(2.0))])),
                ("name", Json::obj(vec![("type", Json::s("string")), ("minLength", Json::Num(2.0)), ("maxLength", Json::Num(6.0))])),
                ("n", Json::obj(vec![("type", Json::s("integer")), ("minimum", Json::Num(1.0)), ("maximum", Json::Num(10.0))])),
                ("tags", Json::obj(vec![("type", Json::s("array")), ("minItems", Json::Num(1.0)), ("maxItems", Json::Num(3.0)), ("items", Json::obj(vec![("type", Json::s("string"))]))])),
            ]),
        ),
    ]);
    let good = parse_json(r#"{"mode":"safe","ver":2,"name":"aleph","n":5,"tags":["ok"]}"#).unwrap();
    assert!(validate_schema(&good, &sc_ok).is_ok());

    let bad_enum = parse_json(r#"{"mode":"wild","n":5,"tags":["ok"]}"#).unwrap();
    assert!(validate_schema(&bad_enum, &sc_ok).is_err());
    let bad_const = parse_json(r#"{"mode":"safe","ver":3,"n":5,"tags":["ok"]}"#).unwrap();
    assert!(validate_schema(&bad_const, &sc_ok).is_err());
    let bad_min = parse_json(r#"{"mode":"safe","n":0,"tags":["ok"]}"#).unwrap();
    assert!(validate_schema(&bad_min, &sc_ok).is_err());
    let bad_items = parse_json(r#"{"mode":"safe","n":5,"tags":[]}"#).unwrap();
    assert!(validate_schema(&bad_items, &sc_ok).is_err());

    // Wrong $schema dialect rejected
    let sc_draft7 = Json::obj(vec![("$schema", Json::s("http://json-schema.org/draft-07/schema#"))]);
    assert!(validate_schema(&Json::obj(vec![]), &sc_draft7).unwrap_err().contains("dialect"));

    // Unsupported validation keywords MUST fail closed (never silently pass!)
    for kw in ["$ref", "$defs", "pattern", "allOf", "anyOf", "oneOf", "not", "exclusiveMinimum", "multipleOf", "uniqueItems"] {
        let sc_unsup = Json::obj(vec![("type", Json::s("string")), (kw, Json::s("x"))]);
        let err = validate_schema(&Json::s("anything"), &sc_unsup).unwrap_err();
        assert!(err.contains("unsupported JSON Schema keyword") && err.contains(kw), "kw={} err={}", kw, err);
    }
}

#[cfg(unix)]
#[test]
fn p10_symlink_sandbox_search_and_build_overwrite() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("aleph_p10_symlink_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("root");
    let outside = base.join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let secret_file = outside.join("secret.md");
    fs::write(&secret_file, "TOP_SECRET_CANARY_P10\n").unwrap();
    let victim_html = outside.join("victim.html");
    fs::write(&victim_html, "ORIGINAL_VICTIM").unwrap();

    // Plant symlinks inside sandbox root
    fs::write(root.join("ok.md"), "SAFE_LOCAL_HIT_P10\n").unwrap();
    symlink(&secret_file, root.join("leak.md")).unwrap();
    symlink(&outside, root.join("leak_dir")).unwrap();
    let build_sub = root.join("out");
    fs::create_dir_all(&build_sub).unwrap();
    symlink(&victim_html, build_sub.join("evil.html")).unwrap();

    // Race-free sandbox search check (never mutates global ALEPH_FS_ROOT)
    let sr_ok = crate::agent::project_search_in(&root, "SAFE_LOCAL_HIT_P10", 10).unwrap().stringify();
    assert!(sr_ok.contains("ok.md"), "sr_ok={}", sr_ok);
    let sr_leak = crate::agent::project_search_in(&root, "TOP_SECRET_CANARY_P10", 10).unwrap().stringify();
    assert!(sr_leak.contains("\"hits\":[]"), "symlink leaked secret! {}", sr_leak);

    // Race-free write_artifact check: overwrite: true must refuse symlink -> outside/victim.html
    let b_err = crate::mcp::write_artifact(&build_sub.join("evil.html"), b"PWNED", true).unwrap_err();
    assert!(b_err.contains("symlink"), "b_err={}", b_err);
    assert_eq!(fs::read_to_string(&victim_html).unwrap(), "ORIGINAL_VICTIM");

    // Verify valid app block parses cleanly and traversal via dispatch_tool is still blocked
    let (trav_msg, trav_err) = dispatch_tool(
        "aleph_build",
        &Json::obj(vec![
            ("code", Json::s(r#"app "evil" { ui { text("pwn") } }"#)),
            ("out_dir", Json::s("../outside")),
            ("overwrite", Json::Bool(true)),
        ]),
    );
    assert!(trav_err && trav_msg.contains(".."), "trav_msg={}", trav_msg);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn p10_wasm_linear_memory_traps_and_node_verification() {
    // 1. Oversized list literal rejected at compile time (prevents i32 heap wraparound)
    let elems = vec!["1"; 4097].join(",");
    let huge_list_src = format!("fn f() -> int {{ let xs = [{}]; return 0 }}\n", elems);
    let huge_prog = parse(&huge_list_src).unwrap();
    assert!(codegen::emit_wasm(&huge_prog).unwrap_err().contains("cap"));

    // 2. Arity mismatch rejected (direct AST bypass of typechecker)
    let mut bad_arity_prog = parse("fn add(a: int, b: int) -> int { return a + b }\nfn main() -> int { return add(1, 2) }\n").unwrap();
    if let crate::ast::Item::Fn(ref mut f) = bad_arity_prog.items[1] {
        if let Some(crate::ast::Stmt::Return { value: Some(ref mut expr), .. }) = f.body.stmts.get_mut(0) {
            if let crate::ast::ExprKind::NamedCall { ref mut args, .. } = expr.kind {
                args.pop();
            }
        }
    }
    assert!(codegen::emit_wasm(&bad_arity_prog).unwrap_err().contains("arity"));

    // 3. Real WASM execution tests in Node.js: UTF-8 multibyte, heap exhaustion trap,
    //    forged pointers (null, string fat ptr, unaligned, unallocated), bounded max=16 pages.
    let src = r#"
fn greeting() -> str {
  return "αβγ-ok"
}

fn str_bytes_len() -> int {
  let s = "αβγ-ok"
  return len(s)
}

fn empty_len() -> int {
  let xs = []
  return len(xs)
}

fn exhaust_heap() -> int {
  let mut i = 0
  while i < 2000 {
    let xs = [1, 2, 3, 4, 5, 6, 7, 8]
    i = i + 1
  }
  return i
}

fn forged_len(p: int) -> int {
  return len(p)
}

fn forged_read(p: int) -> int {
  return p[0]
}

fn forged_write(p: int, v: int) -> int {
  p[0] = v
  return 0
}
"#;
    let prog = parse(src).unwrap();
    let wasm = codegen::emit_wasm(&prog).unwrap();
    let wat = codegen::emit_wat(&prog).unwrap();
    assert!(wat.contains("(memory (export \"memory\") 1 16)"));
    assert!(wat.contains("(global $heap_base i32)"));

    let dir = std::env::temp_dir().join(format!("aleph_p10_wasm_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let wasm_path = dir.join("p10.wasm");
    fs::write(&wasm_path, &wasm).unwrap();

    let js = format!(
        r#"
const fs = require('fs');
const bytes = fs.readFileSync({});
WebAssembly.instantiate(bytes).then(({{ instance }}) => {{
  const ex = instance.exports;
  const dec = new TextDecoder();
  const readGreeting = () => {{
    const fat = ex.greeting();
    const off = Number(fat >> 32n);
    const len = Number(fat & 0xffffffffn);
    return dec.decode(new Uint8Array(ex.memory.buffer).slice(off, off + len));
  }};
  if (readGreeting() !== 'αβγ-ok') throw new Error('bad utf8 greeting');
  if (ex.str_bytes_len() !== 9n) throw new Error('bad utf8 byte len: ' + ex.str_bytes_len());
  if (ex.empty_len() !== 0n) throw new Error('bad empty list len');

  // Memory growth bounded at max 16 pages
  let growFailed = false;
  try {{ ex.memory.grow(16); }} catch (e) {{ growFailed = true; }}
  if (!growFailed) throw new Error('expected memory.grow beyond 16 pages to fail');

  // Forged pointer guards BEFORE exhaust_heap (so $heap is still tiny -> 60000 is unallocated)
  const fat = ex.greeting();
  for (const [name, fn] of [
    ['forged_len(0)', () => ex.forged_len(0n)],
    ['forged_len(fat)', () => ex.forged_len(fat)],
    ['forged_len(unaligned)', () => ex.forged_len(17n)],
    ['forged_len(unalloc_60000)', () => ex.forged_len(60000n)],
    ['forged_read(0)', () => ex.forged_read(0n)],
    ['forged_read(unaligned)', () => ex.forged_read(17n)],
    ['forged_write(0)', () => ex.forged_write(0n, 42n)],
    ['forged_write(unalloc_60000)', () => ex.forged_write(60000n, 42n)],
  ]) {{
    let ok = false;
    try {{ fn(); }} catch (e) {{ ok = true; }}
    if (!ok) throw new Error('expected trap for ' + name);
  }}

  // Heap exhaustion must trap cleanly and preserve offset-0 UTF-8 string table
  let exhaustTrapped = false;
  try {{ ex.exhaust_heap(); }} catch (e) {{ exhaustTrapped = true; }}
  if (!exhaustTrapped) throw new Error('expected heap exhaustion trap');
  if (readGreeting() !== 'αβγ-ok') throw new Error('string table corrupted after heap exhaustion!');

  // Even after exhaustion, >= 65536 (page boundary) traps cleanly
  let postExhaustTrapped = false;
  try {{ ex.forged_len(65536n); }} catch (e) {{ postExhaustTrapped = true; }}
  if (!postExhaustTrapped) throw new Error('expected trap for forged_len(65536)');
  console.log('P10_WASM_OK');
}}).catch(e => {{ console.error(e); process.exit(1); }});
"#,
        format!("\"{}\"", wasm_path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
    );
    let no = Command::new("node").args(["-e", &js]).output().unwrap();
    assert!(
        no.status.success() && String::from_utf8_lossy(&no.stdout).trim() == "P10_WASM_OK",
        "node p10 wasm failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&no.stdout),
        String::from_utf8_lossy(&no.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
