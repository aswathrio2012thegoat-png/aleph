# ALEPH Architecture & Audit (`v0.7.0` current; `v0.4.0` baseline below)

> **v0.7.0 Current State:** Release binary is **`1,455,656 bytes` (`1.388 MiB` / `1.456 MB` decimal, `14.6%` of `10.00 MB` budget)** with **0 external Rust crates** and **`51 passed; 0 failed`** (`cargo test`, incl. `src/tests_adversarial.rs` and `src/tests_v07.rs`). Adds `src/stdlib.rs` (12 domains: CBOR/MsgPack/Proto, DB, QuadTree2D, PersistentMap, Bloom/LRU, ML, bounded concurrency, HTTP/WS, sandboxed FS, SHA-256 pkg digests), `src/codegen.rs` (`c`, `rust`, binary `wasm`, `wat`, `python`, `ts`), `src/prover_ext.rs` (parallel prover, contract/invariant inference, bounded quantifiers, `@ALEPH-CERT-1`), `src/agent.rs` (`--json`, `hole()`, `refine`, `fuzz`, `search`, `compat`, verified corpus generator), flat-arena iterative VM (`fib(25)` `96.03 ms` → **`51.21 ms`**, `1.88x` faster), and **19 MCP tools**. See [CHANGELOG.md](CHANGELOG.md), [README.md](README.md), and [docs/GRAMMAR_CARD.md](docs/GRAMMAR_CARD.md).

## Historical v0.4.0 Core Footprint & Target Verification

- **Release binary:** `967,328 bytes` (`944.66 KB` / **`0.923 MB`**) — **`PASS` against the `10.00 MB` core target (`9.2%` of budget used)**.
- **External dependencies:** `0` crates (`[dependencies]` empty in [Cargo.toml](file:///home/antigravity/aleph/Cargo.toml); pure Rust `std`).
- **Source size:** `16,234` Rust lines (`5,623` lines added in v0.4.0 across `src/math/`, `src/logic/`, `src/ir.rs`, `src/tests_engine.rs`).
- **Peak RSS (standalone C `wait4` probe):**
  - `aleph math prime 2305843009213693951`: **`1,348 KB` (`1.32 MB`)**
  - `aleph run examples/proofs.al`: **`1,780 KB` (`1.74 MB`)**
  - vs `python3` `fib(18)`: `7,040 KB` (`6.88 MB`), `node` `fib(18)`: `27,892 KB` (`27.24 MB`).
- **Tests:** **`20 passed; 0 failed`** (`cargo test`), zero compiler warnings.

## Three-Pillar v0.4.0 Architecture

```text
Surface Aleph (.al) / Compact Wire (.alc @ALC1) / Canonical IR (.ir1 @IR1)
                          │
                          ▼
        ┌───────────────────────────────────┐
        │ Universal Shared IR (src/ir.rs)   │  IR1 typed/constraint/dep AST
        │ fold + Tarjan SCC + DPLL SAT spec │  lossless S-exp round-trip
        └────────┬─────────────────┬────────┘
                 │                 │
   ┌─────────────▼──┐           ┌──▼───────────────┐
   │  Math Engine   │◄─────────►│   Logic Engine   │
   │  (src/math/)   │  bridge   │   (src/logic/)   │
   ├────────────────┤           ├──────────────────┤
   │ foundational   │           │ propositional    │ (Tseitin + DPLL SAT/taut/equiv)
   │ algebra        │           │ fol              │ (unify, Horn/Datalog, AC-3 CSP, STLC)
   │ geometry       │           │ temporal_modal   │ (finite LTL, Kripke □/◇, T/B/S4/S5)
   │ calculus       │           │ bridge           │ (DPLL(T)-lite ↔ prover & FM)
   │ prob_stats     │           └──────────────────┘
   │ discrete_adv   │
   │ applied        │
   └────────┬───────┘
            │
            ▼
  AI-Native Compiler & Bytecode VM (types, prover, prune, vm)
            │
            ▼
  Preserved Modular Domain Engines
  (app/web, game, Sculta-Pipe CAD .obj/.stl/.3mf/.step/.svg, video .gif/.wav)
```

## Module Inventory

### Phase 1 — Mathematics Engine (`src/math/`, 2,824 lines)
| Module | Lines | Implemented Capabilities |
|---|---:|---|
| [mod.rs](file:///home/antigravity/aleph/src/math/mod.rs) | 46 | `MathError`, `MathResult<T>`, `engine_domains()` |
| [foundational.rs](file:///home/antigravity/aleph/src/math/foundational.rs) | 447 | `gcd`/`lcm`/`egcd`/`mod_inv`/`mod_pow`, deterministic 64-bit Miller-Rabin `is_prime`, Pollard-rho `factorize`, `totient`, `crt`, `fib_u128`, exact `Rat`, `Complex` (`exp`/`ln`/`sqrt`/`pow`/`sin`/`cos`) |
| [algebra.rs](file:///home/antigravity/aleph/src/math/algebra.rs) | 549 | `Matrix` (LU det/inv/solve/rank, Jacobi symmetric eigen), `Poly1` (add/mul/deriv/integ/div_rem/gcd/quadratic_roots), `Fp`, `verify_group_axioms`, N-D `Tensor` |
| [geometry.rs](file:///home/antigravity/aleph/src/math/geometry.rs) | 180 | `Vec2`/`Vec3`, `polygon_area`, `convex_hull`, `ray_sphere_intersect`, `perspective_4x4`, `poincare_dist`, `spherical_dist`, `curve_curvature_torsion`, `simplicial_invariants` |
| [calculus.rs](file:///home/antigravity/aleph/src/math/calculus.rs) | 304 | Symbolic `diff_sym` (reuses `sym::simplify_expr`), `taylor_coeffs`, `integrate_simpson`, `integrate_gauss5`, `gradient`, `divergence`, `curl`, `laplacian`, `rk4_integrate`, `pde_heat_1d`, `newton_root`, `contour_integral_circle` |
| [prob_stats.rs](file:///home/antigravity/aleph/src/math/prob_stats.rs) | 168 | `mean`/`variance`/`std_dev`/`median`/`pearson_corr`, `erf`, `normal_pdf`/`normal_cdf`, `ln_gamma`, `poisson_pmf`, `binomial_pmf`, `bayes_discrete`, `beta_binomial_update`, `ols_linear`, `shannon_entropy_bits`, `kl_divergence_bits` |
| [discrete_adv.rs](file:///home/antigravity/aleph/src/math/discrete_adv.rs) | 767 | `factorial_u128`/`n_choose_r`/`n_perm_r`/`catalan`/`stirling2`/`integer_partitions`, set ops, `verify_category`, `Graph` (BFS/DFS/Dijkstra/Bellman-Ford/Kruskal/Topo/Cycle/Tarjan SCC/Bipartite), `golden_section_min`/`gradient_descent`/`adam_minimize`/`simplex_max`, `nash_2x2`, `logistic_lyapunov`/`mandelbrot_escape`/`lorenz_rk4` |
| [applied.rs](file:///home/antigravity/aleph/src/math/applied.rs) | 363 | `lorentz_factor`/`kinetic_energy_rel`/`ideal_gas_pressure`/`harmonic_position`, 2-link robotics FK/IK, `PidController`, `Kalman1D`, radix-2 Cooley-Tukey `fft`/`ifft`, `power_spectrum`, `hamming_window`, `convolve_1d`, FIPS 180-4 `sha256`/`hmac_sha256`, `dh_public`/`dh_shared`, textbook u64 `rsa_keygen_u64`/`rsa_transform` |

### Phase 2 — Logic Engine (`src/logic/`, 1,320 lines)
| Module | Lines | Implemented Capabilities |
|---|---:|---|
| [mod.rs](file:///home/antigravity/aleph/src/logic/mod.rs) | 19 | Submodule exports & `engine_domains()` |
| [propositional.rs](file:///home/antigravity/aleph/src/logic/propositional.rs) | 593 | `Prop` AST, parser, NNF, distributive CNF, Tseitin CNF, DPLL SAT solver (unit prop + pure literal), `is_tautology`, `is_contradiction`, `is_equivalent`, `enumerate_models` |
| [fol.rs](file:///home/antigravity/aleph/src/logic/fol.rs) | 385 | `Term`/`Atom`, Robinson unification w/ occurs check, Horn/Datalog forward-chaining `KnowledgeBase` w/ proof traces & contradiction detection, AC-3 + MRV `Csp` solver, STLC `typecheck_stlc` |
| [temporal_modal.rs](file:///home/antigravity/aleph/src/logic/temporal_modal.rs) | 176 | Finite-trace LTL (`X`, `F`, `G`, `U`, `R`), Kripke modal logic (`Box □`, `Diamond ◇`) & frame checks (T/B/4/D/S4/S5) |
| [bridge.rs](file:///home/antigravity/aleph/src/logic/bridge.rs) | 147 | `verify_bounded_forall` (prover + exact small-int fallback) & `check_math_logic_consistency` (DPLL(T)-lite over `prover::Env` & `fm_is_unsat`) |

### Phase 3 — Universal Shared IR & Compiler Integration
- [ir.rs](file:///home/antigravity/aleph/src/ir.rs) (`1,054` lines): versioned `IR1` lowering AST items (functions, proofs, globals, types, domains incl. CAD), constant & ground math folding (`is_prime`, `gcd`, `totient`), Tarjan SCC recursion cycle & Kahn topo analysis via `math::discrete_adv::Graph`, propositional precondition SAT checks via `logic::propositional::check_sat`, and lossless S-expression round-trip codec (`emit_compact` ↔ `parse_compact`).
- [vm.rs](file:///home/antigravity/aleph/src/vm.rs): exposes native Math & Logic builtins (`is_prime`, `gcd`, `lcm`, `mod_pow`, `totient`, `ncr`, `npr`, `catalan`, `fib_exact`, `normal_cdf`, `entropy_bits`, `mat_det2`, `mandelbrot`, `sha256_hex`, `sat_check`).
- [main.rs](file:///home/antigravity/aleph/src/main.rs): adds `aleph ir`, `aleph math`, `aleph logic`, and `aleph audit`.
- **Preserved v0.3.1 modules:** `span.rs`, `units.rs`, `ast.rs`, `lexer.rs`, `parser.rs`, `printer.rs` (`@ALC1`), `sym.rs`, `prover.rs`, `types.rs`, `prune.rs`, `domains/{web,game,mesh3d,cad_export,video}.rs`.

### Phase 4 — Free AI Model Feedback Loop
- [ai_feedback_loop.py](file:///home/antigravity/aleph/bench/ai_feedback_loop.py): reads `OPENROUTER_API_KEY` from env only (zero hardcoded keys), queries `:free` OpenRouter models, runs `aleph check`/`ir`/`run`/`inspect`, feeds diagnostics back for iterative repair, and logs verified JSONL records to [verified_aleph.jsonl](file:///home/antigravity/aleph/datasets/verified_aleph.jsonl) (`8` locally verified reference seeds labeled `"source": "seed_verified"`). Note: API inference does not train model weights.

### Phase 5 — Reproducible Benchmarks (`bench/bench_v04.py`, `bench/v04_bench_results.json`)
| Workload | Aleph v0.4.0 | Python 3.12 | Node.js 22 | C (`gcc -O2`) | Rust (`rustc -O`) |
|---|---:|---:|---:|---:|---:|
| `fib(18)` median wall-clock | **6.049 ms** (parse+verify+VM) | 22.131 ms | 61.644 ms | 1.997 ms run (+213.61 ms compile) | 2.693 ms run (+154.47 ms compile) |
| `sha256("abc")` CLI | **2.853 ms** | 26.657 ms | 63.589 ms | — | — |
| `is_prime(M61)` CLI | **2.653 ms** | — | — | — | — |
| `factor(1000000016000000063)` CLI | **20.867 ms** | — | — | — | — |
| SAT 3-CNF / tautology CLI | **2.874 ms / 2.818 ms** | — | — | — | — |
| Peak RSS (C `wait4` probe) | **1.32–1.74 MB** | 6.88 MB | 27.24 MB | — | — |
| Binary / runtime size | **0.923 MB** (self-contained) | ~660 MB w/ stdlib | 119.12 MB `node` | 15.9 KB output (`gcc` driver 0.98 MB excl. `cc1`/libs) | 4.49 MB output (`rustc` sysroot ~535 MB) |

### Codec Comparison (`examples/proofs.al`, `1,296 bytes`)
- **`.alc` (`@ALC1` compact AI wire format):** **`735 bytes`** (**`43.3%` saved** vs `.al`; use for minimal-token exchange).
- **`IR1` (`@IR1` canonical typed/constraint/dep S-exp):** **`2,507 bytes`** (verbose explicit tags; lossless round-trip verified).

## Honest Scope & Phase 6 Roadmap
- Not yet implemented (intentionally not claimed): arbitrary-precision BigInt beyond `u128`/`i128`, Jacobian/Hessian/RK45, non-linear general SMT (Z3-class), CDCL SAT (uses DPLL), production-grade constant-time cryptography (textbook u64 RSA is educational only), and full GPU/external database backends.
- Phase 6 domain expansion (databases, HTTP/API servers, physics/robotics simulations, richer procedural media) should attach as modular packages targeting `IR1` without inflating the `< 10 MB` core binary.
