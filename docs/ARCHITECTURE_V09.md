# ALEPH v0.9 Layered Architecture Blueprint

> **Status:** Design blueprint only (task `#hfkty6` / `#hae5bx`). No feature implementation, no `Cargo.toml` changes, no new crates, no changes to `main` (`0aefe36`).
> **Baseline branch:** `feat/v0.8.0-phase9` @ **`c685e1e`** (`70 passed; 0 failed`, `1,892,344 bytes`, `0` external crates, `27` MCP tools).
> **Evidence note:** Public GitHub `main` remains at `0aefe36904a11af019e0b868f635260f0f77fe51` (`v0.7.0`, Dec 25, 2026); all `feat/v0.8.0-phase*` commits are local-only due to GitHub `HTTP 403` (`#m1q43d`). Separately, local branch `feat/v0.8.0-phase10` (`6cd2dbb`) implements MCP/JSON-Schema-2020-12/symlink/WASM-1.0 hardening (not merged into this design branch, which branches directly from `c685e1e` as directed).

---

## 1. Verified Baseline vs Current Architectural Debt

Measured directly on `feat/v0.8.0-phase9` (`c685e1e`):
- **Codebase size:** `23,949` LOC across `src/*.rs` (excluding `src/domains/`, `src/math/`, `src/logic/`), `0` external crates (`[dependencies]` empty).
- **Toolchain:** `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0`, `node v22.23.5` (Rust `1.101.0` `#[optimize]` is **not** installed locally yet).
- **Static `crate::` dependency scan (actual circular dependencies on `c685e1e`):**
  1. **`types <-> prover`** — typechecking invokes the prover directly and vice versa (tightest core coupling).
  2. **`vm <-> vm_stdlib`** — split module sharing internal `Value`/`RuntimeHandles` representations.
  3. **`vm -> vm_stdlib -> ai_runtime -> agent -> vm`** — agent runtime (`ai_runtime`, `agent`) is tangled into the VM runtime because `vm_stdlib` imports `ai_runtime` (`json_repair`, `validate_schema`, `AgentContext`) while `agent` imports `vm` (`fuzz_program`).
  4. **`agent -> repl_lsp -> mcp -> agent` and `repl_lsp <-> mcp`** — tooling/server layers mutually import each other (e.g. `agent` reuses `repl_lsp::format_type_public`; `repl_lsp` imports `mcp`).
- **Cleanest existing boundary:** `codegen -> ['ast']` has zero reverse edges.

---

## 2. Target Layered Architecture & Module-Boundary Diagram

```mermaid
flowchart TB
    subgraph L0["Layer 0: Foundation (Zero Compiler/IO Logic)"]
        span["span.rs"]
        units["units.rs"]
        json["json.rs (RFC 8259)"]
        sym["sym.rs"]
    end

    subgraph L1["Layer 1: Frontend & Canonical Syntax"]
        lexer["lexer.rs"]
        ast["ast.rs"]
        parser["parser.rs"]
        modules["modules.rs (sandboxed relative import)"]
        printer["printer.rs (fmt + @ALC1)"]
    end

    subgraph L2["Layer 2: Typed HIR & Verification Core (Pure, Deterministic)"]
        hir["hir.rs (NEW v0.9: typed HIR + explicit effects)"]
        effects["effects.rs (transitive effect lattice)"]
        types["types.rs (unification + refinements)"]
        prover["prover.rs + prover_ext.rs (sound interval/FM/SOS)"]
        gates["gates.rs (NEW v0.9: type/effect/contract/proof gate)"]
    end

    subgraph L3["Layer 3: Stable Interchange & Pure Engines"]
        ir["ir.rs (@IR1 stable interchange + fold/SCC/SAT)"]
        prune["prune.rs (semantic necessity distiller)"]
        math["math/* (7 pure modules)"]
        logic["logic/* (4 pure modules)"]
        stdlib["stdlib.rs (12 domains; pure core vs FS/net hooks)"]
    end

    subgraph L4["Layer 4: Execution & Targets"]
        vm["vm.rs + vm_stdlib.rs (arena VM, step cap)"]
        codegen["codegen.rs (C11, Rust, WASM 1.0, WAT, Py, TS)"]
        domains["domains/* (web, game, mesh3d/CAD, video)"]
    end

    subgraph L5["Layer 5: Trust & Proof Layer"]
        cert2["trust.rs (NEW v0.9: @ALEPH-CERT-2, length-prefixed, optional sig)"]
        bundle["bundle.rs (extracted from ai_runtime.rs; fail-closed)"]
    end

    subgraph L6["Layer 6: Agent Runtime Subsystem (Isolated from Parser/VM)"]
        ctx["agent_ctx.rs (bounded AgentContext)"]
        hole["hole_api.rs (typed Hole/Filler + span/path confinement)"]
        repair["json_repair.rs (strict post-failure repair only)"]
        schema["schema2020.rs (JSON Schema 2020-12 fail-closed)"]
        caps["tool_registry.rs (NEW v0.9: capabilities, dry-run, audit log)"]
    end

    subgraph L7["Layer 7: Protocol & UX Surfaces"]
        reg["mcp_registry.rs (NEW v0.9: single source for 27+ tools)"]
        mcp["mcp.rs (stdio JSON-RPC 2.0 server)"]
        lsp["repl_lsp.rs (REPL + stdio LSP)"]
        cli["main.rs (CLI entrypoint)"]
        http["plugin/adapters/aleph_plugin.py (HTTP/OpenAPI adapter)"]
    end

    L1 --> L0
    L2 --> L1
    L2 --> L0
    L3 --> L2
    L3 --> L0
    L4 --> L3
    L4 --> L2
    L5 --> L3
    L5 --> L2
    L6 --> L5
    L6 --> L3
    L6 --> L0
    L7 --> L6
    L7 --> L5
    L7 --> L4
    http -.->|"stdio / subprocess"| mcp
```

**Hard Dependency Rule (v0.9 invariant):** Dependencies flow strictly downward (`L7 -> L6 -> L5 -> L4 -> L3 -> L2 -> L1 -> L0`). Zero upward edges. Break the four existing cycles by:
- Extracting `format_type` into `types.rs` or `printer.rs` (breaks `agent -> repl_lsp -> mcp -> agent` and `repl_lsp <-> mcp`).
- Passing a pure-trait/callback table `HostOps` into `vm_stdlib.rs` (or keeping `json_repair` + `schema2020` in `L0`/`L6-pure` without importing `agent`/`vm`), breaking `vm -> vm_stdlib -> ai_runtime -> agent -> vm`.
- Separating `types::check_ast -> Hir` (`types.rs`) from `prover::verify_hir` (`prover.rs`) via `gates.rs` (breaks `types <-> prover`).

### Module Ownership Table

| Layer | Modules (existing → target) | Owner / Responsibility | Forbidden Imports |
| --- | --- | --- | --- |
| L0 Foundation | `span.rs`, `units.rs`, `json.rs`, `sym.rs` | Spans, SI $\mathbb{Z}^6$ units, RFC 8259 JSON, symbolic AST | `parser`, `vm`, `mcp`, FS/net |
| L1 Frontend | `lexer.rs`, `ast.rs`, `parser.rs`, `modules.rs`, `printer.rs` | `.al`/`.alc` lex/parse, AST, relative sandboxed imports, `@ALC1` | `vm`, `prover`, `agent`, `mcp` |
| L2 Verification | `types.rs`, `effects.rs`, `prover.rs`, `prover_ext.rs`, *(new)* `hir.rs`, `gates.rs` | Typed HIR, effect lattice, interval/FM/SOS proofs, gate verdicts | `vm`, `codegen`, `agent`, `mcp`, FS/net |
| L3 Interchange & Pure Engines | `ir.rs`, `prune.rs`, `math/*`, `logic/*`, `stdlib.rs` | Stable `@IR1`, distiller, pure math/logic/codec engines | `agent`, `mcp`, `repl_lsp` |
| L4 Execution & Targets | `vm.rs`, `vm_stdlib.rs`, `codegen.rs`, `domains/*` | Flat-arena bytecode VM, 6 emit targets, domain emitters | `agent`, `ai_runtime`, `mcp`, `repl_lsp` |
| L5 Trust Layer | *(new)* `trust.rs`, `bundle.rs` (split from `ai_runtime.rs`) | `@ALEPH-CERT-2`, `@ALEPH-BUNDLE-1`, canonical hashing, opt. signing | `mcp`, `repl_lsp`, network |
| L6 Agent Runtime | `agent.rs` + split `ai_runtime.rs` → `agent_ctx.rs`, `hole_api.rs`, `json_repair.rs`, `schema2020.rs`, *(new)* `tool_registry.rs` | Bounded context, typed holes, post-fail repair, 2020-12 schema, capabilities | `parser` internals, mutating `vm` state |
| L7 Protocol & UX | `mcp.rs`, `repl_lsp.rs`, `main.rs`, *(new)* `mcp_registry.rs`, `plugin/adapters/aleph_plugin.py` | Single tool/schema registry, stdio MCP/LSP, REPL, CLI, HTTP adapter | Direct bypass of `gates`/`schema2020` |

---

## 3. Data & Control Flow Diagrams

### A. Compiler Pipeline (`.al`/`.alc` → Verified Execution / Codegen)

```mermaid
flowchart LR
    Src[".al / @ALC1 Source"] -->|"lex + parse + import sandbox"| AST["AST (+ Source Spans)"]
    AST -->|"type infer + unit check + effect infer"| HIR["Typed HIR (v0.9, explicit effects)"]
    HIR -->|"canonical lowering"| IR1["Canonical @IR1 (STABLE v1)"]
    IR1 -->|"fold / SCC / SAT"| Gates["Validation Gates\n(type · effect · contract · proof)"]
    Gates -->|"PROVED / ok"| VM["Deterministic VM\n(step budget, handle cap)"]
    Gates -->|"PROVED / ok"| CG["Codegen Backends\n(C11 · Rust · WASM 1.0 · WAT · Py · TS)"]
    Gates -->|"REFUTED / UNPROVED / E2xx"| Diag["Structured JSON Diagnostics\n+ Counterexamples"]
```

**Boundary Invariants & Version Compatibility Policy:**
- **`.al` / `@ALC1` → `AST`:** Every AST node carries a `Span { line, col }`. `@ALC1` header stays backwards-compatible (lossless over AST; comments dropped). Parse depth capped (`MAX_PARSE_DEPTH = 64`).
- **`AST` → `Typed HIR` (NEW in v0.9):** Explicit resolved types (structural types first; generics deferred to v1.0), explicit effect sets (`pure | io | fs | net | conc | mut | agent | hole`), resolved module-qualified symbols, normalized unit scales. HIR is internal and unserialized (may evolve freely between minor versions).
- **`Typed HIR` → `Canonical @IR1` (STABLE boundary — DO NOT REWRITE):** Preserve existing `@IR1` S-expression syntax and optional 12th `(effects ...)` list from Phase 6. Additive fields must be optional trailing S-expression clauses so v0.8 `@IR1` payloads continue parsing losslessly. Round-trip invariant: `parse_compact(emit_compact(ir)) == ir`.
- **`@IR1` → `Validation Gates`:** Single gate function returning `GateVerdict { types_ok, effects_ok, contracts_ok, proved, refuted, unproved }`. Execution (`aleph run`), emission (`aleph emit`), and bundle certification (`@ALEPH-BUNDLE-1`/`@ALEPH-CERT-2`) MUST require explicit gate verdicts (fail-closed on `refuted > 0 || unproved > 0 || diagnostics > 0` unless caller passes explicit `--allow-unproved` dev flag).
- **VM & Codegen:** Consume only gated IR/HIR (never raw unverified AST). Codegen backends declare a capability matrix; unsupported constructs return `Err(...)` deterministically instead of silently coercing types.

### B. Agent Structured-Output & Tool-Proposal Flow

```mermaid
sequenceDiagram
    participant LLM as "AI Agent / LLM"
    participant MCP as "MCP Host (Consent + Sandbox)"
    participant Reg as "tool_registry.rs (L6)"
    participant Rep as "json_repair.rs (strict fallback)"
    participant Sch as "schema2020.rs (fail-closed)"
    participant Gate as "gates.rs (L2)"
    participant Audit as "Append-Only Audit Log"

    LLM->>MCP: Raw JSON / Hole Fill / Tool Proposal
    MCP->>Sch: Strict RFC 8259 parse first
    alt Strict parse fails
        MCP->>Rep: Deterministic repair attempt
        Rep-->>MCP: Repaired JSON or Err (never permissive scalar)
    end
    MCP->>Sch: Validate vs JSON Schema 2020-12 (no remote $ref)
    Sch-->>MCP: Ok / Err (reject unsupported keywords)
    MCP->>Reg: Check declared tool capabilities + effect ceiling
    Reg->>Gate: Typecheck + Effect + Proof check (for ALEPH code/hole fills)
    Gate-->>Reg: GateVerdict
    Reg->>Audit: Log proposal hash, capabilities, decision
    Reg-->>LLM: { validated: true, executed: false, dry_run: true, required_consent: [...] }
    Note over MCP,LLM: Host adapter executes ONLY after explicit user/policy authorization.
```

---

## 4. Subsystem Designs

### B. Isolated Agent Runtime (`L6`)
- **Bounded `AgentContext`:** Per-run isolation, `MAX_CTX_ENTRIES = 1024`, `MAX_CTX_BYTES = 1 MiB`, key+value token accounting, exact `max_tokens.max(1)` eviction (LRU/oldest-seq). Persistent checkpoints (P2) must reside inside `ALEPH_FS_ROOT` and carry integrity hashes.
- **Typed `Hole` / `Filler` API:** Each hole carries `{ label, expected_type, effect_ceiling, span }`. Replacement text must satisfy balanced delimiters, parse as a single isolated expression, stay confined within the hole's `(file, byte_span)` (rejecting out-of-root/symlink paths), and pass `gates.rs` before commit.
- **Strict Repair Policy:** Parse strictly first (`json::parse_json`); invoke `json_repair` **only** after failed parse; never collapse structurally malformed input into a bare string/number; reject ambiguous duplicate closers or trailing unparsed structure.
- **Capability-Gated `tool_registry.rs`:**
  - Tool descriptor: `{ name, input_schema_2020_12, declared_effects, risk_level, requires_consent }`.
  - Default mode: **dry-run proposal** (`executed: false`).
  - Real execution requires an explicit host-side adapter, policy allow-list (e.g. `--allow-effects pure`), explicit consent confirmation for side effects (`fs`/`net`/`exec`), and structured audit logging (args SHA-256, tool name, outcome, timestamp).

### C. Trust & Proof Layer (`@ALEPH-CERT-2` Design Spec — *not yet implemented*)
Replaces `|`-delimited framing in `@ALEPH-CERT-1` (Phase 9 gap #6) with unambiguous canonical framing while keeping `@ALEPH-CERT-1` verifiable in legacy read-only mode.
- **Canonical length-prefixed encoding:** `len_u64_be(field) || field_bytes` (or ASCII decimal `"{len}:{bytes}\n"`) over **every** bound field:
  1. `format_id` (`"ALEPH-CERT-2"`)
  2. `compiler_version` (`Cargo.toml` version + git commit SHA if embedded)
  3. `compiler_options` (canonical sorted key=value: `opt_level`, `target`, `require_pure`, `allow_unproved`)
  4. `source_sha256` + `source_bytes`
  5. `ir1_canonical_bytes`
  6. `alc1_bytes`
  7. `effects_canonical_json`
  8. `obligations_list` (each obligation length-prefixed: label, kind, method, status, span, detail)
  9. `counts` (`proved`, `refuted`, `unproved`, `diagnostics`)
- **Independent recomputation:** Verifier MUST re-parse `source`, lower to `IR1`, re-run `effects` + `gates`, and assert byte-for-byte equality on obligations, counts, effects, `ir1`, and `alc1`. Any mismatch fails closed.
- **Integrity vs Authenticity:** SHA-256 binding provides **integrity** only (anyone can recompute a valid hash for malicious code). Optional signatures (`signature: { alg: "ed25519" | "hmac-sha256", key_id, sig_hex }`) MUST be:
  - Pure-Rust, capability-gated (off by default; zero extra deps).
  - Checked against an **explicit host-configured trust policy / pinned public key ring** — an unknown `key_id` MUST NOT report "trusted identity" (reports `INTEGRITY_VALID / IDENTITY_UNTRUSTED`).
- **Bundle policy:** Fail-closed on `refuted > 0`, `unproved > 0`, `diagnostics > 0`, unknown `format_id`, or hash mismatch.

### D. MCP Registry & Security Boundary (`L7`)
- **Single Canonical Registry (`mcp_registry.rs`):** One Rust table defines tool name, description, `inputSchema` (JSON Schema `2020-12` + `additionalProperties: false`), `declared_effects`, and `requires_consent`. All 5 generated files (`mcp_tools.json`, `openai_tools.json`, `anthropic_tools.json`, `gemini_tools.json`, `openapi.json`) derive exclusively from `aleph mcp --tools-json` (enforced by CI parity check).
- **JSON Schema `2020-12` Dialect Policy (per MCP `2026-07-28` guidance):**
  - Default when `$schema` absent: `https://json-schema.org/draft/2020-12/schema`.
  - Reject unknown `$schema` drafts deterministically.
  - **Zero automatic network `$ref` dereferencing** (SSRF prevention).
  - Supported subset: `type`, `properties`, `required`, `additionalProperties`/`additional`, `items`, `min`/`minimum`, `max`/`maximum`, `min_len`/`minLength`, `max_len`/`maxLength`, `minItems`/`maxItems`, `enum`, `const`, plus non-validating annotations (`title`, `description`, `default`, `examples`, `$id`, `$comment`, `deprecated`, `readOnly`, `writeOnly`).
  - Unsupported validation keywords (`$ref`, `$defs`, `pattern`, `allOf`, `anyOf`, `oneOf`, `not`, `exclusiveMinimum`, `multipleOf`, `uniqueItems`, etc.) **fail closed** with explicit error messages.
- **Untrusted metadata:** Tool descriptions/annotations are surfaced as **data** (never trusted as authorization or prompt instructions).
- **Transport-specific security assumptions (kept strictly distinct):**

| Control | Stdio MCP (`aleph mcp`) | Local HTTP/OpenAPI Adapter (`aleph_plugin.py`) |
| --- | --- | --- |
| Principal / auth | Local host process boundary (OS UID) | Mandatory Bearer token (`ALEPH_HTTP_TOKEN`) + `hmac.compare_digest` |
| Network exposure | None (stdin/stdout pipes only) | Loopback bind (`127.0.0.1`), `Host` + `Origin` DNS-rebinding checks |
| Payload / DoS caps | 4 MiB line cap, 64 batch cap, 1 MiB arg cap *(implemented in Phase 10 branch `6cd2dbb`)* | 2 MiB body cap, `Content-Type: application/json` enforcement |
| User consent | Delegated to MCP host UI before side-effect tools | Caller/proxy policy before invoking `/tools/aleph_build` or `/tools/aleph_run` |
| Filesystem sandbox | `ALEPH_FS_ROOT` / `ALEPH_BUILD_ROOT`, no `..`, skip/refuse symlinks | Inherits subprocess env sandbox |

*(Note: `SUPPORTED_VERSIONS` in `mcp.rs` stays honestly at `["2025-03-26", "2024-11-05"]` until OAuth, Streamable HTTP, `structuredContent`, and interactive consent are implemented.)*

### E. WebAssembly Strategy (`WASM 1.0` Baseline + `Core 3.0` Matrix)
Keep **WASM 1.0** (`\0asm` v1, zero imports) as the default portable baseline (verified on Node.js `v22.23.5`). Before adopting Core 3.0 (`2026-12-11`), gate every extension behind an explicit flag (`--wasm-profile=1.0|3.0-gc`):

| Capability | WASM 1.0 (Baseline) | Core 3.0 (Gated Future) | Priority / Rationale |
| --- | --- | --- | --- |
| `i64`/`f64` math, control flow, recursion | Supported (arity-checked in `6cd2dbb`) | Supported | Keep 1.0 |
| Checked `i64` overflow traps & `assert` traps | **Gap** (`i64` wraps; `assert`/`out` no-op) | Supported via `unreachable` | **P0 fix inside 1.0 first** |
| Linear memory, strings, lists, pointer traps | Supported (`1..=16` pages in `6cd2dbb`) | Memory64 optional | Keep 1.0 bounded 32-bit |
| `struct` / `enum` / `match` / `Option` / `Result` | Unsupported (errors cleanly) | GC typed structs/arrays | P2 opt-in `--wasm-profile=3.0-gc` |
| Tail calls (`return_call`) | No | Standardized | P2 opt-in for deep recursion |
| Exceptions (`try_table`) | No | Standardized | P2 opt-in for `?` lowering |
| WASI preview 2 / Threads / SIMD | Out of scope | Separate specs | Non-goal for tiny single-file core |

*Parity verification requirement:* Any WASM backend change must pass validation + execution parity tests against at least Node.js (`WebAssembly.instantiate`) and ideally Wasmtime when installed, comparing outputs and trap behavior against the reference VM.

### F. Build & Performance Policy (`< 10 MB`, `0` External Crates)
- Keep `[dependencies]` empty and `Cargo.toml` release profile at `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `strip = true` until owner approves a change.
- **Toolchain fact:** VM runs **`rustc 1.100.0`**; per-item `#[optimize(size|speed)]` (Rust `1.101.0`, Dec 24, 2026) is unavailable until toolchain upgrade.
- **Decision rule:** Never alter global release profile from one microbenchmark. Require repeatable whole-binary size + clean-build time + multi-workload latency benchmarks (`fib(25)` VM, `check --json`, prover-heavy `examples/proofs.al`, CAD mesh build, WASM emit) across `z` vs `s` vs `3` (or selective `#[optimize]` post-1.101 upgrade) before switching.

---

## 5. Test Strategy & Staged P0 / P1 / P2 Roadmap

### Test Strategy (Defense in Depth)
1. **Architecture boundary tests (low-risk, v0.9 P0):** Automated check verifying `codegen`, `L0`, `L1`, `L2` do not import `agent`, `ai_runtime`, `mcp`, or `repl_lsp` (prevents cycle regression).
2. **Differential parity tests:** Execute identical core programs across VM, C11 (`gcc -O2`), Rust (`rustc -O`), Python, TS, and WASM 1.0 (Node) comparing values and traps.
3. **Adversarial trust & parser fuzzing:** Deterministic fuzzing of `json_repair`, `schema2020`, `@ALC1`, `@IR1`, `@ALEPH-CERT-2` length-prefixed boundaries, hole-fill spans, and symlink/TOCTOU fixtures.
4. **Live MCP protocol conformance:** Subprocess stdio tests verifying `initialize`, line/batch caps, `-32600`/`-32602`, 2020-12 strict schema rejection, and clean recovery after malformed input.
5. **Reproducible agent benchmark:** `bench/bench_agent_v09.py` (+ live multi-model `pass@1` once an API key is provided by owner in a local/CI runner).

### Staged Roadmap (Await Owner Approval Before Implementation)

| Stage | Deliverable | Est. Binary Delta | Approval Gate |
| --- | --- | --- | --- |
| **P0** | Merge/reconcile `feat/v0.8.0-phase10` (`6cd2dbb`) + add module-boundary CI test & break `agent/repl_lsp/mcp/vm` cycles via `hir.rs`/`gates.rs` extraction | `+5–15 KB` | Owner approval (repo refactor) |
| **P0** | `@ALEPH-CERT-2` length-prefixed framing + independent recomputation + explicit `INTEGRITY_ONLY` vs `TRUSTED_SIG` status | `+15–25 KB` | **Owner approval required** |
| **P0** | WASM 1.0 checked `i64` overflow traps + `Stmt::Assert` `unreachable` emission + VM-vs-WASM differential test | `+3–8 KB` | Standard PR |
| **P1** | Capability-gated `tool_registry.rs` (dry-run default, consent metadata, audit log; opt-in host adapter hook) | `+20 KB` | **Owner approval required** (host dispatch) |
| **P1** | Live multi-model LLM benchmark (`ALEPH + @ALC1` vs Python/TS: `pass@1`, repair loops, proof rejections) | `0 KB` | Owner provides runner/key |
| **P1** | C11 parity for `Option`/`Result`/`list`/`match` + prover/math wall-clock timeout guard | `+30–40 KB` | Standard PR |
| **P2** | Optional pure-Rust Ed25519 signature verification behind pinned key-ring policy | `+15–25 KB` | **Owner approval required** |
| **P2** | Opt-in `--wasm-profile=3.0-gc` (`struct`/`enum`/`return_call`), persistent `AgentContext` checkpoints, incremental LSP `didChange`/`codeAction` | `+40–60 KB` | Standard PR |
| **P2** | Rust `1.101+` benchmark of selective `#[optimize(speed)]` on `vm.rs` + release cut `v0.9.0` | TBD (`< 3 MB` gate) | **Owner approval** (`main` merge) |

---

## 6. Explicit Non-Goals & Open Risks

**Non-Goals (v0.9):**
- Rewriting `@IR1` or breaking v0.8 `@IR1`/`@ALC1` compatibility.
- Adding external Rust crates or exceeding the `10.00 MB` binary target (soft CI gate: `< 3.0 MB`).
- Enabling automatic remote `$ref` fetching, implicit tool execution inside VM, or implicit trust of unsigned/unpinned certificates.
- Jumping directly to WASM Core 3.0 as the sole target or adopting full MCP `2026-07-28` OAuth/Streamable HTTP inside the single-file Rust stdio binary.
- Full Hindley-Milner generics/traits (deferred to v1.0).

**Open Risks:**
1. **GitHub push blocker (`#m1q43d`):** Remote pushes return `HTTP 403`; public `main` (`0aefe36`) lacks Phases 1–10 and this architecture branch.
2. **Existing module cycles on `c685e1e`:** Until P0 refactors `vm_stdlib`/`ai_runtime`/`agent`/`repl_lsp`/`mcp`, changes in `L6` can still trigger rebuilds or unintended coupling in `L4`.
3. **TOCTOU window in `write_artifact`:** `symlink_metadata` + `fs::write` has a narrow race under concurrent local mutation inside `ALEPH_BUILD_ROOT` (requires `openat(..., O_NOFOLLOW)` in a future hardening pass — note pure-std lacks direct `O_NOFOLLOW` on all platforms without `std::os::unix::fs::OpenOptionsExt::custom_flags`).
4. **No prover/math wall-clock timeout:** Pathological SAT/factorization inputs can stall a tool call indefinitely.
5. **No live LLM benchmark data:** All agent metrics (`bench/results_phase9.json`, `results_phase10.json`) use deterministic local fixtures.
6. **Scheduled Crosswalk cron DNS:** Unattended runs fail resolving `mcp.crosswalk.to` (`curl: (6)`), slowing autonomous coordination.
7. **Host toolchain version:** `rustc 1.100.0` lacks Rust `1.101.0` `#[optimize]`.
