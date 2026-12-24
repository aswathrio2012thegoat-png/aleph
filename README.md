# ALEPH (`aleph`) v0.5.0 — AI-Native Language, Proof Engine & Universal AI-Agent Plugin

[![Core Size](https://img.shields.io/badge/binary-0.966_MB_%2F_10_MB_budget-brightgreen)](#measured-benchmarks)
[![Dependencies](https://img.shields.io/badge/rust_deps-0-blue)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-12_tools_%7C_stdio_JSON--RPC-purple)](docs/MCP_PLUGIN.md)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

A self-contained, AI-native programming language, formal verification engine, pure-Rust Math & Logic suite, Universal Shared `IR1`, Sculta-Pipe 3D CAD toolchain, **and universal MCP / function-calling plugin for AI agents** — compiled into a single **`0.966 MB` (`989.54 KB` / `1,013,288 bytes`)** binary using **`9.7%` of the `10.00 MB` core budget**, with **zero external Rust crates**.

## Use ALEPH in Any AI Agent (`plugin/`)

```bash
cargo build --release
bash plugin/adapters/install.sh   # installs ~/.local/bin/aleph + ~/.agents/skills/aleph/SKILL.md
```

- **MCP Clients (Claude Desktop, Claude Code, Cursor, VS Code Copilot, Windsurf, Cline, Zed, Continue):**
  - Root [`.mcp.json`](.mcp.json) & [`.claude-plugin/plugin.json`](.claude-plugin/plugin.json) + ready configs in [`plugin/mcp/`](plugin/mcp/).
  - Runs natively via `aleph mcp` (12 tools, 3 resources, 2 prompts, zero Python/Node/Docker needed).
- **Portable Agent Skill:** [`plugin/skill/SKILL.md`](plugin/skill/SKILL.md) (Antigravity, Claude Code, Codex, Agent Skills).
- **OpenAI / OpenRouter / Groq / vLLM / Ollama / Anthropic / Gemini:** synchronized schemas in [`plugin/schemas/`](plugin/schemas/).
- **GPT Actions / LangChain / CrewAI / HTTP Agents:** zero-dep Python adapter & OpenAPI 3.1 server:
  ```bash
  python3 plugin/adapters/aleph_plugin.py serve --port 8765
  ```
See [`plugin/README.md`](plugin/README.md) and [`docs/MCP_PLUGIN.md`](docs/MCP_PLUGIN.md).

## Foundational Architecture

1. **Mathematics Engine (`src/math/`, 7 modules, 2,824 lines)** — `foundational` (exact `Rat`, `Complex`, deterministic u64 Miller-Rabin, Pollard-rho, CRT, totient, `fib_u128`), `algebra` (LU `Matrix`/Jacobi eigen, `Poly1`, `Fp`, group axioms, N-D `Tensor`), `geometry` (`Vec2`/`Vec3`, convex hull, ray-sphere, perspective 4×4, Poincaré/spherical, curvature/torsion, simplicial Euler/Betti-0), `calculus` (symbolic `diff_sym`, Taylor, Simpson, Gauss5, grad/div/curl/laplacian, RK4 ODE, 1D heat PDE, Newton, Cauchy contour), `prob_stats` (moments, Normal/Binomial/Poisson, discrete & Beta-Binomial Bayes, OLS $R^2$, Shannon/KL bits), `discrete_adv` (combinatorics, sets/category axioms, Graph algorithms, golden/GD/Adam/Simplex LP, 2×2 Nash, chaos/fractals), `applied` (relativity/gas/harmonic, 2-link FK/IK, PID/Kalman, radix-2 FFT/IFFT, FIPS 180-4 SHA-256, HMAC-SHA256, DH, educational textbook u64 RSA).
2. **Logic Engine (`src/logic/`, 4 modules, 1,320 lines)** — `propositional` (parser, NNF, CNF, Tseitin, DPLL SAT, tautology/contradiction/equivalence), `fol` (Robinson unification w/ occurs check, Horn/Datalog forward-chaining & contradiction detection, AC-3+MRV CSP, STLC type logic), `temporal_modal` (finite-trace LTL `X`/`F`/`G`/`U`/`R`, Kripke modal `□`/`◇` & T/B/4/D/S4/S5 frame checks), `bridge` (DPLL(T)-lite Math↔Logic consistency over `src/prover.rs`).
3. **Universal Shared IR (`src/ir.rs`) & Hardened Compiler** — `IR1` lowering, ground math folding, Tarjan SCC / Kahn topo analysis, propositional precondition SAT warnings, lossless S-expression round-tripping, hyper-math prover (`UnitGroup`, `SymbolicAlgebra`, `SumOfSquares`, `RadicalSOS`, `BranchSplit`, `FourierMotzkin`, `IntervalBnB`, `Totality`, `own` linearity), semantic necessity distiller (`aleph distill`), bijective `@ALC1` wire codec (`aleph pack`/`unpack`, **43.3% smaller** on `examples/proofs.al`), and preserved domain kernels (`app`/`web`, `game`, Sculta-Pipe CAD `.obj`/`.stl`/`.3mf`/`.step`/`.svg`, `video` `.gif`/`.wav`).

## CLI Quick Start

```bash
cargo test
./target/release/aleph audit
./target/release/aleph mcp
./target/release/aleph prove examples/proofs.al
./target/release/aleph run examples/proofs.al
./target/release/aleph distill examples/bloated.al -o dist/distilled.al
./target/release/aleph ir examples/proofs.al
./target/release/aleph math prime 2305843009213693951
./target/release/aleph math factor 1000000016000000063
./target/release/aleph logic sat "(a | b) & (!a | c) & (!b | !c)"
./target/release/aleph inspect examples/sculta_gridfinity.al
./target/release/aleph build examples/sculta_gear.al -o dist
```

## Measured Benchmarks
- **Core footprint:** **`0.966 MB`** single binary in v0.5.0 incl. MCP server (`9.7%` of `10.00 MB` budget); v0.4.0 CLI peak RSS **`1.32–1.74 MB`** (standalone C `wait4` probe) vs `6.88 MB` Python 3.12 / `27.24 MB` Node.js 22.
- **`fib(18)` median (v0.4.0):** Aleph (parse+verify+VM) **`6.049 ms`** vs Python `22.131 ms` vs Node `61.644 ms` vs C `1.997 ms` run (`+213.61 ms` compile) vs Rust `2.693 ms` run (`+154.47 ms` compile).
- **`sha256("abc")` CLI (v0.4.0):** Aleph **`2.853 ms`** vs Python `hashlib` `26.657 ms` vs Node `crypto` `63.589 ms`.
- **Tests:** **`21 passed; 0 failed`** (`cargo test`). See [ARCHITECTURE.md](ARCHITECTURE.md), [BENCHMARKS.md](BENCHMARKS.md), [OSS_BENCHMARK_30.md](OSS_BENCHMARK_30.md), and [bench/v04_bench_results.json](bench/v04_bench_results.json).

## Repository Layout
```text
src/               Pure-Rust compiler, math/, logic/, ir.rs, json.rs, mcp.rs, vm.rs, domains/
plugin/            Universal AI-agent bundle (mcp/, schemas/, adapters/, skill/)
.github/           CI workflow, issue & PR templates
docs/              LANGUAGE_SPEC.md, MCP_PLUGIN.md
examples/          Verified .al programs (proofs, CAD, app, game, video)
bench/             Reproducible benchmarks & OpenRouter :free feedback loop
datasets/          Verified JSONL dataset (seed_verified reference entries)
```

## Honest Scope
- OpenRouter `:free` inference in `bench/ai_feedback_loop.py` does **not** train model weights; it builds a verified JSONL dataset (`OPENROUTER_API_KEY` read from env only).
- Textbook `u64` RSA is strictly educational math, not production cryptography.
- Arbitrary-precision BigInt beyond `u128`/`i128`, CDCL SAT, full Z3-class SMT, and Phase 6 external backends (databases/GPU) are not yet implemented.
