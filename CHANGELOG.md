# Changelog

## v0.6.0 — Adversarial Stress-Test Hardening & Soundness Release
Fixed every Critical (`C1–C10`), High (`H1–H7`), Medium (`M1–M7`), and Low finding from the v0.5.0 adversarial stress-test report, with automated regression tests in `src/tests_adversarial.rs` (`44 passed; 0 failed`).
- **Sound Prover (`src/prover.rs`, `src/sym.rs`):** Removed all `1e-6`/`1e-9`/`1e-11`/`1e-12` tolerances; added exact `strict: bool` on `LinConstraint` and exact integer fractional-coeff guards; implemented outward-rounded `Interval` arithmetic with exact `2^52` add/sub, `2^26` mul, and IEEE normal pow2 rules; exact `i128` dyadic `disc_nonpos_sound`; exact `i128`/`i64` constant folding; `x^k` (`k < 0`) over zero returns `ALL`; `sqrt` rejects negative intervals; `MAX_EXPR_DEPTH = 200` guard.
- **Checker, Linearity, Totality & Units (`src/types.rs`, `src/ast.rs`, `src/units.rs`, `src/parser.rs`):** Early `return` postcondition checking across all paths; inductive loop invariants + post-loop havoc; `unit_scale` prefix scaling on refinement ranges and unit-vs-dimensionless comparison errors; empty refinement rejection (`E210`) + call-site/runtime enforcement; `own` alias/loop/branch linearity fixes; Tarjan SCC mutual-recursion rejection (`E211`); `"a" + 1` type error (`E212`); compile-time inline list bounds checks; parser `MAX_PARSE_DEPTH = 64`.
- **Exact VM (`src/vm.rs`):** Added `Value::Int(i64)` (checked arithmetic, truncating int division, exact comparisons) and `Value::BigInt(u128)` for exact `fib_exact`, `ncr`, `npr`, `catalan`; runtime parameter refinement enforcement; `16 MB` string concatenation cap; `100,000`-element list cap; configurable `ALEPH_MAX_STEPS` (default `10,000,000`).
- **Distiller, Codec & CLI (`src/prune.rs`, `src/printer.rs`, `src/lexer.rs`, `src/main.rs`):** Mutation-safe copy propagation/CSE and `env.havoc` in `prune.rs`; scientific/trailing-`.0` float formatting; strict `@ALC1` header decoding without blank line; full UTF-8 lexer error decoding; `check`/`prove` exit non-zero on `UNPROVED` unless `--allow-unproved`; broken-pipe-safe stdout; `logic models` cap notice; iterative checked `fib_u128(186)`; honest MiB + decimal MB reporting.
- **Security & MCP/HTTP (`Cargo.toml`, `src/json.rs`, `src/mcp.rs`, `plugin/adapters/aleph_plugin.py`):** Removed `panic = "abort"` and wrapped MCP tool dispatch in `catch_unwind`; JSON `MAX_JSON_DEPTH = 256` & overflow number rejection; JSON-RPC 2.0 batch & notification-with-id compliance; `modpow(..., 0)` error guard; sandboxed `aleph_build` (`ALEPH_BUILD_ROOT`, no `..`/symlink escapes, no overwrite unless `overwrite: true`); HTTP `Host`/`Origin`/`Content-Type: application/json`/Bearer token auth and 2 MB body cap.
- **Domain Emitters & Sculta-Pipe CAD (`src/domains/`):** Shared `js_str` (escaping `\`, `"`, `'`, `<`, `>`, `\n`, `\r`, U+2028/U+2029), `sanitize_css_color`, validated `slider` `bind` and `btn` `on_click`, emitted helper `fn`s in `web.rs`, escaped `video.rs` JS payloads, BFS half-edge outward winding propagation (**0 flipped faces** across all examples), directed half-edge inspection (`FLIP`), clamp warnings for `resolution > 64`, empty-mesh rejection, and STEP header `'aleph-0.6'`.
- **Release binary:** **`1,230,176 bytes` (`1.173 MiB` / `1.230 MB` decimal, `12.3%` of `10.00 MB` budget)**, zero external crates.

## v0.5.0 — Universal AI-Agent Plugin & Repository Release
- Added zero-dependency RFC 8259 JSON codec ([src/json.rs](src/json.rs)).
- Added built-in **Model Context Protocol (MCP)** stdio server (`aleph mcp`) supporting JSON-RPC 2.0 (`2024-11-05` & `2025-03-26`), **12 tools**, **3 resources**, **2 prompts**, and `--tools-json`.
- Added universal `plugin/` bundle: MCP configs (Claude Desktop, Cursor, VS Code), `.mcp.json`, `.claude-plugin/plugin.json`, portable Agent Skill (`plugin/skill/SKILL.md`), auto-generated tool schemas (`mcp`, `openai`, `anthropic`, `gemini`, `openapi` 3.1), zero-dep Python adapter + local HTTP/OpenAPI server (`plugin/adapters/aleph_plugin.py`), and `install.sh`.
- Added GitHub Actions CI, issue/PR templates, `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, and docs (`docs/LANGUAGE_SPEC.md`, `docs/MCP_PLUGIN.md`).
- Release binary: **`1,013,288 bytes` (`989.54 KB` / `0.966 MB`, `9.7%` of `10.00 MB` budget)**, zero external crates, `21 passed; 0 failed`.

## v0.4.0 — Math Engine, Logic Engine & Universal Shared IR1
- Added 7-module pure-Rust Mathematics Engine (`src/math/`): foundational, algebra, geometry, calculus, prob_stats, discrete_adv, applied.
- Added 4-module Logic Engine (`src/logic/`): propositional (Tseitin + DPLL SAT), FOL (Robinson unification, Horn/Datalog, AC-3 CSP, STLC), finite-trace LTL & Kripke modal logic, and DPLL(T)-lite Math↔Logic bridge.
- Added Universal Shared `IR1` (`src/ir.rs`) with ground folding, Tarjan SCC / Kahn topo analysis, precondition SAT warnings, and lossless S-expression round-tripping.
- Added native VM math/logic builtins, CLI commands (`ir`, `math`, `logic`, `audit`), OpenRouter `:free` feedback loop (`bench/ai_feedback_loop.py`), and `bench/bench_v04.py`.

## v0.3.1 / v0.3.0 — Hardened Prover & Open-Source Model Benchmarks
- Fixed 10 compiler/prover/pruner/VM bugs (`..=`, unit/range ordering, compound assigns, `BranchSplit`, short-circuit `&&`/`||`, variadic `min`/`max`, strict CAD `bed_fit`, `mut` pruning guard).
- Benchmarked across 31 unique live open-source models via OpenRouter (`OSS_BENCHMARK_30.md`).

## v0.1.0 / v0.2.0 — Initial Language & Sculta-Pipe CAD
- From-scratch zero-dep Rust compiler, $\mathbb{Z}^6$ units, hyper-math prover, necessity distiller, `@ALC1` codec, bytecode VM, Sculta-Pipe CAD (`.obj`/`.stl`/`.3mf`/`.step`/`.svg`), `app`/`web`, `game`, and `video` (`.gif`/`.wav`).
