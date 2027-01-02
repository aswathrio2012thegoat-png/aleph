# Technical Design Documents & Prioritized Issues (Phases 1–6)

All new modules sit cleanly in ALEPH's layered architecture without introducing circular dependencies:

- `src/aie.rs` (Layer 3 — depends only on `ast`, `parser`, `types`, `effects`, `prover`, `math::applied::sha256_hex`, `json`, `span`).
- `src/asme.rs` (Layer 2/3 — depends only on `ast`, `ir`, `json`, `span`).
- `src/aes.rs` (Layer 2 — depends only on `ast`, `effects`, `json`, `span`).
- `src/avf.rs` (Layer 3 — depends only on `ast`, `math::applied::sha256_hex`, `json`, `span`).
- `src/dx.rs` (Layer 3/4 — depends only on `ast`, `parser`, `printer`, `effects`, `math::applied::sha256_hex`, `json`, `span`).
- `src/main.rs` (Layer 7 — additive CLI subcommands only; zero changes to existing `mcp.rs`, `ir.rs`, `prover.rs`, `math/`, `logic/`, `domains/`).

---

## TDD 1 — AIE (`src/aie.rs`): ALEPH Incremental Engine
- **Canonical key framing:** `AIE1|` + `format_ver` + length-prefixed `(domain, key_part)` pairs hashed via `sha256_hex` (full 256-bit digest; zero `stat` mtime/size metadata in semantic keys; explicit variant tags for `None` vs `Some`).
- **Item-level dependency graph:** Extracts top-level `fn`/`struct`/`enum`/`import` declarations, normalizes per-item canonical source slices, records direct callee edges and struct/enum references, and computes transitive signature+body digests (`dep_digest`).
- **Cache store:** JSON envelope per entry inside `--cache-dir` (default `~/.cache/aleph/aie-v1`), atomic write (`tmp` → `rename`), refuses symlinks for both cache files and parent dir entries, validates stored `format_version` and SHA-256 self-checksum on read.
- **Deterministic invalidation:** Editing function `f` changes `f`'s digest and every transitive caller of `f`, while **all unrelated functions remain cache hits**.
- **Parallel independent queries:** `std::thread::scope` executes independent cache-miss verification/type-check jobs in parallel (bounded by `--jobs N`, clamped `1..=16`), returning deterministically sorted item verdicts.
- **CLI:** `aleph aie check <file.al> [--cache-dir DIR] [--jobs N] [--json]`, `aleph aie stats [--cache-dir DIR]`, `aleph aie prune [--cache-dir DIR]`.

## TDD 2 — ASME (`src/asme.rs`): ALEPH Safe Memory Engine
- **Clean-room flow analysis over `ast::Program`:**
  - `OwnershipState`: maps `var -> Live | Moved(span) | LinearOpen(resource, span) | Consumed | PartialMoved(BTreeSet<field>, span)`.
  - `LoanSet`: active read views `{ holder, root_var, field_path: Option<String>, origin_set, span, last_use_stmt }`.
  - **Field sensitivity:** `g.name` loan blocks writes to `g.name` or whole `g`, while permitting writes to `g.score`.
  - **Function summaries:** Infers `mutated_fields(fn)` (so `advance(mut g)` touching `g.score` does not conflict with a view of `g.name`), `consumed_params(fn)`, and `return_origins(fn)`.
  - **Rules (`S001..S009`):** `S001` use-after-move, `S002` live-view mutation conflict, `S003` mut-call conflicting field summary, `S004` aliased call args, `S005` move from index, `S006` view escape via return, `S007` region/arena escape, `S008` partial-move field read/exit, `S009` unconsumed linear resource.
  - **IR verification hook:** `verify_with_ir(&Program)` runs existing `ir::lower_program` alongside `analyze_program` without modifying `@IR1` wire output.
- **CLI:** `aleph safety <file.al> [--json]`.

## TDD 3 — AES (`src/aes.rs`): ALEPH Effect System & Capability Injection
- **Capability set:** Extends existing `effects.rs` 7-bit flags with `Clock`, `Random`, `Db`, `Env`, `UnsafeFfi` (keeping `effects::EffectSet` untouched!).
- **Typed failure rows:** Infers declared/propagated failure tags (`div_zero`, `domain_error`, `assert_fail`, `io_error`, `custom:Name`) and validates `try`/`catch` handling completeness.
- **Compile-time service injection (`ServiceRegistry` + `provide` scoping):** Validates `requires` vs enclosing `provide` stacks, flagging `missing_provider` (`C002`) and capability-ceiling breaches (`C001`).
- **Deterministic test mocks:** `MockFs` (in-memory files, fault trigger, snapshot digest), `MockClock` (deterministic ms/ns ticks), `MockNetwork` (scripted HTTP responses, zero sockets), `MockRng` (SplitMix64 seeded PRNG with state save/restore).
- **CLI:** `aleph caps <file.al> [--allow-caps fs,clock] [--provide fs,clock] [--json]`, `aleph mock-test [--seed N] [--json]`.

## TDD 4 — AVF (`src/avf.rs`): ALEPH Verification Framework
- **Explicit 5-state verdict:** `Proved | Bounded | Sampled | Violated | Unknown`.
- **Deterministic `ReplayTape`:** Encodes seed + byte draws as `at1_<seed_hex>_<draws_hex>` (strict length + checksum validation, max `65,536` draws).
- **Property runner + shrinking:** Automatic generation over `i64` ranges, `bool`, `String`, `Vec<i64>`; on failure, shrinks counterexample via binary/delta reduction while re-verifying predicate failure.
- **Reachability tracker (`ReachTracker`):** Enforces `Always`, `Sometimes`, and `Reachable` goals to reject vacuous passes.
- **Finite-state model checker:** Generic `Model` trait (`init`, `actions`, `step`, `invariant`, `liveness_accept`) explored by BFS with SHA-256 canonical state deduplication, returning:
  - `Proved` if full reachable state space fits within `(max_states, max_depth)` with zero violations;
  - `Bounded` if limits hit with zero violations (explicitly never upgraded to `Proved`);
  - `Violated` with shortest reproducible action trace;
  - `Unknown` if evaluation errors or liveness cannot be decided.
- **CLI:** `aleph verify-prop [--seed N] [--trials K] [--replay TOKEN] [--json]`, `aleph model-check [--demo mutex|counter|deadlock] [--max-states N] [--json]`.

## TDD 5 — Developer Experience (`src/dx.rs`)
- **Structured concurrency:** `TaskScope` over `std::thread::scope` with `max_workers` cap, `AtomicBool` cancel flag, deterministic output order, and panic/error containment.
- **Compile-time `@derive` expander:** Pure AST macro pass generating `<Struct>_eq`, `<Struct>_show`, `<Struct>_clone`, `<Struct>_default` helper functions from derive requests (`Eq`, `Show`, `Clone`, `Default`), verified parseable & duplicate-free.
- **Formatter:** Reuses `printer::format_program` with canonical newline normalization + `--check` exit-code mode.
- **Linter (`L001..L007`):** Unused bindings, dead private functions, leftover `hole()`, deep nesting (`> 5`), shadowed locals, missing units heuristic, pure-named functions invoking side effects.
- **Package & workspace manager:** Offline `aleph.pkg.json` / `aleph.workspace.json` + SHA-256 `aleph.lock.json` verifier enforcing capability ceilings (`caps` / `grants`), rejecting `..` traversal, absolute paths, and symlinks.
- **CLI:** `aleph fmt-check <file.al> [--json]`, `aleph lint <file.al> [--strict] [--json]`, `aleph derive <file.al> --type T --traits Eq,Show,Clone,Default [--json]`, `aleph pkg-check <manifest.json> [--json]`, `aleph conc-demo [--tasks N] [--workers W] [--json]`.

## TDD 6 — Phase 6 Self-Hosting Roadmap (`selfhost/`)
Gradual, zero-big-bang 6-stage path (preserving Rust compiler until Stage 5 fixed-point passes):
1. **Stage 0 (delivered now):** `selfhost/stage0_lexer_subset.al` — pure ALEPH token/checksum verifier passing `aleph check` + `aleph run`.
2. **Stage 1:** ALEPH-in-ALEPH full tokenizer & AST printer (differential-tested vs `src/lexer.rs` + `src/printer.rs`).
3. **Stage 2:** Parser + `IR1` emitter written in ALEPH (round-trip parity vs `src/parser.rs` + `src/ir.rs`).
4. **Stage 3:** Type, unit, and effect checker in ALEPH (differential parity vs `src/types.rs` + `src/effects.rs` + `src/aes.rs`).
5. **Stage 4:** Core prover + `ASME` ownership checker in ALEPH (verified by `AVF` differential tests).
6. **Stage 5:** Reproducible fixed-point bootstrap (`stage0(src) -> gen1`, `gen1(src) -> gen2`, assert `sha256(gen1) == sha256(gen2)`).

---

## Prioritized Implementation Issues
- **P0-1:** `aie` — Implement content-addressed cache, dependency graph, invalidation, parallel queries, CLI & tests.
- **P0-2:** `asme` — Implement `S001..S009` ownership/borrow/field/alias/origin/region/linear checker + `IR1` verifier hook & tests.
- **P0-3:** `aes` — Implement typed capabilities, failure rows, `provide` validation, deterministic mocks (`FS`/`Clock`/`Net`/`RNG`) & tests.
- **P0-4:** `avf` — Implement `ReplayTape`, property runner + shrinking, `ReachTracker`, BFS finite-state model checker, 5-state verdicts & tests.
- **P1-1:** `dx` — Implement `TaskScope`, `@derive` expander, `fmt-check`, `lint` (`L001..L007`), offline pkg/workspace capability & lockfile verifier & tests.
- **P1-2:** `selfhost` — Add Stage-0 `.al` module verified by `aleph check` + `aleph run`.
- **P1-3:** `bench` — Add reproducible baseline-vs-new benchmark harness measuring cold/warm/incremental/parallel compile, runtime, peak RSS (`wait4`), binary size, verification time, test throughput, and adversarial correctness.
- **P2 (tracked, not faked):** Full WASM 1.0 checked `i64`/`assert` traps, C11 `Option`/`Result`/`match` parity, `@ALEPH-CERT-2` signing, and Stages 1–5 self-hosting.
