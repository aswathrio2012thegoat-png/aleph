# ALEPH (`aleph`) v0.8.0-dev — AI-Native Language, Sound Proof Engine & Universal AI-Agent Plugin

[![Core Size](https://img.shields.io/badge/binary-1.911_MB_%2F_10_MB_budget-brightgreen)](#measured-benchmarks)
[![Dependencies](https://img.shields.io/badge/rust_deps-0-blue)](Cargo.toml)
[![Tests](https://img.shields.io/badge/tests-74_passed-brightgreen)](src/tests_phase10.rs)
[![MCP](https://img.shields.io/badge/MCP-27_tools_%7C_stdio_JSON--RPC-purple)](docs/MCP_PLUGIN.md)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

> **Branch status:** Public `main` remains at `0aefe36` (`v0.7.0`, 51 tests, 19 MCP tools, `1,455,656 bytes`). Phases 1–10 (`v0.8.0-dev`, `Cargo.toml` version `0.7.0`) live on local feature branches `feat/v0.8.0-phase1..10`; see [`docs/PHASE10_EVIDENCE_AND_BOUNDARIES.md`](docs/PHASE10_EVIDENCE_AND_BOUNDARIES.md) for verifiable evidence, MCP threat model, and WASM 1.0 vs Core 3.0 gap matrix.

A self-contained, AI-native programming language, sound formal verification engine, static transitive effect system (`+agent`), pure-Rust Math/Logic/Stdlib suite (12 VM-wired domains), multi-target production compiler (`c`, `rust`, bounded binary `wasm` 1.0 subset, `wat`, `python`, `ts`), tamper-evident `@ALEPH-CERT-1` proof certificates & `@ALEPH-BUNDLE-1` bundles, effect-aware Universal Shared `IR1`, interactive `repl` & stdio `lsp`, Sculta-Pipe 3D CAD toolchain, **and universal MCP / function-calling plugin for AI agents (27 tools, 4 resources, JSON Schema 2020-12 strict inputs)** — compiled into a single **`1,910,504 bytes` (`1.822 MiB` / `1.911 MB` decimal)** binary using **`19.1%` of the `10.00 MB` core budget**, with **zero external Rust crates**.

## Use ALEPH in Any AI Agent (`plugin/`)

```bash
cargo build --release
bash plugin/adapters/install.sh   # installs ~/.local/bin/aleph + ~/.agents/skills/aleph/SKILL.md
```

- **MCP Clients (Claude Desktop, Claude Code, Cursor, VS Code Copilot, Windsurf, Cline, Zed, Continue):**
  - Root [`.mcp.json`](.mcp.json) & [`.claude-plugin/plugin.json`](.claude-plugin/plugin.json) + ready configs in [`plugin/mcp/`](plugin/mcp/).
  - Runs natively via `aleph mcp` (**27 tools**, 4 resources, 2 prompts, `catch_unwind` crash isolation, 4 MiB line cap, 64-item batch cap, JSON Schema 2020-12 strict input validation, symlink-safe sandboxed `aleph_build` & `aleph_search`).
- **Portable Agent Skill:** [`plugin/skill/SKILL.md`](plugin/skill/SKILL.md) + LLM grammar card [`docs/GRAMMAR_CARD.md`](docs/GRAMMAR_CARD.md).
- **OpenAI / OpenRouter / Groq / vLLM / Ollama / Anthropic / Gemini:** synchronized 27-tool schemas in [`plugin/schemas/`](plugin/schemas/).
- **GPT Actions / LangChain / CrewAI / HTTP Agents:** zero-dep Python adapter & authenticated local HTTP/OpenAPI 3.1 server (`Host`/`Origin`/`Content-Type: application/json`/Bearer token checks):
  ```bash
  python3 plugin/adapters/aleph_plugin.py serve --port 8765
  ```
See [`plugin/README.md`](plugin/README.md) and [`docs/MCP_PLUGIN.md`](docs/MCP_PLUGIN.md).

## What's New in v0.7.0 (6-Pillar AI-Native Upgrade)

1. **Expanded Zero-Dep Standard Library (`src/stdlib.rs`, 12 domains):** RFC 8949 `cbor`, `msgpack`, Protobuf-style varint `proto` wire codecs; `PersistentMap`, `QuadTree2D`, `BloomFilter`, `LruCache`, `InMemoryDb`; pure-Rust `ml` inference (`relu`, `sigmoid`, `gelu`, `softmax`, `layer_norm`, `dot`, `cosine_sim`, `argmax`, `matmul_flat`, `dense_forward`, `conv1d` — ML ops also exposed in VM); structured `concurrency` (`bounded_channel`, `par_map` ≤ 8 threads); `net` (HTTP/1.1 parser/formatter, RFC 6455 WebSocket frames + SHA-1/Base64 accept key); sandboxed `fs` (`ALEPH_FS_ROOT`, rejects `..`/symlink escapes); content-addressed `pkg` SHA-256 digests.
2. **Multi-Target Production Codegen (`src/codegen.rs`):** `aleph emit <c|rust|wasm|wat|python|ts>` — emits checked C11 (`gcc -O2 -lm`), checked Rust 2021 (`rustc -O`), **real WebAssembly 1.0 binary `.wasm`** (executes directly in Node/browsers/wasmtime), WAT text, typed Python 3.12, and strict TypeScript.
3. **Stronger Automatic Prover & Certificates (`src/prover_ext.rs`):** Auto postcondition & inductive loop-invariant inference (`aleph infer`), decidable bounded integer quantifiers (`forall`/`exists`), deterministic parallel verification (`std::thread::scope`), structured counterexamples, and tamper-evident SHA-256-chained `@ALEPH-CERT-1` proof certificates (`aleph cert` / `aleph cert-verify`).
4. **Agent-Native Tooling (`src/agent.rs`):** LLM repair JSON (`--json`), typed partial-program holes (`hole("name")`), one-shot `aleph refine` loop, deterministic refinement-aware `aleph fuzz`, sandboxed `aleph search`, Python/Unicode-math `aleph compat` lowering, and **7 new MCP tools** (12 → **19 tools**).
5. **Synthetic Verified Corpus & Fluency:** `aleph corpus --count 64` generates prover-filtered JSONL records ([`datasets/verified_corpus_v07.jsonl`](datasets/verified_corpus_v07.jsonl)) with precomputed `@ALC1`, `@IR1`, exact VM outputs, proof counts, and SHA-256 digests, paired with [`docs/GRAMMAR_CARD.md`](docs/GRAMMAR_CARD.md).
6. **Flat-Arena Iterative VM (`src/vm.rs`):** Direct `Op::CallUser(idx, argc)`, reusable flat `stack`/`locals`/`frames` arenas (zero per-call heap `Vec` allocs or `HashMap` lookups), `Op::PushInt(i64)`, exact `Int(1)` `for`-loop increments, cutting `fib(25)` end-to-end median from **`96.03 ms` → `51.21 ms` (`1.88x` faster)**.

## Foundational Architecture

1. **Mathematics Engine (`src/math/`, 7 modules)** — `foundational`, `algebra`, `geometry`, `calculus`, `prob_stats`, `discrete_adv`, `applied`.
2. **Logic Engine (`src/logic/`, 4 modules)** — `propositional` (Tseitin + DPLL SAT), `fol` (unification, Horn/Datalog, AC-3 CSP, STLC), `temporal_modal` (LTL/Kripke), `bridge` (DPLL(T)-lite).
3. **Universal Shared IR (`src/ir.rs`), Hardened Prover & Domain Kits** — `IR1` lossless S-expression codec + folding/SCC/SAT, zero-tolerance outward-rounded `Interval` / exact `strict` `FourierMotzkin` / exact `i128` `SumOfSquares`/`RadicalSOS`, mutation-safe distiller (`aleph distill`), AST-lossless `@ALC1` codec (`735 B` vs `1,001 B` `fmt` = `26.6%` smaller; vs `1,296 B` orig = `43.3%` smaller), XSS-escaped `app`/`web`/`game`/`video` emitters, and watertight BFS-oriented Sculta-Pipe 3D CAD (`.obj`/`.stl`/`.3mf`/`.step`/`.svg`).

## CLI Quick Start

```bash
cargo test
./target/release/aleph audit
./target/release/aleph mcp
./target/release/aleph check examples/proofs.al --json
./target/release/aleph infer examples/proofs.al --json
./target/release/aleph refine examples/proofs.al
./target/release/aleph cert examples/proofs.al -o dist/proofs.cert.json
./target/release/aleph cert-verify dist/proofs.cert.json examples/proofs.al
./target/release/aleph emit wasm examples/proofs.al -o dist/proofs.wasm   # or c, rust, wat, python, ts
./target/release/aleph fuzz examples/proofs.al --iters 64
./target/release/aleph compat draft.py -o app.al
./target/release/aleph corpus --count 64 -o datasets/verified_corpus_v07.jsonl
./target/release/aleph stdlib list
./target/release/aleph search "ALEPH-CERT-1"
./target/release/aleph math prime 2305843009213693951
./target/release/aleph logic sat "(a | b) & (!a | c) & (!b | !c)"
./target/release/aleph inspect examples/sculta_gridfinity.al
./target/release/aleph build examples/sculta_gear.al -o dist
```

## Measured Benchmarks
- **Core footprint (v0.7.0):** **`1,455,656 bytes` (`1.388 MiB` / `1.456 MB` decimal)** single binary incl. 19-tool MCP server, 12 stdlib domains, 6 codegen backends, certs & unwinding tables (`14.6%` of `10.00 MB` budget), **0 external Rust crates** (`+225 KB` over v0.6.0's `1,230,176 B`).
- **`fib(25)` end-to-end median (parse+verify+VM):** v0.6.0 **`96.03 ms`** → v0.7.0 **`51.21 ms`** (**`1.88x` faster**; runs: `[48.12, 58.83, 51.21, 55.65, 49.17] ms`).
- **Real cross-target emission verified in `cargo test`:** `gcc -O2 -std=c11` (`610`, `55`), `rustc -O --edition=2021` (`610`, `55`), Node.js `WebAssembly.instantiate` binary `.wasm` (`fib(25n) = 75025`, `sum_to(10n) = 55`), and `python3` (`610`, `55`).
- **Historical v0.4.0 baseline:** peak RSS `1.32–1.74 MB` vs `6.88 MB` Python 3.12 / `27.24 MB` Node.js 22; `fib(18)` `6.049 ms` vs Python `22.131 ms` vs Node `61.644 ms`.
- **Tests:** **`51 passed; 0 failed`** (`cargo test`), incl. [src/tests_adversarial.rs](src/tests_adversarial.rs) and [src/tests_v07.rs](src/tests_v07.rs). See [ARCHITECTURE.md](ARCHITECTURE.md), [BENCHMARKS.md](BENCHMARKS.md), and [OSS_BENCHMARK_30.md](OSS_BENCHMARK_30.md).

## Repository Layout
```text
src/               Pure-Rust compiler, stdlib.rs, codegen.rs, prover_ext.rs, agent.rs, math/, logic/, ir.rs, json.rs, mcp.rs, vm.rs, domains/
plugin/            Universal AI-agent bundle (mcp/, schemas/, adapters/, skill/)
.github/           CI workflow, issue & PR templates
docs/              GRAMMAR_CARD.md, LANGUAGE_SPEC.md, MCP_PLUGIN.md
examples/          Verified .al programs (proofs, CAD, app, game, video)
bench/             Reproducible benchmarks & OpenRouter :free feedback loop
datasets/          verified_corpus_v07.jsonl (64 prover-filtered records) + verified_aleph.jsonl
```

## Honest Scope
- OpenRouter `:free` inference in `bench/ai_feedback_loop.py` does **not** train model weights; it builds a verified JSONL dataset (`OPENROUTER_API_KEY` read from env only).
- `emit_wasm` targets numeric `i64`/`f64` control flow and calls (`strings`/WASI imports are not emitted yet); `sha1_bytes` is strictly for RFC 6455 WebSocket handshakes (use SHA-256 for security); textbook `u64` RSA is educational math only.
- Arbitrary-precision BigInt beyond `u128`/`i128`, CDCL SAT, full Z3-class SMT, and live TLS sockets are not yet implemented.

