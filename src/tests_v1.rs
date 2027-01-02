//! V1 Architecture verification suite:
//! - Strict DAG enforcement across all `src/**/*.rs` modules (zero mutual cycles)
//! - `@ALEPH-CERT-2` emit, recomputation verify, tamper/dup-key rejection, HMAC trust separation
//! - Unified fail-closed `ValidationGate` (`gates::evaluate_source`)
//! - Hardened `aie` fail-closed policy, parallel multi-file checking, and byte-capped pruning
//! - DX workspace manifests, combined lint/safety JSON, LSP v1 methods, and Stage-1a self-hosting

use crate::aes::Cap;
use crate::aie::{
    cache_prune_to_max_bytes, incremental_check_files, incremental_check_with_policy,
};
use crate::dx::{lint_program_json_with_safety, verify_workspace_manifest};
use crate::gates::{evaluate_source, GatePolicy};
use crate::json::{parse_json, Json};
use crate::parser::parse;
use crate::repl_lsp::{handle_lsp_message, LspState};
use crate::trust::{
    emit_cert_v2, verify_cert_v2, verify_cert_v2_with_policy, CertOptions, CertTrustStatus,
};
use crate::types::verify_program;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn make_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "aleph_v1_{}_{}_{}_{}",
        tag,
        std::process::id(),
        nanos,
        seq
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn strip_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        // Line comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment (nested)
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        // Raw string literal r#"..."#
        if b == b'r' && i + 1 < bytes.len() && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#') {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < bytes.len() && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'"' {
                        let mut h = 0usize;
                        while h < hashes && j + 1 + h < bytes.len() && bytes[j + 1 + h] == b'#' {
                            h += 1;
                        }
                        if h == hashes {
                            j += 1 + hashes;
                            break;
                        }
                    }
                    j += 1;
                }
                out.push(' ');
                i = j;
                continue;
            }
        }
        // Regular string literal
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        // Char literal (avoid breaking on '"' or '\\')
        if b == b'\'' {
            if i + 2 < bytes.len() && bytes[i + 1] == b'\\' {
                if i + 3 < bytes.len() && bytes[i + 3] == b'\'' {
                    i += 4;
                    out.push(' ');
                    continue;
                }
            } else if i + 2 < bytes.len() && bytes[i + 2] == b'\'' {
                i += 3;
                out.push(' ');
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rs_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn extract_crate_deps(code: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let bytes = code.as_bytes();
    let needle = b"crate::";
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if !prev_is_ident {
                let mut j = i + needle.len();
                let start = j;
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_')
                {
                    j += 1;
                }
                if j > start {
                    deps.insert(code[start..j].to_string());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    deps
}

fn find_sccs(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct Tarjan<'a> {
        graph: &'a BTreeMap<String, BTreeSet<String>>,
        index: usize,
        indices: BTreeMap<String, usize>,
        lowlink: BTreeMap<String, usize>,
        stack: Vec<String>,
        on_stack: BTreeSet<String>,
        sccs: Vec<Vec<String>>,
    }
    impl<'a> Tarjan<'a> {
        fn strongconnect(&mut self, v: &str) {
            let idx = self.index;
            self.index += 1;
            self.indices.insert(v.to_string(), idx);
            self.lowlink.insert(v.to_string(), idx);
            self.stack.push(v.to_string());
            self.on_stack.insert(v.to_string());

            if let Some(nbrs) = self.graph.get(v) {
                for w in nbrs.clone() {
                    if !self.indices.contains_key(&w) {
                        self.strongconnect(&w);
                        let lw = self.lowlink[&w];
                        let lv = self.lowlink.get_mut(v).unwrap();
                        if lw < *lv {
                            *lv = lw;
                        }
                    } else if self.on_stack.contains(&w) {
                        let iw = self.indices[&w];
                        let lv = self.lowlink.get_mut(v).unwrap();
                        if iw < *lv {
                            *lv = iw;
                        }
                    }
                }
            }

            if self.lowlink[v] == self.indices[v] {
                let mut comp = Vec::new();
                while let Some(w) = self.stack.pop() {
                    self.on_stack.remove(&w);
                    let done = w == v;
                    comp.push(w);
                    if done {
                        break;
                    }
                }
                if comp.len() > 1 {
                    comp.sort();
                    self.sccs.push(comp);
                }
            }
        }
    }

    let mut t = Tarjan {
        graph,
        index: 0,
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        sccs: Vec::new(),
    };
    let nodes: Vec<String> = graph.keys().cloned().collect();
    for n in nodes {
        if !t.indices.contains_key(&n) {
            t.strongconnect(&n);
        }
    }
    t.sccs
}

#[test]
fn v1_strict_dag_zero_cycles_and_layer_rules() {
    let mut files = Vec::new();
    collect_rs_files(Path::new("src"), &mut files);
    files.sort();
    assert!(!files.is_empty(), "src/ must contain Rust modules");

    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in files {
        let rel = p.strip_prefix("src").unwrap();
        let comps: Vec<&str> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect();
        if comps.is_empty() {
            continue;
        }
        let fname = comps.last().copied().unwrap();
        if comps.len() == 1 && (fname == "main.rs" || fname.starts_with("tests")) {
            continue;
        }
        let module = if comps.len() == 1 {
            fname.trim_end_matches(".rs").to_string()
        } else {
            comps[0].to_string()
        };
        let raw = fs::read_to_string(&p).expect("read source file");
        let code = strip_comments_and_strings(&raw);
        let entry = graph.entry(module.clone()).or_default();
        for dep in extract_crate_deps(&code) {
            if dep != module {
                entry.insert(dep);
            }
        }
    }

    let cycles = find_sccs(&graph);
    assert!(
        cycles.is_empty(),
        "module dependency cycles detected: {:?}",
        cycles
    );

    let assert_only = |m: &str, allowed: &[&str]| {
        let allow: BTreeSet<String> = allowed.iter().map(|s| s.to_string()).collect();
        let actual = graph.get(m).cloned().unwrap_or_default();
        let extra: Vec<_> = actual.difference(&allow).collect();
        assert!(
            extra.is_empty(),
            "module '{}' violated layer rule; allowed={:?}, actual={:?}",
            m,
            allow,
            actual
        );
    };
    let assert_forbid = |m: &str, forbidden: &[&str]| {
        let actual = graph.get(m).cloned().unwrap_or_default();
        for f in forbidden {
            assert!(
                !actual.contains(*f),
                "module '{}' must not depend on '{}'; actual={:?}",
                m,
                f,
                actual
            );
        }
    };

    assert_only("codegen", &["ast"]);
    assert_only("vm_value", &[]);
    assert_only("agent_primitives", &["json"]);
    assert_only("expr_ops", &["ast", "span", "units"]);
    assert_forbid("repl_lsp", &["mcp"]);
    assert_forbid("vm_stdlib", &["vm", "ai_runtime", "agent"]);
    assert_forbid("prover", &["types"]);
    assert_forbid("agent", &["repl_lsp"]);
    assert_forbid("trust", &["mcp", "repl_lsp", "agent", "vm"]);
    assert_forbid("gates", &["mcp", "repl_lsp", "agent", "vm"]);
}

#[test]
fn v1_cert_v2_emit_verify_tamper_dupkey_and_hmac() {
    let src = "fn add1(x: int) -> int pre x >= 0 post result > x { return x + 1 }\n";
    let empty_ring = BTreeMap::new();

    // 1. Unsigned certificate: integrity valid, identity untrusted (unsigned)
    let cert_unsigned = emit_cert_v2(src, &CertOptions::default()).expect("emit unsigned cert-v2");
    let cert_str = cert_unsigned.stringify();
    let vr = verify_cert_v2(&cert_str, Some(src), &empty_ring);
    assert!(vr.valid, "unsigned valid cert failed: {:?}", vr.errors);
    assert!(vr.integrity_ok);
    assert!(!vr.identity_trusted);
    assert_eq!(vr.status, CertTrustStatus::IntegrityOnlyUnsigned);

    // 2. Mismatched expected source rejected
    let other_src = "fn add1(x: int) -> int pre x >= 0 post result >= x { return x + 1 }\n";
    let vr_mismatch = verify_cert_v2(&cert_str, Some(other_src), &empty_ring);
    assert!(!vr_mismatch.valid);
    assert_eq!(vr_mismatch.status, CertTrustStatus::Invalid);

    // 3. Tampered bundle rejected
    let tampered = cert_str.replace("add1", "add2");
    assert_ne!(tampered, cert_str);
    let vr_tampered = verify_cert_v2(&tampered, Some(src), &empty_ring);
    assert!(!vr_tampered.valid);
    assert_eq!(vr_tampered.status, CertTrustStatus::Invalid);

    // 4. Duplicate JSON key rejected
    let dup = format!("{{\"format_id\":\"ALEPH-CERT-2\",{}", &cert_str[1..]);
    let vr_dup = verify_cert_v2(&dup, Some(src), &empty_ring);
    assert!(!vr_dup.valid, "duplicate JSON key must fail closed");
    assert_eq!(vr_dup.status, CertTrustStatus::Invalid);

    // 5. HMAC-SHA256 signed certificate: trusted vs unknown key vs wrong key
    let opts_signed = CertOptions {
        hmac_key_id: Some("ci-key-1".into()),
        hmac_key: Some(b"super-secret-test-key".to_vec()),
        ..Default::default()
    };
    let cert_signed = emit_cert_v2(src, &opts_signed)
        .expect("emit signed cert-v2")
        .stringify();

    let mut ring = BTreeMap::new();
    ring.insert("ci-key-1".into(), b"super-secret-test-key".to_vec());
    let vr_trusted = verify_cert_v2(&cert_signed, Some(src), &ring);
    assert!(vr_trusted.valid, "trusted cert failed: {:?}", vr_trusted.errors);
    assert!(vr_trusted.integrity_ok);
    assert!(vr_trusted.identity_trusted);
    assert_eq!(vr_trusted.status, CertTrustStatus::TrustedSignatureValid);

    let vr_unknown = verify_cert_v2(&cert_signed, Some(src), &empty_ring);
    assert!(vr_unknown.integrity_ok);
    assert!(!vr_unknown.identity_trusted);
    assert_eq!(vr_unknown.status, CertTrustStatus::IntegrityValidIdentityUntrusted);
    assert_eq!(vr_unknown.status.as_str(), "INTEGRITY_VALID_IDENTITY_UNTRUSTED");

    let mut bad_ring = BTreeMap::new();
    bad_ring.insert("ci-key-1".into(), b"wrong-key-bytes".to_vec());
    let vr_bad_sig = verify_cert_v2(&cert_signed, Some(src), &bad_ring);
    assert!(!vr_bad_sig.valid);
    assert_eq!(vr_bad_sig.status, CertTrustStatus::Invalid);

    // 6. Unproved obligation fails closed unless allow_unproved = true
    let unproved_src = "prove hard_thm(x: int) { sin(x) * sin(x) + x > -1000.0 }\n";
    let unproved_cert = emit_cert_v2(
        unproved_src,
        &CertOptions {
            allow_unproved: true,
            ..Default::default()
        },
    )
    .expect("emit allow_unproved cert-v2")
    .stringify();
    let vr_strict = verify_cert_v2(&unproved_cert, Some(unproved_src), &empty_ring);
    assert!(!vr_strict.valid, "strict verify must fail on unproved obligation");
    let vr_dev = verify_cert_v2_with_policy(&unproved_cert, Some(unproved_src), &empty_ring, true);
    assert!(vr_dev.valid, "dev verify with allow_unproved should pass: {:?}", vr_dev.errors);
}

#[test]
fn v1_gates_evaluate_source_fail_closed_matrix() {
    let clean = "pub fn inc(x: int) -> int pre x >= 0 post result > x { return x + 1 }\n";
    let v_ok = evaluate_source(clean, &GatePolicy::default()).expect("evaluate clean");
    assert!(v_ok.ok && v_ok.types_ok && v_ok.effects_ok && v_ok.caps_ok && v_ok.memory_ok && v_ok.proofs_ok);

    assert!(evaluate_source("fn broken( {", &GatePolicy::default()).is_err());

    let bad_type = "struct P { x: int, y: int }\nfn main() { let p = P { x: 1 }; out p.x }\n";
    let v_type = evaluate_source(bad_type, &GatePolicy::default()).expect("evaluate bad type");
    assert!(!v_type.ok && !v_type.types_ok);

    let impure = "pub fn noisy() -> int { out 1\nreturn 1 }\n";
    let v_eff = evaluate_source(
        impure,
        &GatePolicy {
            require_pure: vec!["noisy".into()],
            ..Default::default()
        },
    )
    .expect("evaluate impure");
    assert!(!v_eff.ok && !v_eff.effects_ok);

    let cap_fail = evaluate_source(
        impure,
        &GatePolicy {
            allow_caps: Some(BTreeSet::new()),
            ..Default::default()
        },
    )
    .expect("evaluate caps");
    assert!(!cap_fail.ok && !cap_fail.caps_ok);

    let cap_ok = evaluate_source(
        impure,
        &GatePolicy {
            allow_caps: Some([Cap::Io].into_iter().collect()),
            ..Default::default()
        },
    )
    .expect("evaluate caps allow io");
    assert!(cap_ok.ok && cap_ok.caps_ok);

    let unproved = "prove hard_thm(x: int) { sin(x) * sin(x) + x > -1000.0 }\n";
    let v_unp_strict = evaluate_source(unproved, &GatePolicy::default()).expect("unproved strict");
    assert!(!v_unp_strict.ok && !v_unp_strict.proofs_ok);
    let v_unp_allow = evaluate_source(
        unproved,
        &GatePolicy {
            allow_unproved: true,
            ..Default::default()
        },
    )
    .expect("unproved allow");
    assert!(v_unp_allow.ok);

    let warn_src = "pub fn f(x: int) -> int { let unused_var = 5\nreturn x + 1 }\n";
    let v_warn_ok = evaluate_source(warn_src, &GatePolicy::default()).expect("warn non-strict");
    assert!(v_warn_ok.ok);
    let v_warn_strict = evaluate_source(
        warn_src,
        &GatePolicy {
            enforce_lint_strict: true,
            ..Default::default()
        },
    )
    .expect("warn strict");
    assert!(!v_warn_strict.ok && v_warn_strict.warning_count >= 1);
}

#[test]
fn v1_aie_policy_multifile_and_prune() {
    let dir = make_temp_dir("aie");
    let cache_dir = dir.join("cache");

    let unproved_src = "prove hard_thm(x: int) { sin(x) * sin(x) + x > -1000.0 }\n";
    let rep_strict =
        incremental_check_with_policy(unproved_src, &cache_dir, 2, false).expect("aie strict");
    assert!(rep_strict.has_errors() && rep_strict.has_failure(false));
    assert!(!rep_strict.has_failure(true));

    let rep_hit =
        incremental_check_with_policy(unproved_src, &cache_dir, 2, true).expect("aie cache hit");
    assert!(!rep_hit.has_errors());
    assert_eq!(rep_hit.hits, rep_hit.total_items);

    let f1 = dir.join("a.al");
    let f2 = dir.join("b.al");
    let f3 = dir.join("c.al");
    fs::write(&f1, "pub fn a(x: int) -> int pre x >= 0 post result >= 0 { return x + 1 }\n").unwrap();
    fs::write(&f2, "pub fn b(y: int) -> int pre y >= 0 post result >= y { return y * 2 }\n").unwrap();
    fs::write(&f3, unproved_src).unwrap();

    let ok_multi = incremental_check_files(&[f1.clone(), f2.clone()], &cache_dir, 2)
        .expect("multi-file ok");
    assert_eq!(ok_multi.get("ok").and_then(|v| v.as_bool()), Some(true));
    let fail_multi = incremental_check_files(&[f1, f2, f3], &cache_dir, 2)
        .expect("multi-file unproved");
    assert_eq!(fail_multi.get("ok").and_then(|v| v.as_bool()), Some(false));

    let pruned = cache_prune_to_max_bytes(&cache_dir, 0).expect("prune to 0");
    assert_eq!(pruned.get("remaining_bytes").and_then(|v| v.as_f64()), Some(0.0));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v1_dx_workspace_lint_safety_lsp_and_stage1() {
    // 1. Combined lint + safety JSON
    let sample = "pub fn safe_add(x: int, y: int) -> int { let unused_z = 0\nreturn x + y }\n";
    let report = lint_program_json_with_safety(sample).expect("lint safety");
    assert_eq!(report.get("ok").and_then(|v| v.as_bool()), Some(true));
    assert!(report.get("warning_count").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 1.0);
    assert!(report.get("lint").is_some() && report.get("memory").is_some() && report.get("capabilities").is_some());

    // 2. Workspace manifest verification + ceiling + path-escape refusal
    let dir = make_temp_dir("ws");
    let pkg_a = dir.join("pkg_a");
    fs::create_dir_all(&pkg_a).unwrap();
    fs::write(pkg_a.join("main.al"), "pub fn k() -> int { return 42 }\n").unwrap();
    fs::write(
        pkg_a.join("aleph.pkg.json"),
        r#"{"name":"pkg_a","version":"0.1.0","entry":"main.al","caps":[]}"#,
    )
    .unwrap();
    let ws_ok_path = dir.join("aleph.workspace.json");
    fs::write(
        &ws_ok_path,
        r#"{"name":"demo_ws","version":"0.1.0","caps":["io"],"members":["pkg_a"]}"#,
    )
    .unwrap();
    let ws_ok = verify_workspace_manifest(&ws_ok_path).expect("ws ok");
    assert_eq!(ws_ok.get("ok").and_then(|v| v.as_bool()), Some(true), "ws_ok={}", ws_ok.stringify());

    let pkg_b = dir.join("pkg_b");
    fs::create_dir_all(&pkg_b).unwrap();
    fs::write(pkg_b.join("main.al"), "pub fn k() -> int { return 1 }\n").unwrap();
    fs::write(
        pkg_b.join("aleph.pkg.json"),
        r#"{"name":"pkg_b","version":"0.1.0","entry":"main.al","caps":["net"]}"#,
    )
    .unwrap();
    let ws_ceil_path = dir.join("aleph.ws_ceil.json");
    fs::write(
        &ws_ceil_path,
        r#"{"name":"demo_ws","version":"0.1.0","caps":["io"],"members":["pkg_b"]}"#,
    )
    .unwrap();
    let ws_ceil = verify_workspace_manifest(&ws_ceil_path).expect("ws ceil");
    assert_eq!(ws_ceil.get("ok").and_then(|v| v.as_bool()), Some(false));

    let ws_esc_path = dir.join("aleph.ws_esc.json");
    fs::write(
        &ws_esc_path,
        r#"{"name":"demo_ws","version":"0.1.0","caps":[],"members":["../escape"]}"#,
    )
    .unwrap();
    assert!(verify_workspace_manifest(&ws_esc_path).is_err());
    let _ = fs::remove_dir_all(&dir);

    // 3. LSP capabilities, incremental didChange, hover, formatting, codeAction
    let mut state = LspState::new();
    let init = parse_json(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).unwrap();
    let ir = handle_lsp_message(&mut state, &init);
    let caps = ir[0].get("result").unwrap().get("capabilities").unwrap();
    assert_eq!(caps.get("documentFormattingProvider").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(caps.get("codeActionProvider").and_then(|v| v.as_bool()), Some(true));

    let open = Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("method", Json::s("textDocument/didOpen")),
        (
            "params",
            Json::obj(vec![(
                "textDocument",
                Json::obj(vec![
                    ("uri", Json::s("file:///v1.al")),
                    ("text", Json::s("pub fn f(x: int)->int{ let tmp=1\nreturn x+1 }\n")),
                ]),
            )]),
        ),
    ]);
    let _ = handle_lsp_message(&mut state, &open);

    // Incremental range edit replacing "tmp=1" with "tmp = 2"
    let chg = parse_json(
        r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///v1.al"},"contentChanges":[{"range":{"start":{"line":0,"character":27},"end":{"line":0,"character":32}},"text":"tmp = 2"}]}}"#,
    )
    .unwrap();
    let cr = handle_lsp_message(&mut state, &chg);
    assert!(state.docs["file:///v1.al"].contains("tmp = 2"));
    let diags = cr[0].get("params").unwrap().get("diagnostics").unwrap();
    assert!(diags.as_arr().unwrap().iter().any(|d| d.get("code").and_then(|v| v.as_str()) == Some("L001")));

    let hover = parse_json(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///v1.al"},"position":{"line":0,"character":7}}}"#,
    )
    .unwrap();
    let hr = handle_lsp_message(&mut state, &hover);
    let md = hr[0].get("result").unwrap().get("contents").unwrap().get("value").unwrap().as_str().unwrap();
    assert!(md.contains("capabilities:") && md.contains("memory:"), "hover md={}", md);

    let fmt = parse_json(
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///v1.al"}}}"#,
    )
    .unwrap();
    let fr = handle_lsp_message(&mut state, &fmt);
    assert!(!fr[0].get("result").unwrap().as_arr().unwrap().is_empty());

    let ca = Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("id", Json::Num(4.0)),
        ("method", Json::s("textDocument/codeAction")),
        (
            "params",
            Json::obj(vec![
                ("textDocument", Json::obj(vec![("uri", Json::s("file:///v1.al"))])),
                (
                    "range",
                    parse_json(r#"{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}"#).unwrap(),
                ),
                ("context", Json::obj(vec![("diagnostics", diags.clone())])),
            ]),
        ),
    ]);
    let car = handle_lsp_message(&mut state, &ca);
    let actions = car[0].get("result").unwrap().as_arr().unwrap();
    assert!(!actions.is_empty(), "expected quickfix/format codeAction");

    // 4. Stage-1a self-hosted tokenizer verifies cleanly with 0 refuted / 0 unproved / 0 diagnostics
    let s1 = fs::read_to_string("selfhost/stage1_tokenizer.al")
        .expect("read selfhost/stage1_tokenizer.al");
    let prog = parse(&s1).expect("parse stage1_tokenizer.al");
    let rep = verify_program(&prog);
    assert_eq!(rep.refuted_count(), 0, "stage1 refuted > 0");
    assert_eq!(rep.unproved_count(), 0, "stage1 unproved > 0");
    assert!(rep.diagnostics.is_empty(), "stage1 diagnostics: {:?}", rep.diagnostics);
}
