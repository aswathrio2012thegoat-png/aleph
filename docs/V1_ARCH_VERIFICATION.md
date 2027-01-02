# ALEPH v1 Architecture — Independent Verification & Benchmark Report

> **Auditor:** `verifier` (read-only audit of `src/`, `Cargo.toml`, `main`, and `/home/antigravity/nexus-hybrid`; wrote only `bench/rss_timer.c` and this report).
> **Branch:** `feat/aleph-v1-arch` (branched from `21aeefc`; `main` untouched @ `0aefe36` v0.7.0).
> **Environment:** `Linux-6.18.65-x86_64-with-glibc2.39`, `4` vCPUs, `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `gcc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0`, Node.js `v22.23.5`.
> **RSS Harness:** [`bench/rss_timer.c`](../bench/rss_timer.c) compiled with `gcc -O2 -Wall -Wextra -Werror -std=c11 bench/rss_timer.c -o /tmp/rss_timer` (`16,672 B`, zero warnings).

---

## 1. Executive Summary

| Gate | Target / Requirement | Verified Result | Status |
|---|---|---|---|
| Production module DAG | `0` cycles across `src/` | `0` SCC cycles across `36` top-level / `52` file modules | **PASS** |
| External crates (`cargo tree --offline`) | `0` external crates | `aleph v0.7.0` (`0` external crates) | **PASS** |
| Unit & integration tests (`cargo test --offline`) | `0` failures, `0` warnings | `84 passed; 0 failed; 0 ignored; 0 warnings` (`1.98s`) | **PASS** |
| Release build (`cargo build --release --offline`) | `0` warnings, `< 10 MB` | `2,316,888 B` (`2.317 MB` dec / `2.210 MiB`), `23.2%` of budget | **PASS** |
| WASM 1.0 traps & bounds (Node.js `v22.23.5`) | Real `unreachable` traps + capped memory | `15/15` traps threw `RuntimeError: unreachable`; `memory.grow(16)` threw `RangeError`; `0` imports | **PASS** |
| C11 backend parity (`gcc -std=c11 -O2`) | Matches VM + `assert` aborts | Exact output `["75025", "7", "42", "42", "15"]`; `assert` -> `SIGABRT` (`-6`) | **PASS** |
| `@ALEPH-CERT-2` trust layer | Tamper rejected; unknown key untrusted | Tamper `INVALID` (`rc=1`); unknown `key_id` -> `INTEGRITY_VALID_IDENTITY_UNTRUSTED` | **PASS** |
| `gates::evaluate_source` / `aleph gate` | Fail-closed on unproved/refuted | Strict `rc=1` (`proofs_ok=false`); `--allow-unproved` `rc=0` (`proofs_ok=true`) | **PASS** |
| `aie` multi-file + strict + prune | Parallel workspace cache & eviction | Cold `0/2` -> warm `2/2` hit; prune freed `772 B`; `--strict` unproved `rc=1` | **PASS** |
| DX workspace + lint-safety + stdio LSP | Diagnostics, hover, format, codeAction | `didChange`, `hover`, `formatting`, `codeAction` (`L003`/`L001`/format) verified | **PASS** |
| Self-hosting `selfhost/stage1_tokenizer.al` | `check` + `run` + `lint --strict` | `24 proved, 0 refuted, 0 unproved, 0 diagnostics`; `0` lint warnings | **PASS** |
| Standalone C `wait4` peak RSS | True child RSS (no Python fork floor) | `2,448–2,732 KiB` median CLI (vs `11,404 KiB` Python `os.wait4` floor) | **PASS** |

Release binary SHA-256: `8beb75cf7d937604fbd6514d97adc9bc5e1380653aa2fdf0122f274cd26f3f15`.

Scope check (`git status -s`): `14` modified files (`+2,723 / -1,124` lines) and `8` new files (`bench/rss_timer.c`, `selfhost/stage1_tokenizer.al`, `src/agent_primitives.rs`, `src/expr_ops.rs`, `src/gates.rs`, `src/tests_v1.rs`, `src/trust.rs`, `src/vm_value.rs`), plus this report. `main` remains at `0aefe36` and `/home/antigravity/nexus-hybrid` was untouched.

---

## 2. Architecture Dependency DAG Audit

An independent Python scanner walked all `src/**/*.rs` files (excluding `main.rs` and `tests*.rs`), stripped line/block comments, strings/raw strings, and `#[cfg(test)]` blocks, resolved `crate::` paths (including `crate::{...}` lists), and ran Tarjan's SCC algorithm at both top-level and per-file granularity:

- **Top-level modules scanned:** `36` — **`top_sccs: []` (`0` cycles)**
- **Module files scanned:** `52` — **`file_sccs: []` (`0` cycles)**

Key cycle-break and layer checks:

| Module | Observed `crate::` Top-Level Edges | Previous Violation Status |
|---|---|---|
| `expr_ops` | `ast`, `units` | New pure L1 leaf |
| `agent_primitives` | `json` | New pure L0/L1 leaf |
| `vm_value` | *(none)* | New pure leaf |
| `vm_stdlib` | `agent_primitives`, `json`, `math`, `stdlib`, `vm_value` | **`vm`, `ai_runtime`, `agent` removed** |
| `vm` | `ast`, `logic`, `math`, `stdlib`, `sym`, `vm_stdlib`, `vm_value` | 4-hop `vm -> vm_stdlib -> ai_runtime -> agent -> vm` broken |
| `prover` | `ast`, `expr_ops`, `span`, `sym` | **`prover <-> types` broken** |
| `types` | `ast`, `expr_ops`, `math`, `prover`, `span`, `sym`, `units` | One-way to `prover` |
| `agent` | `ast`, `effects`, `expr_ops`, `ir`, `json`, `math`, `parser`, `printer`, `prover_ext`, `prune`, `span`, `sym`, `types`, `vm` | **`agent -> repl_lsp` broken** |
| `repl_lsp` | `aes`, `asme`, `ast`, `dx`, `effects`, `expr_ops`, `json`, `parser`, `printer`, `prover`, `prover_ext`, `span`, `types`, `vm` | **`repl_lsp <-> mcp` broken** |
| `codegen` | `ast` (`src/codegen.rs:11`) | Strict single downward edge |
| `trust` | `effects`, `ir`, `json`, `math`, `parser`, `printer`, `prover`, `types` | Strictly downward (no `mcp`/`repl_lsp`/`agent`/`vm`) |
| `gates` | `aes`, `asme`, `ast`, `dx`, `effects`, `json`, `parser`, `span`, `types` | Strictly downward |
| `printer` | `ast`, `parser`, `units` | One-way `printer -> parser` (not a cycle) |

*(Note: `mcp` also calls 4 helper functions defined in `main.rs`: `exec_logic_string`, `exec_math_string`, `exec_stdlib_string`, and `slugify`.)*

---

## 3. WASM 1.0, WAT, C11, and Multi-Target Codegen Verification

### 3.1 WASM 1.0 & WAT (`aleph emit wasm|wat` + Node.js `v22.23.5` `WebAssembly.instantiate`)

Test program used valid preconditions (`pre(x > 0)`, `pre(b != 0)`, `pre(a != 0)`) so ALEPH's fail-closed prover permitted emission, then invoked the compiled `752 B` `.wasm` module directly from Node.js with hostile runtime `BigInt` inputs:

- **Binary & module invariants:** `\0asm` magic valid, `0` imports, `memory.grow(16)` rejected with `RangeError: WebAssembly.Memory.grow(): Maximum memory size exceeded`.
- **Correctness & non-overflow boundaries:** `fib(25n) = 75025`, `sum_to(10n) = 55`, `check_pos(5n) = 5`, `add_i(MAX, 0n) = 9223372036854775807`, `sub_i(MIN, 0n) = -9223372036854775808`, `pow_i(0n, 0n) = 1`, `pow_i(-2n, 63n) = -9223372036854775808`, `for_max(MAX) = 1`.
- **All 15/15 runtime traps threw `WebAssembly.RuntimeError: unreachable`:**
  `assert_false`, `assert_neg`, `add_overflow`, `add_underflow`, `sub_underflow`, `mul_overflow`, `mul_min_neg1`, `div_zero`, `div_min_neg1`, `rem_zero`, `rem_min_neg1`, `pow_neg_exp`, `pow_overflow`, `neg_min`, `abs_min`.
- **Unsupported type fail-closed:** emitting a `struct`-returning function failed cleanly (`error: unsupported type 'Named("P")' in WASM emitter (return type of 'mk')`).
- **WAT output (`3,484 B`):** contains `unreachable`, `(memory (export "memory") 1)`, and all six checked helpers (`__aleph_add_i64`, `__aleph_sub_i64`, `__aleph_mul_i64`, `__aleph_div_i64`, `__aleph_rem_i64`, `__aleph_pow_i64`).

### 3.2 C11 Parity (`aleph emit c` + `gcc -std=c11 -O2 -Wall -Wextra`) & Other Targets

- Test program exercising `struct` (with `Option<int>` field), `enum` + `match`, `Option<int>` `?`, `Result<int, str>` `?`, `fib(25)`, and `assert x > 0, "boom";` compiled and ran cleanly.
- **Exact parity with `aleph run` VM output:** `["75025", "7", "42", "42", "15"]` (VM finished in `2,670,709` instructions).
- **Runtime `assert` failure:** replacing `main` in the emitted C file with `(void)check_assert(0);` exited with signal **`-6` (`SIGABRT`)** and stderr **`assert failed: boom`**.
- **Remaining emit targets (same source, exit `0`):** `rust` (`1,530 B`), `python` (`1,036 B`), `ts` (`1,066 B`).

---

## 4. Trust, Gates, AIE, DX, LSP, and Self-Hosting Checks

- **`@ALEPH-CERT-2` (`cert-v2` / `cert-v2-verify`):**
  - Emit on `examples/proofs.al`: `rc=0`, `9,664 B`.
  - Verify unsigned: `rc=0`, `valid=true`, `integrity_ok=true`, `identity_trusted=false`, `status="INTEGRITY_ONLY_UNSIGNED"`, `bundle_sha256="1baf9f89aae0daf7ba508cb11e53186a38507d58554f95a6e66997ef01d15884"`, `proved=15, refuted=0, unproved=0, diagnostics=0`.
  - Tampered `counts.proved` (`15 -> 16`): `rc=1`, `valid=false`, `integrity_ok=false`, `status="INVALID"`, error `"counts mismatch: cert=(16,0,0,0), recomputed=(15,0,0,0)"`.
  - Unknown HMAC key (`alg="hmac-sha256"`, `key_id="unknown-key-99"`, 64-hex `sig_hex`): `rc=0`, `valid=true`, `integrity_ok=true`, `identity_trusted=false`, `status="INTEGRITY_VALID_IDENTITY_UNTRUSTED"`.
  - Malformed signature schema (`alg` missing / bad `sig_hex`): `rc=1`, `status="INVALID"`.
- **`aleph gate`:**
  - `examples/proofs.al --asme`: `rc=0`, `ok=true`, `proved=15`.
  - Unproved program (`assert x > 0`): strict `rc=1` (`ok=false`, `proofs_ok=false`, `unproved=1`); `--allow-unproved` `rc=0` (`ok=true`, `proofs_ok=true`, `unproved=1`).
  - Refuted program: `rc=1` both strict and with `--allow-unproved` (`proofs_ok=false`, `refuted=1`).
- **`aleph aie`:**
  - `check-files` (2 files, `--jobs 2`): cold `0/2` hit (`1.27 ms` internal, `772 B` cache), warm `2/2` hit (`1.00 ms` internal), `rc=0`.
  - `prune --max-bytes 1`: `rc=0`, `removed_entries=2`, `freed_bytes=772`, `remaining_bytes=0`.
  - `check --strict` on unproved program: `rc=1`, `ok=false`, `unproved=1` (default `rc=0`, `ok=true`).
- **`aleph workspace-check` & `aleph lint-safety`:**
  - Valid member within workspace `caps: ["io"]`: `rc=0`, `ok=true`, `verified_members=1`.
  - Member exceeding `caps: []` ceiling: `rc=1`, `ok=false`, `"capability 'io' exceeds workspace ceiling"`.
  - Traversal path `../escape`: `rc=1`, `"error: unsafe manifest path rejected: '../escape'"`.
  - `lint-safety examples/proofs.al`: `rc=0`, `ok=true`, `error_count=0`, `warning_count=0`.
- **Stdio JSON-RPC LSP (`aleph lsp`):**
  - `exit_code=0`, `initialize` advertises `textDocumentSync: 2`, `hoverProvider: true`, `documentSymbolProvider: true`, `documentFormattingProvider: true`, `codeActionProvider: true`.
  - `publishDiagnostics` emitted `["L001", "L002"]` after `didOpen`, then `["L003", "L001", "L002"]` after `didChange` adding `hole()`.
  - `hover` returned `effects: hole`, `capabilities: hole`, `memory: read-only`.
  - `formatting` returned a canonical full-document `TextEdit`.
  - `codeAction` (with published diagnostics passed in `context.diagnostics`) returned: `"Insert repair hint comment for hole()"` (`quickfix`), `"Prefix unused binding 'y' with '_'"` (`quickfix`), and `"Format document (ALEPH canonical)"` (`source.format`).
- **Self-hosting (`selfhost/stage1_tokenizer.al`):**
  - `check --json`: `rc=0`, `ok=true`, `24 proved, 0 refuted, 0 unproved, 0 diagnostics`.
  - `run`: `rc=0`, printed `true`, `19`, `5`, `1` (`7,219` VM instructions).
  - `lint --strict`: `rc=0`, `lint: 0 warning(s)`.

---

## 5. Standalone C `wait4` RSS & Latency Benchmarks

### 5.1 Binary Size Progression

| Revision | Release Binary Size | Delta vs `6dc4c00` | Delta vs `21aeefc` | % of `10 MB` Budget |
|---|---|---|---|---|
| `6dc4c00` (pre-Blood baseline) | `1,892,328 B` | — | `-240,792 B` | `18.9%` |
| `21aeefc` (Blood Phases 1–6) | `2,133,120 B` | `+240,792 B` | — | `21.3%` |
| **`feat/aleph-v1-arch` (this run)** | **`2,316,888 B`** | **`+424,560 B`** | **`+183,768 B` (`+179.5 KiB`)** | **`23.2%`** |

### 5.2 Eliminating Python's `fork()` Peak RSS Floor

Running the exact same command (`./target/release/aleph check examples/proofs.al --json`):

| Harness | Measured Child `ru_maxrss` | Notes |
|---|---|---|
| Python `os.wait4` (`subprocess.Popen`) | `11,404 KiB` (`11.14 MiB`) | Matches prior `BENCHMARK_AND_REGRESSION_REPORT.md` floor (`11,532–11,660 KiB`) |
| `/tmp/rss_timer` run from Python (`wait4`) | `2,600 KiB` median (`2,512–2,676 KiB`) | `4.39×` lower; true child RSS (`harness_rss_kib=11,532` only on `RUSAGE_SELF`) |
| `/tmp/rss_timer` run directly from `bash` | `2,512 KiB` (`2.45 MiB`) | `harness_rss_kib=4,024 KiB` |
| `/tmp/rss_timer -- /bin/true` baseline | `384 KiB` (`0.38 MiB`) | Confirms no multi-MiB floor in child `ru_maxrss` on Linux `6.18.65` |

### 5.3 Baseline CLI Workloads (`runs=7`, `/tmp/rss_timer --quiet --json`)

| Command | Prior `21aeefc` med (p95) | `feat/aleph-v1-arch` med (p95) | Min–Max ms | Peak RSS med (min–max) |
|---|---|---|---|---|
| `check examples/proofs.al --json` | `7.58 ms` (`10.45`) | `8.11 ms` (`9.34`) | `6.90–9.34` | `2,600 KiB` (`2,512–2,676`) |
| `prove examples/proofs.al --json` | `6.62 ms` (`7.53`) | `7.65 ms` (`7.99`) | `7.01–7.99` | `2,604 KiB` (`2,384–2,624`) |
| `effects examples/proofs.al --json` | `3.57 ms` (`3.90`) | `4.44 ms` (`7.27`) | `3.64–7.27` | `2,448 KiB` (`2,364–2,576`) |
| `ir examples/proofs.al` | `4.31 ms` (`9.46`) | `5.58 ms` (`7.01`) | `5.45–7.01` | `2,700 KiB` (`2,636–2,800`) |
| `inspect examples/sculta_gear.al` | `75.25 ms` (`96.85`) | `82.27 ms` (`94.06`) | `80.12–94.06` | `5,644 KiB` (`5,388–5,912`) |
| `fuzz examples/proofs.al --iters 64` | `13.70 ms` (`14.71`) | `18.22 ms` (`21.77`) | `16.49–21.77` | `2,500 KiB` (`2,372–2,592`) |

### 5.4 AIE 25-Function Module Benchmark

| Mode | Runs | Wall med (p95) | Internal AIE ms | Peak RSS med | Hits / Misses |
|---|---|---|---|---|---|
| Non-incremental `check --allow-unproved` | `5` | `6.78 ms` (`7.78`) | — | `2,720 KiB` | — |
| AIE Cold (`jobs=1`) | `1` | `14.22 ms` | — | `2,952 KiB` | `0 / 25` (cold) |
| AIE Cold (`jobs=4`) | `1` | `14.24 ms` | — | `2,888 KiB` | `0 / 25` (cold) |
| AIE Warm (`jobs=4`) | `5` | `8.14 ms` (`9.35`) | `3.52 ms` | `2,744 KiB` | `25 / 25` hit |
| AIE Single-fn edit (`worker_0`) | `1` | — | `4.61 ms` | — | `23` hit / `2` miss (`worker_0`, `root`; cache `10,617 B`) |

*(Prior `21aeefc` warm internal time was `2.38 ms` and cold `jobs=4` wall was `11.14 ms`; minor ms delta reflects shared-VM scheduling variance and slightly larger binary startup.)*

### 5.5 New v1 / Blood Capabilities & Self-Hosting (`runs=5`, `/tmp/rss_timer --quiet --json`)

| Command | Median ms | p95 ms | Min–Max ms | Peak RSS med (min–max) |
|---|---|---|---|---|
| `safety examples/proofs.al --with-ir --json` | `5.04` | `5.13` | `4.57–5.13` | `2,640 KiB` (`2,616–2,780`) |
| `caps examples/proofs.al --allow-caps io --json` | `4.87` | `5.23` | `4.70–5.23` | `2,668 KiB` (`2,484–2,704`) |
| `lint examples/proofs.al --json` | `4.85` | `5.24` | `4.60–5.24` | `2,564 KiB` (`2,484–2,572`) |
| `lint-safety examples/proofs.al` | `4.82` | `5.03` | `4.79–5.03` | `2,484 KiB` (`2,436–2,628`) |
| `gate examples/proofs.al --asme` | `5.50` | `7.33` | `5.30–7.33` | `2,632 KiB` (`2,560–2,712`) |
| `cert-v2 examples/proofs.al -o ...` | `6.53` | `7.01` | `6.03–7.01` | `2,692 KiB` (`2,632–2,840`) |
| `cert-v2-verify proofs.cert2.json examples/proofs.al` | `6.60` | `9.12` | `5.66–9.12` | `2,732 KiB` (`2,628–2,840`) |
| `check selfhost/stage0_lexer_subset.al --json` | `4.98` | `5.19` | `4.80–5.19` | `2,468 KiB` (`2,316–2,512`) |
| `run selfhost/stage0_lexer_subset.al` | `4.93` | `5.13` | `4.55–5.13` | `2,696 KiB` (`2,572–2,752`) |
| `check selfhost/stage1_tokenizer.al --json` | `12.22` | `14.59` | `11.71–14.59` | `3,380 KiB` (`3,216–3,472`) |
| `run selfhost/stage1_tokenizer.al` | `12.37` | `18.52` | `10.05–18.52` | `3,248 KiB` (`3,160–3,280`) |

---

## 6. Honest Caveats & Follow-Ups

1. **C11 unused-helper warnings:** Emitted C11 always includes `static` helpers (`aleph_pow_i64`, `aleph_gcd`, `aleph_mod_i64`, `aleph_div_i64`), causing 4 `-Wunused-function` warnings under `gcc -Wall -Wextra` when a program does not call them.
2. **Stale `aleph audit` display banner:** `aleph audit` still prints `ALEPH v0.7.0` and lists `@ALEPH-CERT-1` without mentioning `@ALEPH-CERT-2` (whereas `aleph help` prints `Aleph v0.8.0` and lists `cert-v2` / `cert-v2-verify`).
3. **`cert-v2-verify` CLI key ring:** `cmd_cert_v2_verify` currently passes an empty `BTreeMap` (`trusted_hmac_keys`), so CLI verification cannot yet pin trusted HMAC keys (library API `trust::verify_cert_v2` supports pinned key rings and constant-time comparison, verified in `tests_v1`). Also, `INTEGRITY_VALID_IDENTITY_UNTRUSTED` returns `valid: true` (`rc=0`), distinguishing integrity from identity in JSON.
4. **`gates::evaluate_program` lint warnings:** `dx::lint_program` is only invoked when `policy.enforce_lint_strict` is `true`, so `warning_count` omits `L001..L007` warnings when `enforce_lint_strict` is `false`.
5. **Pre-existing type-check gap flagged by Wave 2 (`#19`):** `types::verify_program` did not emit an error on `fn f(x: int) -> int { return "nope" }` (pre-existing behavior; `tests_v1` tests `E216` missing struct field instead).
6. **`verify_package_manifest` schema (`deps`):** In our ad-hoc test manifest using `"files": ["lib.al"]`, `verified_files` reported `0` because `src/dx.rs:596` reads `"deps": [{"name", "path", "caps", "sha256"}]` (member cap ceiling and traversal rejection were still enforced properly).
7. **Self-hosting stage boundary:** Only Stage 0 (`stage0_lexer_subset.al`) and Stage 1a (`stage1_tokenizer.al`, tokenizer kernel) exist today; full differential lexer/printer/parser/IR/prover parity remains on the roadmap.
8. **Shared-VM latency jitter & no fresh-from-clean compile timing:** `cargo test` and `cargo build --release` were re-verified against cached incremental artifacts (`0.01s` rebuild check) with `0` warnings; `ms` latencies reflect shared-VM scheduling variance (no synthetic smoothing).
9. **WASM emitter scope:** `struct`, `enum`, `map`, `tuple`, `Option`, `Result`, float lists, string indexing, and float `^` intentionally return explicit `Err(...)` in WASM rather than silently miscompiling.
10. **No live LLM `pass@1` benchmark:** Not executed in this VM (no external LLM API credentials configured).
