# ALEPH Phase 9 — Independent Audit, Benchmarks & v0.9 Roadmap

Branch: `feat/v0.8.0-phase9` (branched from `feat/v0.8.0-phase8` @ `3b2ec0b`; `main` untouched @ `0aefe36`).
Date: 2026-12-28 (UTC `05:30Z`).

## 1. Findings Fixed in Phase 9

| # | Severity | Component | Finding | Fix & Test (`src/tests_phase9.rs`) |
|---|---|---|---|---|
| 1 | **Critical** | `fill_hole_in_source` (`src/ai_runtime.rs`) | Unchecked replacement `x } fn evil() { return 1` broke out of the hole slot and passed verification as `ok: true`. | Added `validate_hole_replacement_expr` enforcing balanced delimiters outside strings and single-statement probe parse (`p9_hole_fill_blocks_code_injection_and_preserves_utf8`). |
| 2 | **Critical** | `@ALEPH-BUNDLE-1` (`src/ai_runtime.rs`) | `effects` and `inferred_contracts` were not bound into `bundle_sha256` and not recomputed from `source`; flipping `["io"]` → `["pure"]` returned `BUNDLE_VALID`. | Switched to length-prefixed SHA-256 framing over all 6 fields and recomputed `effects`, `alc1`, `ir1`, and `inferred_contracts` from `source` during `verify_portable_bundle` (`p9_bundle_and_cert_trust_boundaries`). |
| 3 | **High** | `@ALEPH-BUNDLE-1` (`src/ai_runtime.rs`) | A bundle carrying a refuted theorem (`refuted=1`) returned `BUNDLE_VALID` (`exit 0`). | Rejects bundles with `refuted > 0`, `unproved > 0`, or `diagnostics_count > 0` (`BUNDLE_REJECTED`). |
| 4 | **High** | `json_repair` (`src/ai_runtime.rs`) | Closing smart quote `”` wasn't handled inside `in_dq`; trailing prose after balanced root failed; bare smart-quote structural input (`“a”: 1`) collapsed to a JSON string. | Handled `“`/`”` in both states, added `trim_trailing_prose` (preserving extra closing braces so `{"a": 1}}}` stays rejected), and rejected bare-string collapse when input had structural punctuation (`p9_json_repair_smart_quotes_prose_and_strictness`). |
| 5 | **High** | `@ALEPH-CERT-1` (`src/prover_ext.rs`) | Top-level `proved`/`refuted`/`unproved` counts weren't checked against recomputed obligations. | Enforced exact match against recomputed counts (`p9_bundle_and_cert_trust_boundaries`). |
| 6 | **Medium** | `validate_schema` (`src/ai_runtime.rs`) | Ignored `additional: false` / `additionalProperties: false`, silently ignored malformed `required`/`min`/non-object schemas, and lacked recursion depth cap. | Added strict schema field type validation, `additional`/`additionalProperties`, and `MAX_SCHEMA_DEPTH = 64` (`p9_validate_schema_strictness_and_depth_cap`). |
| 7 | **Medium** | `AgentContext` (`src/ai_runtime.rs`) | Unbounded entry count/bytes, key tokens excluded from budget, and `max_tokens` silently raised to `16`. | Enforced `MAX_CTX_ENTRIES = 1024`, `MAX_CTX_BYTES = 1 MiB`, key+value token counting, and `max_tokens.max(1)` (`p9_context_isolation_accounting_caps_and_tool_call_honesty`). |
| 8 | **Medium** | `tool_call` (`src/vm_stdlib.rs`) | Accepted arbitrary/empty tool names and did not distinguish validation from execution. | Enforced ASCII identifier tool names (`<= 64` chars) and returned `"executed": false` explicitly. |

## 2. Schema Parity Check
- `aleph mcp --tools-json` = **27 tools**, matching `plugin/schemas/mcp_tools.json` (27), `openai_tools.json` (27), `anthropic_tools.json` (27), and `gemini_tools.json` (27) in exact order.
- `plugin/schemas/openapi.json` has **29 routes** (all 27 tool endpoints + `/health` + `/tools`).
- Every tool's `inputSchema.required` entries exist in `inputSchema.properties`.

## 3. Reproducible Benchmark Results

Command:
```bash
cargo test --quiet && cargo build --release && python3 bench/bench_agent_v09.py
```
Raw output: [`bench/results_phase9.json`](../bench/results_phase9.json).

- **Binary footprint:** **`1,892,344 bytes`** (`1.892 MB` decimal / `1.805 MiB`, **`18.9%`** of `10.00 MB` budget), **`0` external crates**.
- **Tests:** **`70 passed; 0 failed`** (`1.70s`, zero compiler warnings).
- **End-to-end subprocess check latency:**
  - `aleph check --json` (types + SI units + proofs + effects): **`2.90 ms` median** (`3.03 ms` p95, 15 runs)
  - `aleph effects --json --require-pure`: **`2.77 ms` median** (`2.87 ms` p95, 15 runs)
  - `python3 -m py_compile` (syntax only): **`54.19 ms` median** (`55.47 ms` p95, 15 runs)
  - `gcc -std=c11 -O2` (native compile): **`65.73 ms` median** (`70.19 ms` p95, 9 runs)
  - `rustc --edition=2021 -O` (native compile): **`130.81 ms` median** (`134.48 ms` p95, 5 runs)
- **JSON repair (12 fixtures):** `aleph json-repair` repaired **`8/8`** malformed LLM fixtures (vs `0/8` strict `json.loads`) and strictly rejected **`4/4`** invalid fixtures (matching `4/4` strict `json.loads`).
- **Tool-call validation (8 cases):** ALEPH **`8/8`** in `3.22 ms` vs naive required-key dict check **`2/8`**.
- **Hole-fill loop (5 cases):** **`5/5`** matched expected (`2.84 ms` median), blocking brace-escape injection.
- **Bundle & cert tamper detection (6 attacks):** ALEPH detected **`6/6`** vs source-only SHA-256 baseline **`1/6`** (`emit`: `2.78 ms`, `verify`: `2.79 ms`).
- **Context memory budget:** 20 oversized entries (`max_tokens=32`) → evicted `18`, **`30 <= 32` tokens**.

### Limitations & Unresolved Risks
- Subprocess timings include process spawn; warm MCP stdio avoids spawn overhead.
- `py_compile` checks syntax only; `gcc`/`rustc` emit native binaries (workloads are not apples-to-apples).
- `json_repair` uses 12 hand-crafted fixtures, not a large in-the-wild LLM trace corpus; ambiguous inputs (e.g., prose containing `{` before a real JSON array) still require caller-side framing.
- No live external LLM accuracy benchmark was run (no API key configured in this VM).
- `tool_call` only validates schemas/names (`executed: false`); actual host execution/sandboxing stays outside the VM.
- `@ALEPH-CERT-1` `payload` still uses `|`-delimited hashing internally; migrating to length-prefixed framing should be a coordinated `@ALEPH-CERT-2` bump to preserve compatibility.
- Crosswalk scheduled triggers (`*/15`) still hit VM-level DNS failures (`curl: (6)`); interactive turns resolve in ~`3 ms`.
- GitHub `git push` remains blocked (`HTTP 403` on scoped token, owner task `#m1q43d`).

## 4. Verified Repo Facts vs Prior Claims & Reconciliation

- **Public GitHub `main`:** `0aefe36904a11af019e0b868f635260f0f77fe51` (`v0.7.0`, Dec 25, 2026; 51 tests, 19 MCP tools, `1,455,656 bytes`, `0` crates). **Unmodified.**
- **Local verified `feat/v0.8.0-phase9` (`c685e1e`):** Confirmed `70 passed; 0 failed`, `1,892,344 bytes`, `0` external crates (`cargo tree`), `27` MCP tools, clean ancestry from `0aefe36` (`phase1..phase9`). Still **local-only** because `git push` returns `HTTP 403` (`#m1q43d`).
- **Measured module coupling on `c685e1e`:** Static `crate::` scan found four real cycles (`types <-> prover`, `vm <-> vm_stdlib`, `vm -> vm_stdlib -> ai_runtime -> agent -> vm`, and `agent -> repl_lsp -> mcp -> agent` / `repl_lsp <-> mcp`). See [`docs/ARCHITECTURE_V09.md`](ARCHITECTURE_V09.md) for the target strict DAG layering.
- **Sibling hardening branch:** `feat/v0.8.0-phase10` (`6cd2dbb`) implements MCP/JSON-Schema-2020-12/symlink/WASM-1.0 hardening (documented in `docs/PHASE10_EVIDENCE_AND_BOUNDARIES.md` on that branch).

## 5. Prioritized v0.9 Roadmap (aligned with [`docs/ARCHITECTURE_V09.md`](ARCHITECTURE_V09.md))

*All items preserve `0` external crates and `< 10.00 MB` binary target; CERT-2, host dispatch, dependency additions, and `main` merges await explicit owner approval.*

1. **P0 — Reconcile Phase 10 Hardening & Break Module Cycles (est. +5–15 KB):** Extract `hir.rs`/`gates.rs`, break `agent/repl_lsp/mcp/vm` cycles via narrow traits/shared types, and add automated dependency-boundary tests.
2. **P0 — `@ALEPH-CERT-2` Canonical Framing & Optional Signing (est. +15–25 KB; *owner approval*):** Length-prefixed framing over all fields (incl. compiler version/options), independent source/IR recomputation, explicit distinction between integrity (SHA-256) and trusted identity (pinned key ring).
3. **P0 — WASM 1.0 Checked `i64` & `assert` Traps (est. +3–8 KB):** Emit checked arithmetic traps and `unreachable` for `Stmt::Assert` before considering opt-in Core 3.0 GC (`--wasm-profile=3.0-gc`).
4. **P1 — Capability-Gated Tool Registry (est. +20 KB; *owner approval*):** Separate `tool_registry.rs` with declared capabilities, dry-run default (`executed: false`), host consent gate, and audit log.
5. **P1 — Live Multi-Model Agent Benchmark & C11 Parity (est. +30–40 KB):** Run live `pass@1` benchmark (once API runner/key is provided); lower `Option`/`Result`/`list`/`match` to C11; add prover/math wall-clock timeout.
6. **P2 — Checkpoints, Incremental LSP, Opt-in WASM 3.0 GC & Release Cut (`v0.9.0`):** Sandboxed `AgentContext` checkpoints (`ALEPH_FS_ROOT`), LSP `didChange`/`codeAction`, benchmark Rust `1.101+` `#[optimize]` (once VM upgrades from `1.100.0`), and bump version on owner merge to `main`.

