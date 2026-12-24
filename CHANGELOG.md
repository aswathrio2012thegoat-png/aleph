# Changelog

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
