# ALEPH Phase 10 — Verifiable Evidence Report, MCP Threat Model & WASM 1.0 vs Core 3.0 Gap Matrix

> **Purpose:** Deliverable for Crosswalk directive `#q7le5t` reconciling **public GitHub `main`** (`0aefe36`, v0.7.0) with **local feature branches `feat/v0.8.0-phase1..10`** (`v0.8.0-dev`), documenting adversarial MCP/JSON-Schema/symlink/WASM boundary hardening, and reporting reproducible benchmarks and unresolved risks.

---

## 1. Public `main` vs Local Feature Branch Reconciliation

Public GitHub `main` has **NOT** been modified and currently remains at **`v0.7.0`** because `git push` from this VM returns **`HTTP 403`** (`remote: Permission to aswathrio2012thegoat-png/aleph.git denied to aswathrio2012thegoat-png.`), tracked under owner task `#m1q43d`. All Phase 1–10 claims are **local-branch evidence only** until the owner pushes them.

| Artifact / Metric | Public GitHub `main` (`0aefe36`) | Local `feat/v0.8.0-phase10` (`v0.8.0-dev`) |
| --- | --- | --- |
| Commit SHA | `0aefe36904a11af019e0b868f635260f0f77fe51` (2026-12-25) | Branch tip created from `c685e1e` (2026-12-28) |
| `Cargo.toml` version | `0.7.0` | `0.7.0` (deferred bump until merge to `main`) |
| External Rust crates | `0` (`[dependencies]` empty) | `0` (`cargo tree` → `aleph v0.7.0` only) |
| `cargo test --all-targets` | 51 passed (historical README claim on `main`) | **`74 passed; 0 failed; 0 ignored`** (`1.68s`, zero warnings) |
| Release binary bytes | `1,455,656` (1.456 MB decimal) | **`1,910,504`** (`1,865.73 KiB` / `1.822 MiB` / `1.911 MB` dec = **`19.1%`** of `10.00 MB`) |
| Release binary SHA-256 | N/A (not rebuilt from `main` here) | `ca32531dce3df947a681cdad05f4b5922db776fa51fbb15ca1133a7fdf017584` |
| MCP tools / resources | 19 tools / 3 resources | **27 tools / 4 resources / 2 prompts** (2020-12 strict schemas) |
| `main..c685e1e` diffstat | — | `33 files changed, 9389 insertions(+), 410 deletions(-)` (before Phase 10 commit) |
| Push status | Live on GitHub | **Blocked (`HTTP 403`, owner task `#m1q43d`)** |

### Complete Local Branch Stack (Ancestry)

```text
0aefe36 main               (2026-12-25) v0.7.0 upstream baseline
77ceff3 feat/v0.8.0-phase1 (2026-12-27) structs, enums, exhaustive match, Option/Result/?, maps, tuples, UFCS, sandboxed imports
f6a2e8b feat/v0.8.0-phase2 (2026-12-27) all 12 stdlib domains wired into VM handles (MAX_HANDLES = 4096)
9440494 feat/v0.8.0-phase3 (2026-12-27) codegen parity (Rust/Python/TS/C) + WASM linear memory strings/lists/traps
b556661 feat/v0.8.0-phase4 (2026-12-27) relational/branch-split prover inference, aleph repl, stdio aleph lsp
e44c5ac feat/v0.8.0-phase5 (2026-12-27) static transitive effects (E218), grammar card, hole scan, LSP hover, 23 MCP tools
1d3e664 feat/v0.8.0-phase6 (2026-12-27) C11 struct/enum/match codegen, effect-aware IR1, 12-cat v0.8 corpus
495d47f feat/v0.8.0-phase7 (2026-12-27) 23-tool plugin schemas + datasets/verified_corpus_v08.jsonl (72 records)
3b2ec0b feat/v0.8.0-phase8 (2026-12-27) agent effect, ctx_*, schema tool_call, json_repair, fill, ir-query, @ALEPH-BUNDLE-1, 27 MCP tools
c685e1e feat/v0.8.0-phase9 (2026-12-28) fixed 8 Phase 8 audit bugs, tests_phase9.rs, bench_agent_v09.py, v0.9 roadmap
HEAD    feat/v0.8.0-phase10 (2026-12-28) MCP/Schema 2020-12/symlink/WASM boundary hardening, tests_phase10.rs, this report
```

### Reproducible Verification Commands (Local)

```bash
rustc --version && cargo --version && node --version
# rustc 1.100.0 (0ef1bc386 2026-11-09), cargo 1.100.0 (3acc79c0c 2026-11-05), node v22.23.5
cargo tree
# aleph v0.7.0 (/home/antigravity/aswathrio2012thegoat-png/aleph)
cargo test --all-targets
# test result: ok. 74 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.68s
cargo build --release
stat -c "%s %n" target/release/aleph && sha256sum target/release/aleph
# 1910504 target/release/aleph
# ca32531dce3df947a681cdad05f4b5922db776fa51fbb15ca1133a7fdf017584  target/release/aleph
./target/release/aleph audit
python3 plugin/adapters/generate_schemas.py
python3 bench/bench_agent_v09.py
```

### Live v0.8 Smoke Checks Executed

- `./target/release/aleph spec | head -n 5` → `# ALEPH v0.8.0 Compact Grammar Card (Zero-Dep, <2 MB)` (modules, structs, enums).
- `./target/release/aleph json-repair '```json\n{a: 1, b: [2, 3,],}\n```'` → `{"a":1,"b":[2,3]}`.
- Schema parity check → `SCHEMA_PARITY_OK: 27/27 exact ordered match + 2020-12 + additionalProperties:false | openapi paths: 29`.
- `p10_mcp_schema_2020_12_and_rpc_boundaries` → live `aleph mcp` subprocess rejects a `> 4 MiB` stdin line with `-32600` (`byte limit`) and stays alive to answer a subsequent `ping` (`id: 99`).
- `p10_wasm_linear_memory_traps_and_node_verification` → real Node.js `v22.23.5` `WebAssembly.instantiate` passes UTF-8 multibyte, `memory.grow(16)` rejection, all 8 forged pointer traps (`null`, string fat ptr, unaligned `17`, unallocated `60000`), heap exhaustion trap preserving offset-0 string bytes, and post-exhaustion `65536` trap (`P10_WASM_OK`).

---

## 2. Phase 10 Hardening Fixes Found During Audit

| # | Severity | Component | Defect Found | Fix Applied | Regression Test |
| --- | --- | --- | --- | --- | --- |
| 1 | High | `src/mcp.rs` | `stdin.lock().lines()` read unbounded line sizes (OOM DoS) | `read_line_capped()` drains oversized lines above `MAX_MCP_LINE_BYTES = 4 MiB` and returns `-32600` | `p10_mcp_schema_2020_12_and_rpc_boundaries` |
| 2 | High | `src/agent.rs` | `project_search` used `p.is_dir()`/`p.is_file()`, following symlinks outside `ALEPH_FS_ROOT` | Uses `ent.file_type()`, skips symlinks, and checks `fs::canonicalize().starts_with(root)` | `p10_symlink_sandbox_search_and_build_overwrite` |
| 3 | High | `src/mcp.rs` | `write_artifact` checked `path.exists()`, allowing `overwrite: true` to write through a symlink outside `ALEPH_BUILD_ROOT` | Checks `fs::symlink_metadata(path)` and refuses symlinks unconditionally | `p10_symlink_sandbox_search_and_build_overwrite` |
| 4 | High | `src/ai_runtime.rs` | `validate_schema` silently ignored unknown `$schema` drafts and unsupported 2020-12 keywords (`$ref`, `pattern`, `allOf`, `oneOf`, etc.) — fail-open | Enforces `$schema` omitted or `2020-12`; implements `minimum`/`maximum`/`minLength`/`maxLength`/`minItems`/`maxItems`/`enum`/`const`; deterministically rejects unsupported keywords | `p10_json_schema_2020_12_dialect_and_fail_closed` |
| 5 | High | `src/codegen.rs` | WASM `ExprKind::List` had no `$heap` wraparound/OOM trap; huge literal could wrap `i32` and corrupt offset-0 string table | Caps list literals (`4096`), caps memory (`1..=16` pages = 1 MiB, dynamically sized to data section), adds runtime `new_heap < old_heap \|\| new_heap > (memory.size << 16)` `unreachable` trap | `p10_wasm_linear_memory_traps_and_node_verification` |
| 6 | High | `src/codegen.rs` | WASM `Index`, `Assign[index]`, and `len()` accepted forged `i64` pointers (null, string fat ptr, unaligned, unallocated) and could read/corrupt offset-0 strings | Added immutable global #1 `$heap_base` + `wasm_emit_ptr_guard` trapping if `p < $heap_base \|\| p >= $heap \|\| (p & 7) != 0`; added `MAX_WASM_LIST_IDX` bound | `p10_wasm_linear_memory_traps_and_node_verification` |
| 7 | Medium | `src/mcp.rs` | `handle_jsonrpc_line` had no batch cap, accepted non-object `params`/`arguments`, and `dispatch_tool` didn't validate against tool `inputSchema` or cap arg byte sizes/`iters`/`lines` | Enforces `MAX_MCP_BATCH=64`, `-32602` on bad `params`/`arguments`/`name`, `$schema: 2020-12` + `additionalProperties: false` validated in `dispatch_tool`, `MAX_TOOL_INPUT_BYTES=1 MiB`, `MAX_REPL_LINES=256`, `MAX_FUZZ_ITERS=10_000`, strict `opt_str_arr` | `p10_mcp_schema_2020_12_and_rpc_boundaries` |
| 8 | Medium | `src/codegen.rs` | `NamedCall` used `.zip()`, silently dropping extra args / underflowing WASM stack on arity mismatch | Explicit `if args.len() != ps.len() { return Err(...); }` | `p10_wasm_linear_memory_traps_and_node_verification` |

*Also updated stale `src/mcp.rs` `instructions` string (`23 MCP tools` → `27 MCP tools`, noting `Cargo.toml 0.7.0` and untrusted tool metadata), `CHANGELOG.md`, `README.md`, and regenerated all 5 `plugin/schemas/*.json`.*

---

## 3. MCP Security Threat Model & JSON Schema 2020-12 Parity

Evaluated against the MCP `2026-07-28` specification & security guidance referenced in `#q7le5t` (note: ALEPH's `SUPPORTED_VERSIONS` remains honestly **`["2025-03-26", "2024-11-05"]`** because OAuth, Streamable HTTP transport, `structuredContent`, and interactive consent UI are not yet implemented in Rust stdio mode).

| Threat / MCP Control | Status | ALEPH Boundary & Mechanism | Residual Risk / Gap |
| --- | --- | --- | --- |
| Schema dialect parity (`2020-12` default) | **Mitigated (subset)** | All 27 tools emit `$schema: "https://json-schema.org/draft/2020-12/schema"` and `additionalProperties: false`. `validate_schema` accepts omitted/`2020-12`, supports `type`, `required`, `properties`, `items`, `additionalProperties`/`additional`, `minimum`/`maximum`/`min`/`max`, `minLength`/`maxLength`/`min_len`/`max_len`, `minItems`/`maxItems`, `enum`, `const`, and safe annotations. Unknown validation keywords (`$ref`, `$defs`, `pattern`, `allOf`, `anyOf`, `oneOf`, `not`, `exclusiveMinimum`, `multipleOf`, `uniqueItems`, etc.) **fail closed**. | Clients sending valid full 2020-12 schemas using `$ref`/`pattern`/`oneOf` will be rejected rather than executed. |
| Untrusted tool arguments & DoS | **Mitigated** | `dispatch_tool` validates every call against its `inputSchema` + `catch_unwind`; 4 MiB stdio line cap; 64-item RPC batch cap; 1 MiB arg cap; 256 REPL line cap; `iters <= 10,000`; `ALEPH_MAX_STEPS = 10,000,000` in VM. | No wall-clock timeout around `prover_ext` or `math` ops (e.g. pathological SAT/factorization inputs). |
| Untrusted tool descriptions / annotations | **Documented** | `initialize.instructions` explicitly notes tool metadata is untrusted; `tool_call` in VM enforces tool-name ASCII rules and returns `"executed": false` (never executes arbitrary host actions). | Host MCP client still decides whether to trust ALEPH's tool descriptions. |
| Filesystem sandboxing / confused deputy | **Mitigated (local)** | `aleph_search` and `aleph_build` enforce `ALEPH_FS_ROOT` / `ALEPH_BUILD_ROOT`, reject `..`, skip symlinks, verify `canonicalize().starts_with(root)`, and refuse writing through symlinks even when `overwrite: true`. | TOCTOU race between `symlink_metadata` and `fs::write` remains theoretically possible under a concurrent local attacker writing inside `ALEPH_BUILD_ROOT`. |
| Consent, explicit auth & session binding | **Partial / Host-delegated** | Local stdio server has no network listener (uses host process boundary). Optional Python HTTP adapter (`plugin/adapters/aleph_plugin.py`) enforces `Host`/`Origin`/Bearer token/2 MB cap. | Stdio server relies on the MCP host for user consent prompts before calling `aleph_build` or `aleph_run`; no per-session capability tokens yet (tracked for v0.9 P1). |
| Bundle / certificate tamper & trust | **Mitigated (integrity)** | `@ALEPH-BUNDLE-1` binds all 6 fields via length-prefixed SHA-256 and recomputes `effects`/`alc1`/`ir1`/`inferred_contracts`; rejects refuted/unproved/erroring bundles; `@ALEPH-CERT-1` verifies counts. | Integrity only (SHA-256), **not** public-key authenticated provenance (no Ed25519 signature yet — v0.9 roadmap). |
| Context isolation (`ctx_*`) | **Mitigated (per VM run)** | Each `RuntimeHandles` arena is scoped to one VM execution; `MAX_CTX_ENTRIES=1024`, `MAX_CTX_BYTES=1 MiB`, key+value token accounting, exact `max_tokens.max(1)`. | No cross-tenant encryption or persistent memory store. |

---

## 4. WebAssembly 1.0 Subset vs Core 3.0 Compatibility Gap Matrix

ALEPH intentionally targets **WebAssembly 1.0 Core** (binary magic `\0asm` v1) for maximal runtime portability (Node, browsers, Wasmtime, Wasmer, embedded hosts) and minimal codegen size (~550 LOC, zero deps).

| Feature / Proposal | WASM 1.0 (ALEPH Target) | WASM Core 3.0 (2026-12-11) | ALEPH Status & Gap |
| --- | --- | --- | --- |
| `i64` / `f64` scalar ops, `if`, `while`, `for`, recursion | Core | Core | **Supported** (with arity check) |
| Linear memory (`memory` export), bump `$heap`, `$heap_base` | Core | Core (Memory64 optional) | **Supported** (`1..=16` pages = 1 MiB, runtime wraparound/OOM traps; 32-bit `i32` addressing only) |
| Strings (interned UTF-8 fat ptr `(off<<32)\|len`) | Data section | Core | **Supported** (static literals only; no runtime concat/heap GC) |
| Lists (`[e0, ...]`, index read/write, `len()`) | Linear memory | Core | **Supported** (bounds + pointer/alignment traps; max 4096 literal elems; no dynamic `push`/reclaim) |
| `struct`, `enum`, `match`, `Option`, `Result`, `map`, tuples | Emulated via linear memory | GC proposal (typed structs/arrays) | **Unsupported (errors cleanly)** — C11/Rust/Python/TS support these; WASM 3.0 GC would avoid manual linear-memory layouts |
| Tail calls (`return_call`) | No | Standardized | **Not emitted** — deep recursion consumes host call stack |
| Exception handling (`try_table`) / `Result` `?` | No | Standardized | **Not emitted** — only traps (`unreachable`) |
| Multiple memories | No | Standardized | **Not needed** (single bounded memory) |
| `i64` / `f64` checked overflow traps | Emulated | Core | **Gap** — integer `+`/`-`/`*` currently wrap modulo `2^64` (unlike C11/Rust/VM checked `i64`!) |
| `Stmt::Out` / `Stmt::Assert` | Imports / traps | Core | **Known no-op** in pure WASM module (no WASI import table yet) |
| WASI preview 2 / Component Model | No | Separate spec | **Out of scope** (keeps binary self-contained with zero imports) |
| Relaxed SIMD / Threads / Memory64 | No | Standardized / ext | **Out of scope** for v0.8/v0.9 |

**Recommendation:** Keep WASM 1.0 as the default portable target in v0.9. Prioritize **checked `i64` arithmetic traps + `Stmt::Assert` trap emission** before evaluating opt-in WASM 3.0 GC (`struct`/`enum`) or `return_call`.

---

## 5. Rust Release Profile Benchmark (`opt-level`)

**Toolchain note:** This VM runs **`rustc 1.100.0 (0ef1bc386 2026-11-09)`**, NOT Rust `1.101.0` (2026-12-24). Per-item `#[optimize(size|speed)]` stabilized in 1.101.0 cannot be tested or enabled here without upgrading the host toolchain.

All three profiles use `lto = true`, `codegen-units = 1`, `strip = true` (`Cargo.toml` kept unchanged at `opt-level = "z"` for reproducibility; alternatives built via `CARGO_TARGET_DIR` + `--config`):

| Profile | Binary Bytes | Decimal MB | `%` of 10 MB | Clean Build (s) | `fib(25)` VM Med (ms, n=5) | `check --json` Med (ms, n=5) |
| --- | --- | --- | --- | --- | --- | --- |
| `opt-level = "z"` *(current)* | `1,910,504` | `1.911` | `19.1%` | N/A (cached) | `92.59` | `2.78` |
| `opt-level = "s"` | `2,107,536` | `2.108` | `21.1%` | `45.78` | `78.86` (`1.17x` faster) | `2.78` |
| `opt-level = 3` | `2,598,984` | `2.599` | `26.0%` | `55.45` | **`49.91` (`1.86x` faster)** | `2.71` |

*Decision deferred to owner/project lead:* Switching to `opt-level = 3` trades `+688 KB` (`+36%`, still `26.0%` of the 10 MB cap) for `1.86x` faster VM execution while keeping startup/check latency ~`2.7 ms`. Keeping `"z"` until Rust `1.101+` allows selective `#[optimize(speed)]` on `src/vm.rs` only.

---

## 6. Phase 10 Agent Benchmark Snapshot (`bench/results_phase10.json`)

Measured against `target/release/aleph` (`1,910,504 bytes`, `0` external crates):

- Cold subprocess `aleph check --json`: **`2.92 ms`** med (`3.01 ms` p95) | `aleph effects --json --require-pure`: **`2.81 ms`** med.
- Baselines (different scope — see limitations): `py_compile` (syntax only) `54.94 ms` med | `gcc -O2` (native compile) `64.49 ms` med | `rustc -O` (native compile) `136.50 ms` med.
- `json_repair`: **`8/8`** repaired (vs `0/8` `json.loads`), **`4/4`** invalid strictly rejected.
- `tool_call` schema validation: **`8/8`** correct (`3.75 ms` total, vs `2/8` naive dict check).
- `aleph fill` loop: **`5/5`** matched expected (`2.99 ms` med, brace injection blocked).
- Bundle/cert tamper suite: **`6/6`** attacks detected (vs `1/6` source-SHA256-only; emit `2.87 ms`, verify `2.79 ms`).
- `AgentContext` budget: 20 oversized entries (`max_tokens=32`) → 18 evicted, `30 ≤ 32` tokens.

---

## 7. Unresolved Risks & Honest Limitations

1. **Public GitHub out of sync (`#m1q43d`):** Remote pushes return `HTTP 403`; public `main` stays at `0aefe36` (`v0.7.0`).
2. **Scheduled cron DNS failures:** Unattended trigger firings fail resolving `mcp.crosswalk.to` (`curl: (6)`), while interactive turns succeed in ~`3 ms`.
3. **No live LLM `pass@1` benchmark:** No model API key exists in this VM; `json_repair` uses 12 hand-crafted fixtures, not large-scale in-the-wild LLM output.
4. **WASM `i64` wrapping & `assert` no-op:** WASM 1.0 backend wraps integer overflow and ignores `assert`/`out` statements.
5. **No prover/math wall-clock timeout** and **no Ed25519 signing / MCP consent UI / OAuth** yet.
6. **Rust `1.100.0` host toolchain:** `#[optimize]` (1.101.0) is not available locally.
