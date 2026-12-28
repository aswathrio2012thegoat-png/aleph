//! Built-in pure-Rust Model Context Protocol (MCP) stdio server (`aleph mcp`).
//! Compatible with Claude Desktop, Claude Code, Cursor, Windsurf, VS Code Copilot,
//! Zed, Cline, Continue, Antigravity, LangChain/MCP, and any JSON-RPC 2.0 MCP client.

use crate::agent;
use crate::ast::{DomainKind, Item};
use crate::codegen;
use crate::domains;
use crate::ir;
use crate::json::{parse_json, Json};
use crate::logic;
use crate::math;
use crate::parser;
use crate::printer::{estimate_tokens, format_program, pack_ai, unpack_ai};
use crate::prover::ProofStatus;
use crate::prover_ext;
use crate::prune;
use crate::stdlib;
use crate::types;
use crate::vm;
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

pub const SERVER_NAME: &str = "aleph";
pub const SERVER_VERSION: &str = "0.7.0";
const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];

const LANGUAGE_SPEC_URI: &str = "aleph://spec/language";
const IR1_SPEC_URI: &str = "aleph://spec/ir1";
const AUDIT_URI: &str = "aleph://audit";

const LANGUAGE_SPEC_TEXT: &str = r#"# ALEPH v0.7.0 Quick Spec for AI Agents
- Functions: `fn name(x: int[1..100]) -> int pre x > 0 post result >= x { return x }`
- Types: `int` (exact 64-bit checked arithmetic, `BigInt` for exact combinatorics/fib), `float`, `bool`, `str`, `list[T]`, affine `own`, units (`m`, `s`, `kg`, `rad`, `px`, `norm`, `Hz`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`).
- Refinements: `int[0..100]`, `float[0..]`, `float { m >= 0 } kg`, `float kg { m >= 0 }`. Bounds scale by unit prefix and are checked at call sites and runtime.
- Theorems: `prove id(x: float[-10..10]) { x * x >= 0 }` — sound outward-rounded interval / exact rational FM / exact symbolic proving (no hidden epsilons).
- Partial programs: `hole("name")` marks an incomplete expression; reported as unproved & listed in `--json` output.
- Control flow: `if c { ... } else { ... }`, `for i in 0..n inv P { ... }`, `for i in 0..=n inv P { ... }`, `while c inv P { ... }`, `mut x = 0`, `x += 1`, `out expr`.
- Native Math/Logic/ML builtins: `is_prime(n)`, `gcd(a, b)`, `lcm(a, b)`, `mod_pow(b, e, m)`, `totient(n)`, `ncr(n, r)`, `npr(n, r)`, `catalan(n)`, `fib_exact(n)`, `normal_cdf(x, mu, sigma)`, `entropy_bits([...])`, `mat_det2(a, b, c, d)`, `mandelbrot(re, im, max_iter)`, `sha256_hex(s)`, `sat_check(formula)`, `relu(x)`, `sigmoid(x)`, `gelu(x)`, `softmax([...])`, `dot(a, b)`, `cosine_sim(a, b)`, `argmax([...])`.
- Multi-target emit: `aleph_emit` lowers ALEPH to `c` (C11 checked), `rust` (2021 checked), `wasm` (binary 1.0 base64), `wat`, `python`, or `ts`.
- Sculta-Pipe CAD: `mesh "Part" { strict = true; solid = gridfinity_bin(2, 1, 6) | align_z0() }`
- Domains: `app`, `web`, `game`, `mesh` (exports `.obj`, `.stl`, `.3mf`, `.step`, `.svg`, `_3d.html`), `video` (`.gif`, `.wav`, `_studio.html`).
"#;

const IR1_SPEC_TEXT: &str = r#"# ALEPH Universal Shared IR (IR1)
- Canonical header: `@IR1` followed by deterministic S-expressions:
  `(alias ...)`, `(glob ...)`, `(fn pub out name params ret pres posts dec deps body)`, `(prove ...)`, `(dom ...)`.
- `aleph ir` runs constant & ground math folding (`is_prime`, `gcd`, `totient`), Tarjan SCC cycle & Kahn topological analysis, and DPLL propositional SAT checks on preconditions.
- Use `@ALC1` (`aleph_pack`/`aleph_unpack`) for compact wire format lossless over the AST (comments dropped by lexer).
"#;

pub const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_MCP_BATCH: usize = 64;
pub const MAX_TOOL_INPUT_BYTES: usize = 1024 * 1024;
pub const MAX_REPL_LINES: usize = 256;
pub const MAX_FUZZ_ITERS: usize = 10_000;

fn read_line_capped<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<Option<(String, bool)>> {
    let mut buf = Vec::new();
    let mut truncated = false;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            if buf.is_empty() && !truncated {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if !truncated {
                let take = &avail[..pos];
                if buf.len().saturating_add(take.len()) > max_bytes {
                    truncated = true;
                } else {
                    buf.extend_from_slice(take);
                }
            }
            reader.consume(pos + 1);
            break;
        } else {
            let n = avail.len();
            if !truncated {
                if buf.len().saturating_add(n) > max_bytes {
                    truncated = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(avail);
                }
            }
            reader.consume(n);
        }
    }
    if truncated {
        return Ok(Some((String::new(), true)));
    }
    let s = String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some((s, false)))
}

pub fn run_stdio_server() -> Result<(), String> {
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = stdout.lock();
    loop {
        let (line, too_large) = match read_line_capped(&mut reader, MAX_MCP_LINE_BYTES) {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                let resp = rpc_error(Json::Null, -32700, "Parse error: invalid UTF-8").stringify();
                let _ = writeln!(out, "{}", resp).and_then(|_| out.flush());
                continue;
            }
            Err(e) => return Err(format!("stdin read error: {}", e)),
        };
        if too_large {
            let resp = rpc_error(
                Json::Null,
                -32600,
                &format!("Invalid Request: message exceeds {} byte limit", MAX_MCP_LINE_BYTES),
            )
            .stringify();
            if let Err(e) = writeln!(out, "{}", resp).and_then(|_| out.flush()) {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    return Ok(());
                }
                return Err(format!("stdout write error: {}", e));
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = handle_jsonrpc_line(trimmed) {
            if let Err(e) = writeln!(out, "{}", resp).and_then(|_| out.flush()) {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    return Ok(());
                }
                return Err(format!("stdout write error: {}", e));
            }
        }
    }
    Ok(())
}

/// Canonical JSON array of tool definitions (used by `tools/list` and `aleph mcp --tools-json`).
pub fn tools_list_json() -> Json {
    let prop_str = |desc: &str| Json::obj(vec![("type", Json::s("string")), ("description", Json::s(desc))]);
    let prop_bool = |desc: &str| Json::obj(vec![("type", Json::s("boolean")), ("description", Json::s(desc))]);
    let prop_arr_str = |desc: &str| {
        Json::obj(vec![
            ("type", Json::s("array")),
            ("items", Json::obj(vec![("type", Json::s("string"))])),
            ("description", Json::s(desc)),
        ])
    };
    let prop_int = |desc: &str| Json::obj(vec![("type", Json::s("integer")), ("description", Json::s(desc))]);
    let tool = |name: &str, desc: &str, props: Vec<(&str, Json)>, req: Vec<&str>| {
        Json::obj(vec![
            ("name", Json::s(name)),
            ("description", Json::s(desc)),
            (
                "inputSchema",
                Json::obj(vec![
                    ("$schema", Json::s(crate::ai_runtime::JSON_SCHEMA_2020_12)),
                    ("type", Json::s("object")),
                    ("properties", Json::obj(props)),
                    ("required", Json::Arr(req.into_iter().map(Json::s).collect())),
                    ("additionalProperties", Json::Bool(false)),
                ]),
            ),
        ])
    };

    Json::Arr(vec![
        tool(
            "aleph_check",
            "Type-check, dimensional-unit-check, and formally verify ALEPH source code using the built-in sound parallel hyper-math prover. Returns error if any diagnostic, refutation, or unproved obligation exists.",
            vec![
                ("code", prop_str("ALEPH (.al) source code to verify.")),
                ("json", prop_bool("Optional: return structured LLM repair JSON with hints, counterexamples, and holes (default: false).")),
            ],
            vec!["code"],
        ),
        tool(
            "aleph_prove",
            "Return detailed formal proof certificates (PROVED, REFUTED with counterexample, or UNPROVED) for ALEPH code.",
            vec![
                ("code", prop_str("ALEPH (.al) source code to verify.")),
                ("json", prop_bool("Optional: return structured LLM repair JSON (default: false).")),
            ],
            vec!["code"],
        ),
        tool(
            "aleph_emit",
            "Lower verified ALEPH source to production targets: c (C11 checked int64_t), rust (Rust 2021 checked i64), wasm (WebAssembly 1.0 binary base64), wat, python (Python 3.12), or ts (TypeScript).",
            vec![
                ("target", prop_str("Target language: 'c', 'rust', 'wasm', 'wat', 'python', or 'ts'.")),
                ("code", prop_str("ALEPH (.al) source code to compile.")),
            ],
            vec!["target", "code"],
        ),
        tool(
            "aleph_infer",
            "Automatically infer and soundly verify missing postconditions and inductive loop invariants for ALEPH functions.",
            vec![("code", prop_str("ALEPH (.al) source code to analyze."))],
            vec!["code"],
        ),
        tool(
            "aleph_cert",
            "Emit a tamper-evident @ALEPH-CERT-1 SHA-256-chained proof certificate JSON for ALEPH code, or verify an existing certificate when `cert` is passed.",
            vec![
                ("code", prop_str("ALEPH (.al) source code.")),
                ("cert", prop_str("Optional: existing @ALEPH-CERT-1 JSON string to independently verify instead of generating.")),
            ],
            vec![],
        ),
        tool(
            "aleph_refine",
            "Run the one-shot agent refinement loop: parse -> parallel prove -> infer contracts -> distill -> pack @ALC1 -> emit @ALEPH-CERT-1 digest JSON.",
            vec![("code", prop_str("ALEPH (.al) source code."))],
            vec!["code"],
        ),
        tool(
            "aleph_fuzz",
            "Run deterministic refinement-aware property-based fuzz testing against ALEPH functions on the bytecode VM.",
            vec![
                ("code", prop_str("ALEPH (.al) source code.")),
                ("fn_name", prop_str("Optional: specific function name to fuzz.")),
                ("iters", prop_int("Optional: number of deterministic fuzz iterations (default: 64).")),
            ],
            vec!["code"],
        ),
        tool(
            "aleph_search",
            "Search files inside the sandboxed project root (ALEPH_FS_ROOT or cwd) for a substring query.",
            vec![
                ("query", prop_str("Substring to search for.")),
                ("max_hits", prop_int("Optional: maximum matches to return (default: 50).")),
            ],
            vec!["query"],
        ),
        tool(
            "aleph_stdlib",
            "Invoke ALEPH v0.7.0 pure-Rust standard library helpers (list, cbor_hex, msgpack_hex, ws_accept, digest, relu, sigmoid, gelu, softmax).",
            vec![
                ("op", prop_str("Stdlib operation name (e.g. 'list', 'cbor_hex', 'msgpack_hex', 'ws_accept', 'digest', 'relu', 'sigmoid', 'gelu', 'softmax').")),
                ("args", prop_arr_str("String arguments passed to the stdlib operation.")),
            ],
            vec!["op"],
        ),
        tool(
            "aleph_run",
            "Verify and execute ALEPH code on the built-in flat-arena bytecode VM (exact checked i64 + BigInt, native Math/Logic/ML builtins). Refuses execution if proofs are refuted or unit/type errors exist.",
            vec![("code", prop_str("ALEPH (.al) source code containing fn main()."))],
            vec!["code"],
        ),
        tool(
            "aleph_distill",
            "Run sound semantic necessity analysis (PDG backward slicing, prover branch/guard subsumption, mutation-safe copy prop, CSE) and return minimal distilled ALEPH code with savings stats.",
            vec![("code", prop_str("ALEPH (.al) source code to prune and optimize."))],
            vec!["code"],
        ),
        tool(
            "aleph_ir",
            "Lower ALEPH source to Universal Shared IR (IR1), fold constants/ground math, detect recursive SCCs & topological order, check precondition SAT, and verify round-trip fidelity.",
            vec![("code", prop_str("ALEPH (.al) source code."))],
            vec!["code"],
        ),
        tool(
            "aleph_pack",
            "Compress ALEPH (.al) source into AST-lossless compact AI wire format (@ALC1; comments dropped).",
            vec![("code", prop_str("ALEPH (.al) source code."))],
            vec!["code"],
        ),
        tool(
            "aleph_unpack",
            "Decode @ALC1 wire format back into canonically formatted human ALEPH (.al) code.",
            vec![("packed", prop_str("@ALC1 compact wire-format payload."))],
            vec!["packed"],
        ),
        tool(
            "aleph_math",
            "Invoke ALEPH's pure-Rust Mathematics Engine directly (ops: prime, factor, gcd, lcm, modpow, totient, fib, ncr, npr, catalan, det2, normal_cdf, entropy, fft, sha256, mandelbrot, list).",
            vec![
                ("op", prop_str("Math operation name (e.g. 'prime', 'factor', 'gcd', 'ncr', 'det2', 'fft', 'sha256', 'list').")),
                ("args", prop_arr_str("String arguments passed to the math operation.")),
            ],
            vec!["op"],
        ),
        tool(
            "aleph_logic",
            "Invoke ALEPH's pure-Rust Logic Engine directly (ops: sat, taut, unsat, models, cnf, list) using Tseitin CNF + DPLL SAT.",
            vec![
                ("op", prop_str("Logic operation: 'sat', 'taut', 'unsat', 'models', 'cnf', or 'list'.")),
                ("formula", prop_str("Propositional formula, e.g. '(a | b) & (!a | c) & (!b | !c)' (optional for 'list').")),
            ],
            vec!["op"],
        ),
        tool(
            "aleph_cad_inspect",
            "Inspect Sculta-Pipe 3D CAD mesh blocks in ALEPH code for watertightness (WT), directed half-edge winding consistency (FLIP), non-manifold edges (NM), boundary edges (B), Euler characteristic, genus, volume, overhang %, and 256x256 bed fit.",
            vec![("code", prop_str("ALEPH (.al) source containing one or more `mesh` blocks."))],
            vec!["code"],
        ),
        tool(
            "aleph_build",
            "Compile ALEPH domain blocks (app/web HTML, game Canvas HTML, Sculta-Pipe CAD .obj/.stl/.3mf/.step/.svg, video .gif/.wav) into a sandboxed directory inside ALEPH_BUILD_ROOT (default: cwd).",
            vec![
                ("code", prop_str("ALEPH (.al) source containing domain blocks.")),
                ("out_dir", prop_str("Subdirectory path inside ALEPH_BUILD_ROOT (rejects '..' traversal and symlink escapes).")),
                ("overwrite", prop_bool("Optional: set true to overwrite existing output files (default: false).")),
            ],
            vec!["code", "out_dir"],
        ),
        tool(
            "aleph_audit",
            "Report ALEPH binary size vs the 10 MB core target, zero-dependency status, and implemented Math/Logic/Stdlib/Codegen/IR/Domain modules.",
            vec![],
            vec![],
        ),
        tool(
            "aleph_effects",
            "Infer static transitive effects (pure, io, fs, net, conc, mut, hole) for every function and optionally enforce purity via require_pure (emits E218 on violations).",
            vec![
                ("code", prop_str("ALEPH (.al) source code to analyze.")),
                ("require_pure", prop_arr_str("Optional list of function names that must be pure.")),
            ],
            vec!["code"],
        ),
        tool(
            "aleph_repl_eval",
            "Evaluate a sequence of ALEPH REPL lines (decls, let bindings, expressions, :check, :infer) in an isolated session.",
            vec![("lines", prop_arr_str("Ordered REPL input lines to evaluate."))],
            vec!["lines"],
        ),
        tool(
            "aleph_lsp_hover",
            "Return Markdown hover information (signature, inferred static effects, pre/post & inferred contracts, struct fields, enum variants) at 0-based (line, col).",
            vec![
                ("code", prop_str("ALEPH (.al) source text.")),
                ("line", prop_int("0-based line index.")),
                ("col", prop_int("0-based character column.")),
            ],
            vec!["code", "line", "col"],
        ),
        tool(
            "aleph_grammar",
            "Return the compact ALEPH v0.8.0 Grammar & Capability Card sized to fit cleanly in an AI agent context window.",
            vec![],
            vec![],
        ),
        tool(
            "aleph_hole_fill",
            "Fill a named hole(\"name\") expression in ALEPH source, re-parse, re-verify with parallel prover + effects, and return updated code + remaining holes + cert digest.",
            vec![
                ("code", prop_str("ALEPH (.al) source containing hole(\"name\").")),
                ("hole", prop_str("Hole label to replace (or 'unnamed' for bare hole()).")),
                ("expr", prop_str("Replacement ALEPH expression.")),
            ],
            vec!["code", "hole", "expr"],
        ),
        tool(
            "aleph_json_repair",
            "Repair common malformed LLM JSON (markdown fences, // comments, single/smart quotes, bare keys, trailing commas, unclosed braces) and strictly validate per RFC 8259.",
            vec![("raw", prop_str("Raw or malformed JSON text."))],
            vec!["raw"],
        ),
        tool(
            "aleph_ir_query",
            "Query or fold ALEPH's effect-aware IR1 (ops: 'pure_fns', 'with_effect', 'deps', 'fold', 'match_arms').",
            vec![
                ("code", prop_str("ALEPH (.al) source code.")),
                ("op", prop_str("Query op: 'pure_fns', 'with_effect', 'deps', 'fold', or 'match_arms'.")),
                ("arg", prop_str("Optional op argument (e.g. effect tag for 'with_effect').")),
            ],
            vec!["code", "op"],
        ),
        tool(
            "aleph_bundle",
            "Emit a self-verifying portable @ALEPH-BUNDLE-1 (source + @ALC1 + @IR1 + effects + @ALEPH-CERT-1), or verify an existing bundle when 'bundle' is supplied.",
            vec![
                ("code", prop_str("ALEPH (.al) source code (required when emitting).")),
                ("bundle", prop_str("Optional @ALEPH-BUNDLE-1 JSON string to independently verify.")),
            ],
            vec![],
        ),
    ])
}

/// Process a single JSON-RPC 2.0 request, notification, or batch line. Returns `None` if no response is due.
pub fn handle_jsonrpc_line(line: &str) -> Option<String> {
    let req = match parse_json(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error(Json::Null, -32700, &format!("Parse error: {}", e)).stringify());
        }
    };
    if let Json::Arr(items) = req {
        if items.is_empty() {
            return Some(rpc_error(Json::Null, -32600, "Invalid Request: empty batch").stringify());
        }
        if items.len() > MAX_MCP_BATCH {
            return Some(
                rpc_error(
                    Json::Null,
                    -32600,
                    &format!("Invalid Request: batch size {} exceeds limit {}", items.len(), MAX_MCP_BATCH),
                )
                .stringify(),
            );
        }
        let mut responses = Vec::new();
        for item in items {
            if let Some(r) = handle_single_rpc(item) {
                responses.push(r);
            }
        }
        if responses.is_empty() {
            None
        } else {
            Some(Json::Arr(responses).stringify())
        }
    } else {
        handle_single_rpc(req).map(|r| r.stringify())
    }
}

fn handle_single_rpc(req: Json) -> Option<Json> {
    if !matches!(req, Json::Obj(_)) {
        return Some(rpc_error(Json::Null, -32600, "Invalid Request: expected object"));
    }
    let id_opt = req.get("id").cloned();
    if let Some(ver) = req.get("jsonrpc") {
        if ver.as_str() != Some("2.0") {
            let id = id_opt.unwrap_or(Json::Null);
            return Some(rpc_error(id, -32600, "Invalid Request: jsonrpc must be \"2.0\""));
        }
    }
    let method = match req.get("method").and_then(|v| v.as_str()) {
        Some(m) => m,
        None => {
            let id = id_opt.unwrap_or(Json::Null);
            return Some(rpc_error(id, -32600, "Invalid Request: missing method"));
        }
    };
    let params = match req.get("params") {
        None | Some(Json::Null) => Json::Null,
        Some(p @ Json::Obj(_)) => p.clone(),
        Some(_) => {
            let id = id_opt.unwrap_or(Json::Null);
            return Some(rpc_error(id, -32602, "Invalid params: expected object"));
        }
    };

    // JSON-RPC 2.0 / MCP: notification methods must NOT include an id.
    if method.starts_with("notifications/") {
        if let Some(id) = id_opt {
            return Some(rpc_error(id, -32600, "Invalid Request: notification must not include id"));
        }
        return None;
    }

    // Notifications (no id) must never produce a response.
    let id = id_opt?;

    let resp = match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2024-11-05");
            let chosen = if SUPPORTED_VERSIONS.contains(&requested) { requested } else { "2024-11-05" };
            rpc_ok(
                id,
                Json::obj(vec![
                    ("protocolVersion", Json::s(chosen)),
                    (
                        "capabilities",
                        Json::obj(vec![
                            ("tools", Json::obj(vec![])),
                            ("resources", Json::obj(vec![])),
                            ("prompts", Json::obj(vec![])),
                        ]),
                    ),
                    ("serverInfo", Json::obj(vec![("name", Json::s(SERVER_NAME)), ("version", Json::s(SERVER_VERSION))])),
                    (
                        "instructions",
                        Json::s("ALEPH v0.8.0-dev (branch build; Cargo.toml 0.7.0): struct/enum/match/Option/Result/?/modules, static transitive effects (+agent), parallel hyper-math prover, @ALEPH-CERT-1 & @ALEPH-BUNDLE-1, 12 VM-wired stdlib domains, multi-target emit (C/Rust/WASM 1.0 subset/WAT/Python/TS), IR1, @ALC1, REPL/LSP, Sculta-Pipe CAD (27 MCP tools, zero external deps). Tool inputs are validated against JSON Schema 2020-12 strict subsets; treat tool metadata as untrusted."),
                    ),
                ]),
            )
        }
        "ping" => rpc_ok(id, Json::obj(vec![])),
        "tools/list" => rpc_ok(id, Json::obj(vec![("tools", tools_list_json())])),
        "tools/call" => {
            let name = match params.get("name").and_then(|v| v.as_str()) {
                Some(n) => n,
                None => return Some(rpc_error(id, -32602, "Invalid params: missing tool 'name' string")),
            };
            let args = match params.get("arguments") {
                None | Some(Json::Null) => Json::obj(vec![]),
                Some(a @ Json::Obj(_)) => a.clone(),
                Some(_) => return Some(rpc_error(id, -32602, "Invalid params: tool 'arguments' must be an object")),
            };
            let (text, is_error) = dispatch_tool(name, &args);
            rpc_ok(
                id,
                Json::obj(vec![
                    ("content", Json::Arr(vec![Json::obj(vec![("type", Json::s("text")), ("text", Json::s(text))])])),
                    ("isError", Json::Bool(is_error)),
                ]),
            )
        }
        "resources/list" => rpc_ok(
            id,
            Json::obj(vec![(
                "resources",
                Json::Arr(vec![
                    Json::obj(vec![
                        ("uri", Json::s(LANGUAGE_SPEC_URI)),
                        ("name", Json::s("ALEPH Language Spec")),
                        ("mimeType", Json::s("text/markdown")),
                    ]),
                    Json::obj(vec![
                        ("uri", Json::s("aleph://spec/grammar")),
                        ("name", Json::s("ALEPH v0.8.0 Compact Grammar Card")),
                        ("mimeType", Json::s("text/markdown")),
                    ]),
                    Json::obj(vec![
                        ("uri", Json::s(IR1_SPEC_URI)),
                        ("name", Json::s("ALEPH Universal IR1 Spec")),
                        ("mimeType", Json::s("text/markdown")),
                    ]),
                    Json::obj(vec![
                        ("uri", Json::s(AUDIT_URI)),
                        ("name", Json::s("ALEPH Footprint & Module Audit")),
                        ("mimeType", Json::s("text/plain")),
                    ]),
                ]),
            )]),
        ),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            let content = match uri {
                LANGUAGE_SPEC_URI => Some((LANGUAGE_SPEC_TEXT.to_string(), "text/markdown")),
                "aleph://spec/grammar" => Some((crate::effects::GRAMMAR_CARD_V08.to_string(), "text/markdown")),
                IR1_SPEC_URI => Some((IR1_SPEC_TEXT.to_string(), "text/markdown")),
                AUDIT_URI => Some((audit_text(), "text/plain")),
                _ => None,
            };
            match content {
                Some((text, mime)) => rpc_ok(
                    id,
                    Json::obj(vec![(
                        "contents",
                        Json::Arr(vec![Json::obj(vec![
                            ("uri", Json::s(uri)),
                            ("mimeType", Json::s(mime)),
                            ("text", Json::s(text)),
                        ])]),
                    )]),
                ),
                None => rpc_error(id, -32002, &format!("Resource not found: {}", uri)),
            }
        }
        "prompts/list" => rpc_ok(
            id,
            Json::obj(vec![(
                "prompts",
                Json::Arr(vec![
                    Json::obj(vec![
                        ("name", Json::s("aleph_write_verified")),
                        ("description", Json::s("Guide an AI agent to write and formally verify an ALEPH program.")),
                        (
                            "arguments",
                            Json::Arr(vec![Json::obj(vec![
                                ("name", Json::s("task")),
                                ("description", Json::s("What the ALEPH program should compute or prove.")),
                                ("required", Json::Bool(true)),
                            ])]),
                        ),
                    ]),
                    Json::obj(vec![
                        ("name", Json::s("aleph_cad_design")),
                        ("description", Json::s("Guide an AI agent to design a watertight Sculta-Pipe 3D CAD part in ALEPH.")),
                        (
                            "arguments",
                            Json::Arr(vec![Json::obj(vec![
                                ("name", Json::s("part")),
                                ("description", Json::s("Description of the 3D printable part.")),
                                ("required", Json::Bool(true)),
                            ])]),
                        ),
                    ]),
                ]),
            )]),
        ),
        "prompts/get" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| Json::obj(vec![]));
            match name {
                "aleph_write_verified" => {
                    let task = args.get("task").and_then(|v| v.as_str()).unwrap_or("Write a verified ALEPH program.");
                    let msg = format!(
                        "{}\nTask: {}\nAfter writing the code, call `aleph_prove` and `aleph_run` to verify every proof obligation.",
                        LANGUAGE_SPEC_TEXT, task
                    );
                    rpc_ok(
                        id,
                        Json::obj(vec![
                            ("description", Json::s("Verified ALEPH authoring prompt")),
                            (
                                "messages",
                                Json::Arr(vec![Json::obj(vec![
                                    ("role", Json::s("user")),
                                    ("content", Json::obj(vec![("type", Json::s("text")), ("text", Json::s(msg))])),
                                ])]),
                            ),
                        ]),
                    )
                }
                "aleph_cad_design" => {
                    let part = args.get("part").and_then(|v| v.as_str()).unwrap_or("parametric bracket");
                    let msg = format!(
                        "Design a watertight Sculta-Pipe CAD `mesh` in ALEPH for: {}.\nUse `strict = true`, pipe transforms (`| align_z0()`), and verify with `aleph_cad_inspect` so WT=ok, FLIP=0, NM=0, B=0, and bed=FIT(256x256).\nPrimitives: box(w,d,h), round_box(w,d,h,r), cyl(r,h), sphere(r), hex_prism(r,h), gridfinity_bin(nx,ny,u), gear(teeth,mod,h), cable_clip(...), esp32_case(...).",
                        part
                    );
                    rpc_ok(
                        id,
                        Json::obj(vec![
                            ("description", Json::s("Sculta-Pipe CAD design prompt")),
                            (
                                "messages",
                                Json::Arr(vec![Json::obj(vec![
                                    ("role", Json::s("user")),
                                    ("content", Json::obj(vec![("type", Json::s("text")), ("text", Json::s(msg))])),
                                ])]),
                            ),
                        ]),
                    )
                }
                _ => rpc_error(id, -32602, &format!("Unknown prompt: {}", name)),
            }
        }
        other => rpc_error(id, -32601, &format!("Method not found: {}", other)),
    };
    Some(resp)
}

fn rpc_ok(id: Json, result: Json) -> Json {
    Json::obj(vec![("jsonrpc", Json::s("2.0")), ("id", id), ("result", result)])
}

fn rpc_error(id: Json, code: i64, msg: &str) -> Json {
    Json::obj(vec![
        ("jsonrpc", Json::s("2.0")),
        ("id", id),
        ("error", Json::obj(vec![("code", Json::Num(code as f64)), ("message", Json::s(msg))])),
    ])
}

/// Dispatch an MCP tool call directly in-process, validating arguments against the tool's
/// JSON Schema 2020-12 `inputSchema` and catching panics so one bad request never kills the server.
pub fn dispatch_tool(name: &str, args: &Json) -> (String, bool) {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !matches!(args, Json::Obj(_)) {
            return Err("tool arguments must be a JSON object".into());
        }
        if let Some(tools) = tools_list_json().as_arr() {
            let Some(def) = tools.iter().find(|t| t.get("name").and_then(|v| v.as_str()) == Some(name)) else {
                return Err(format!("unknown MCP tool '{}'", name));
            };
            if let Some(schema) = def.get("inputSchema") {
                crate::ai_runtime::validate_schema(args, schema)
                    .map_err(|e| format!("invalid arguments for '{}': {}", name, e))?;
            }
        }
        if let Json::Obj(entries) = args {
            for (k, v) in entries {
                if let Some(s) = v.as_str() {
                    if s.len() > MAX_TOOL_INPUT_BYTES {
                        return Err(format!(
                            "argument '{}' ({} bytes) exceeds {} byte limit",
                            k,
                            s.len(),
                            MAX_TOOL_INPUT_BYTES
                        ));
                    }
                }
            }
        }
        exec_tool(name, args)
    }));
    match outcome {
        Ok(Ok(text)) => (text, false),
        Ok(Err(err)) => (err, true),
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unexpected internal panic".to_string()
            };
            (format!("internal error (caught): {}", msg), true)
        }
    }
}

fn req_str<'a>(args: &'a Json, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(|v| v.as_str()).ok_or_else(|| format!("missing string argument '{}'", key))
}

fn opt_str_arr(args: &Json, key: &str) -> Result<Vec<String>, String> {
    let Some(v) = args.get(key) else {
        return Ok(Vec::new());
    };
    let arr = v.as_arr().ok_or_else(|| format!("argument '{}' must be an array of strings", key))?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let s = item
            .as_str()
            .ok_or_else(|| format!("argument '{}[{}]' must be a string", key, i))?;
        if s.len() > MAX_TOOL_INPUT_BYTES {
            return Err(format!("argument '{}[{}]' exceeds {} byte limit", key, i, MAX_TOOL_INPUT_BYTES));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

fn format_report(report: &types::VerificationReport, verbose: bool) -> String {
    let mut lines = Vec::new();
    for d in &report.diagnostics {
        lines.push(d.to_string());
    }
    if verbose {
        for p in &report.proofs {
            let tag = match p.status {
                ProofStatus::Proved => "PROVED  ",
                ProofStatus::Refuted => "REFUTED ",
                ProofStatus::Unproved => "UNPROVED",
            };
            lines.push(format!("[{}] {:<26} ({:<18}) {} — {}", tag, p.label, p.method, p.span, p.detail));
        }
    } else {
        for p in &report.proofs {
            if p.status == ProofStatus::Refuted || p.status == ProofStatus::Unproved {
                let tag = if p.status == ProofStatus::Refuted { "REFUTED " } else { "UNPROVED" };
                lines.push(format!("[{}] {} ({}) {} — {}", tag, p.label, p.method, p.span, p.detail));
            }
        }
    }
    lines.push(format!(
        "Verification summary: {} proved, {} refuted, {} unproved, {} diagnostics",
        report.proved_count(),
        report.refuted_count(),
        report.unproved_count(),
        report.diagnostics.len()
    ));
    lines.join("\n")
}

fn audit_text() -> String {
    let exe = env::current_exe().ok();
    let bytes = exe.as_ref().and_then(|p| fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let mb_dec = bytes as f64 / 1_000_000.0;
    let mut out = format!(
        "ALEPH v{} | binary: {} bytes ({:.2} KiB / {:.3} MiB / {:.3} MB decimal) | target: 10.00 MB ({}) | 0 external deps\n",
        SERVER_VERSION,
        bytes,
        bytes as f64 / 1024.0,
        mib,
        mb_dec,
        if mb_dec < 10.0 { "PASS" } else { "OVER" }
    );
    out.push_str(&format!("Math modules ({}):\n", math::engine_domains().len()));
    for (n, d) in math::engine_domains() {
        out.push_str(&format!("  - {:<13}: {}\n", n, d));
    }
    out.push_str(&format!("Logic modules ({}):\n", logic::engine_domains().len()));
    for (n, d) in logic::engine_domains() {
        out.push_str(&format!("  - {:<15}: {}\n", n, d));
    }
    out.push_str(&format!("Stdlib domains ({}):\n", stdlib::stdlib_domains().len()));
    for (n, d) in stdlib::stdlib_domains() {
        out.push_str(&format!("  - {:<12}: {}\n", n, d));
    }
    out.push_str(&format!("Emit targets: c, rust, wasm, wat, python, ts | Certs: @ALEPH-CERT-1\nShared IR: {} | AI codec: @ALC1 | MCP server: stdio JSON-RPC 2.0 (27 tools)", ir::IR_VERSION));
    out
}

fn resolve_sandboxed_out_dir(out_dir: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    if out_dir.trim().is_empty() {
        return Err("out_dir must not be empty".into());
    }
    let root_raw = match env::var("ALEPH_BUILD_ROOT") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => env::current_dir().map_err(|e| format!("failed to resolve cwd: {}", e))?,
    };
    fs::create_dir_all(&root_raw).map_err(|e| format!("invalid ALEPH_BUILD_ROOT: {}", e))?;
    let root = fs::canonicalize(&root_raw).map_err(|e| format!("failed to canonicalize build root: {}", e))?;

    let req_path = PathBuf::from(out_dir);
    if req_path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("out_dir must not contain '..' path traversal components".into());
    }

    let candidate = if req_path.is_absolute() {
        req_path
    } else {
        root.join(&req_path)
    };

    // Walk deepest existing ancestor to catch symlink escapes before create_dir_all
    let mut probe = candidate.as_path();
    while !probe.exists() {
        match probe.parent() {
            Some(p) if !p.as_os_str().is_empty() => probe = p,
            _ => return Err("out_dir escapes ALEPH_BUILD_ROOT".into()),
        }
    }
    let probe_canon = fs::canonicalize(probe).map_err(|e| format!("failed to canonicalize out_dir: {}", e))?;
    if !probe_canon.starts_with(&root) {
        return Err(format!("out_dir '{}' escapes sandbox root '{}'", out_dir, root.display()));
    }

    fs::create_dir_all(&candidate).map_err(|e| e.to_string())?;
    let final_canon = fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
    if !final_canon.starts_with(&root) {
        return Err(format!("out_dir '{}' escapes sandbox root '{}'", out_dir, root.display()));
    }
    Ok(final_canon)
}

pub(crate) fn write_artifact(path: &std::path::Path, data: &[u8], overwrite: bool) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing to write through symlink '{}'",
                path.display()
            ));
        }
        if !overwrite {
            return Err(format!(
                "refusing to overwrite existing file '{}' (pass overwrite: true to replace)",
                path.display()
            ));
        }
    }
    fs::write(path, data).map_err(|e| e.to_string())
}

fn exec_tool(name: &str, args: &Json) -> Result<String, String> {
    match name {
        "aleph_check" | "aleph_prove" => {
            let code = req_str(args, "code")?;
            let json_mode = args.get("json").and_then(|v| v.as_bool()).unwrap_or(false);
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let report = prover_ext::verify_program_parallel(&prog);
            let txt = if json_mode {
                agent::report_to_json(code, &report, Some(&prog)).stringify()
            } else {
                format_report(&report, name == "aleph_prove")
            };
            if report.has_errors() || report.unproved_count() > 0 {
                Err(txt)
            } else {
                Ok(txt)
            }
        }
        "aleph_emit" => {
            let target = req_str(args, "target")?;
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let report = prover_ext::verify_program_parallel(&prog);
            if report.has_errors() {
                return Err(format_report(&report, false));
            }
            match target {
                "c" => codegen::emit_c(&prog),
                "rust" | "rs" => codegen::emit_rust(&prog),
                "python" | "py" => codegen::emit_python(&prog),
                "ts" | "typescript" => codegen::emit_typescript(&prog),
                "wat" => codegen::emit_wat(&prog),
                "wasm" => {
                    let bytes = codegen::emit_wasm(&prog)?;
                    Ok(Json::obj(vec![
                        ("target", Json::s("wasm")),
                        ("bytes", Json::Num(bytes.len() as f64)),
                        ("base64", Json::s(stdlib::base64_encode(&bytes))),
                    ])
                    .stringify())
                }
                other => Err(format!("unknown emit target '{}' (expected c, rust, wasm, wat, python, ts)", other)),
            }
        }
        "aleph_infer" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let items = prover_ext::infer_contracts(&prog);
            let arr: Vec<Json> = items
                .iter()
                .map(|c| {
                    Json::obj(vec![
                        ("target", Json::s(&c.target)),
                        ("kind", Json::s(c.kind)),
                        ("formula", Json::s(&c.formula)),
                        ("method", Json::s(c.method)),
                        ("line", Json::Num(c.span.line as f64)),
                        ("col", Json::Num(c.span.col as f64)),
                    ])
                })
                .collect();
            Ok(Json::obj(vec![("inferred", Json::Arr(arr))]).stringify())
        }
        "aleph_cert" => {
            if let Some(cert_str) = args.get("cert").and_then(|v| v.as_str()) {
                let src_opt = args.get("code").and_then(|v| v.as_str());
                return prover_ext::verify_proof_certificate(cert_str, src_opt);
            }
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let report = prover_ext::verify_program_parallel(&prog);
            Ok(prover_ext::emit_proof_certificate(code, &report).stringify())
        }
        "aleph_refine" => {
            let code = req_str(args, "code")?;
            Ok(agent::refine_pipeline(code)?.stringify())
        }
        "aleph_fuzz" => {
            let code = req_str(args, "code")?;
            let fn_name = args.get("fn_name").and_then(|v| v.as_str());
            let iters = args
                .get("iters")
                .and_then(|v| v.as_f64())
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(1.0, MAX_FUZZ_ITERS as f64) as usize)
                .unwrap_or(64);
            Ok(agent::fuzz_program(code, fn_name, iters)?.stringify())
        }
        "aleph_search" => {
            let query = req_str(args, "query")?;
            let max_hits = args
                .get("max_hits")
                .and_then(|v| v.as_f64())
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(1.0, 200.0) as usize)
                .unwrap_or(50);
            Ok(agent::project_search(query, max_hits)?.stringify())
        }
        "aleph_effects" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let require_pure = opt_str_arr(args, "require_pure")?;
            let viols = crate::effects::check_require_pure(&prog, &require_pure);
            let vj: Vec<Json> = viols
                .iter()
                .map(|d| Json::obj(vec![("code", Json::s(d.code)), ("message", Json::s(&d.message))]))
                .collect();
            let body = Json::obj(vec![
                ("ok", Json::Bool(viols.is_empty())),
                ("effects", crate::effects::effects_to_json(&prog)),
                ("violations", Json::Arr(vj)),
            ])
            .stringify();
            if viols.is_empty() { Ok(body) } else { Err(body) }
        }
        "aleph_repl_eval" => {
            if args.get("lines").is_none() {
                return Err("missing array argument 'lines'".to_string());
            }
            let lines = opt_str_arr(args, "lines")?;
            if lines.len() > MAX_REPL_LINES {
                return Err(format!("repl lines count {} exceeds limit {}", lines.len(), MAX_REPL_LINES));
            }
            let total_bytes: usize = lines.iter().map(String::len).sum();
            if total_bytes > MAX_TOOL_INPUT_BYTES {
                return Err(format!("repl total input ({} bytes) exceeds {} byte limit", total_bytes, MAX_TOOL_INPUT_BYTES));
            }
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let out = crate::repl_lsp::eval_repl_lines(&refs);
            Ok(Json::obj(vec![("outputs", Json::Arr(out.into_iter().map(Json::s).collect()))]).stringify())
        }
        "aleph_lsp_hover" => {
            let code = req_str(args, "code")?;
            let line0 = args.get("line").and_then(|v| v.as_f64()).filter(|n| n.is_finite()).map(|n| n.max(0.0) as usize).unwrap_or(0);
            let col0 = args.get("col").and_then(|v| v.as_f64()).filter(|n| n.is_finite()).map(|n| n.max(0.0) as usize).unwrap_or(0);
            match crate::repl_lsp::lsp_hover_markdown(code, line0, col0) {
                Some(md) => Ok(md),
                None => Ok("no hover symbol at position".into()),
            }
        }
        "aleph_grammar" => Ok(crate::effects::GRAMMAR_CARD_V08.to_string()),
        "aleph_hole_fill" => {
            let code = req_str(args, "code")?;
            let hole = req_str(args, "hole")?;
            let expr = req_str(args, "expr")?;
            Ok(crate::ai_runtime::fill_hole_in_source(code, hole, expr)?.stringify())
        }
        "aleph_json_repair" => {
            let raw = req_str(args, "raw")?;
            Ok(crate::ai_runtime::json_repair(raw)?.stringify())
        }
        "aleph_ir_query" => {
            let code = req_str(args, "code")?;
            let op = req_str(args, "op")?;
            let arg = args.get("arg").and_then(|v| v.as_str());
            Ok(crate::ai_runtime::ir_query(code, op, arg)?.stringify())
        }
        "aleph_bundle" => {
            if let Some(bstr) = args.get("bundle").and_then(|v| v.as_str()) {
                return crate::ai_runtime::verify_portable_bundle(bstr);
            }
            let code = req_str(args, "code")?;
            Ok(crate::ai_runtime::emit_portable_bundle(code)?.stringify())
        }
        "aleph_stdlib" => {
            let op = req_str(args, "op")?;
            let str_args = opt_str_arr(args, "args")?;
            let mut argv = vec![op.to_string()];
            argv.extend(str_args);
            crate::exec_stdlib_string(&argv)
        }
        "aleph_run" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let report = types::verify_program(&prog);
            let mut out = vec![format_report(&report, false)];
            if report.has_errors() {
                return Err(format!("{}\nRefused to execute due to verification errors.", out.join("\n")));
            }
            let res = vm::run_program(&prog)?;
            for line in &res.outputs {
                out.push(line.clone());
            }
            if !matches!(res.value, vm::Value::Void) && res.outputs.is_empty() {
                out.push(format!("{}", res.value));
            }
            out.push(format!("VM finished in {} instructions.", res.instructions_executed));
            Ok(out.join("\n"))
        }
        "aleph_distill" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let d = prune::distill_program(&prog, code);
            let after = format_program(&d.distilled);
            Ok(format!(
                "Lines: {} -> {} ({:.1}% saved) | Bytes: {} -> {} | Est. tokens: {} -> {} ({:.1}% saved)\n---\n{}",
                d.lines_before, d.lines_after, d.line_savings_pct(),
                d.bytes_before, d.bytes_after,
                d.tokens_before, d.tokens_after, d.token_savings_pct(),
                after
            ))
        }
        "aleph_ir" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let rep = ir::optimize_and_validate(&ir::lower_program(&prog));
            let emitted = ir::emit_compact(&rep.optimized);
            let rt_ok = ir::parse_compact(&emitted)? == rep.optimized;
            let mut summary = format!(
                "IR1 summary: {} items | {} folded | {} bytes ({} -> ~{} est. tok) | roundtrip={} | cycles={} | logic_warnings={}",
                rep.optimized.items.len(), rep.folded_nodes, emitted.len(),
                estimate_tokens(code), estimate_tokens(&emitted), rt_ok,
                rep.scc_cycles.len(), rep.logic_warnings.len()
            );
            for w in &rep.logic_warnings {
                summary.push_str(&format!("\n[IR-LOGIC-WARN] {}", w));
            }
            for c in &rep.scc_cycles {
                summary.push_str(&format!("\n[IR-REC-SCC] {:?}", c));
            }
            Ok(format!("{}\n---\n{}", summary, emitted))
        }
        "aleph_pack" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let packed = pack_ai(&prog);
            Ok(format!(
                "Packed: {} -> {} bytes (~{} -> ~{} est. tok)\n---\n{}",
                code.len(), packed.len(), estimate_tokens(code), estimate_tokens(&packed), packed
            ))
        }
        "aleph_unpack" => {
            let packed = req_str(args, "packed")?;
            let prog = unpack_ai(packed)?;
            Ok(format_program(&prog))
        }
        "aleph_math" => {
            let op = req_str(args, "op")?;
            let str_args = opt_str_arr(args, "args")?;
            let mut argv = vec![op.to_string()];
            argv.extend(str_args);
            crate::exec_math_string(&argv)
        }
        "aleph_logic" => {
            let op = req_str(args, "op")?;
            let mut argv = vec![op.to_string()];
            if let Some(f) = args.get("formula").and_then(|v| v.as_str()) {
                argv.push(f.to_string());
            }
            crate::exec_logic_string(&argv)
        }
        "aleph_cad_inspect" => {
            let code = req_str(args, "code")?;
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let mut lines = Vec::new();
            let mut strict_fail = false;
            for item in &prog.items {
                if let Item::Domain(d) = item {
                    if d.kind == DomainKind::Mesh {
                        let mesh = domains::mesh3d::build_mesh(d);
                        let mr = mesh.inspect();
                        lines.push(format!("Inspect [mesh] \"{}\": {}", mesh.name, mr.summary_line()));
                        lines.push(format!(
                            "  BBox: ({:.2}, {:.2}, {:.2}) .. ({:.2}, {:.2}, {:.2}) {}",
                            mr.bbox_min.x, mr.bbox_min.z, mr.bbox_min.y,
                            mr.bbox_max.x, mr.bbox_max.z, mr.bbox_max.y,
                            mr.units
                        ));
                        if mesh.strict && (!mr.watertight || !mr.consistent_winding || !mr.bed_fit || !mr.warnings.is_empty()) {
                            strict_fail = true;
                        }
                    }
                }
            }
            if lines.is_empty() {
                return Ok("No `mesh` blocks found.".into());
            }
            if strict_fail { Err(lines.join("\n")) } else { Ok(lines.join("\n")) }
        }
        "aleph_build" => {
            let code = req_str(args, "code")?;
            let out_dir = req_str(args, "out_dir")?;
            let overwrite = args.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false);
            let prog = parser::parse(code).map_err(|d| d.to_string())?;
            let report = types::verify_program(&prog);
            if report.has_errors() {
                return Err(format_report(&report, false));
            }
            let base = resolve_sandboxed_out_dir(out_dir)?;
            let all_fns: Vec<crate::ast::FnDecl> = prog
                .items
                .iter()
                .filter_map(|it| match it {
                    Item::Fn(f) => Some(f.clone()),
                    _ => None,
                })
                .collect();
            let mut built = Vec::new();
            for item in &prog.items {
                if let Item::Domain(d) = item {
                    let slug = crate::slugify(&d.name);
                    match d.kind {
                        DomainKind::App | DomainKind::Web => {
                            let p = base.join(format!("{}.html", slug));
                            let html = domains::web::build_web_html_with_fns(d, &report, &all_fns);
                            write_artifact(&p, html.as_bytes(), overwrite)?;
                            built.push(format!("Built [{}] {}", d.kind.as_str(), p.display()));
                        }
                        DomainKind::Game => {
                            let p = base.join(format!("{}.html", slug));
                            let html = domains::game::build_game_html(d, &report);
                            write_artifact(&p, html.as_bytes(), overwrite)?;
                            built.push(format!("Built [game] {}", p.display()));
                        }
                        DomainKind::Mesh => {
                            let mesh = domains::mesh3d::build_mesh(d);
                            let mr = mesh.inspect();
                            if mesh.strict && (!mr.watertight || !mr.consistent_winding || !mr.bed_fit || !mr.warnings.is_empty()) {
                                return Err(format!("strict CAD rejected '{}': {}", mesh.name, mr.summary_line()));
                            }
                            if mr.tris == 0 {
                                return Err(format!("mesh '{}' produced 0 triangles: {}", mesh.name, mr.summary_line()));
                            }
                            write_artifact(&base.join(format!("{}.obj", slug)), mesh.to_obj().as_bytes(), overwrite)?;
                            write_artifact(&base.join(format!("{}.stl", slug)), &mesh.to_stl_binary(), overwrite)?;
                            write_artifact(&base.join(format!("{}.3mf", slug)), &domains::cad_export::export_3mf(&mesh), overwrite)?;
                            write_artifact(&base.join(format!("{}.step", slug)), domains::cad_export::export_step_faceted(&mesh).as_bytes(), overwrite)?;
                            write_artifact(&base.join(format!("{}_blueprint.svg", slug)), domains::cad_export::export_blueprint_svg(&mesh, &mr).as_bytes(), overwrite)?;
                            write_artifact(&base.join(format!("{}_3d.html", slug)), mesh.to_viewer_html(&report, &mr).as_bytes(), overwrite)?;
                            built.push(format!("Built [mesh/CAD] {} ({})", mesh.name, mr.summary_line()));
                        }
                        DomainKind::Video => {
                            let spec = domains::video::parse_video(d);
                            write_artifact(&base.join(format!("{}.gif", slug)), &domains::video::render_gif(&spec), overwrite)?;
                            write_artifact(&base.join(format!("{}.wav", slug)), &domains::video::render_wav(&spec), overwrite)?;
                            write_artifact(&base.join(format!("{}_studio.html", slug)), domains::video::build_video_editor_html(&spec, &report).as_bytes(), overwrite)?;
                            built.push(format!("Built [video] {} (.gif/.wav/_studio.html)", slug));
                        }
                    }
                }
            }
            if built.is_empty() { Ok("No domain blocks found.".into()) } else { Ok(built.join("\n")) }
        }
        "aleph_audit" => Ok(audit_text()),
        other => Err(format!("unknown MCP tool '{}'", other)),
    }
}
