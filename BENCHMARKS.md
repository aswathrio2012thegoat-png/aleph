# Aleph v0.3.0 Benchmark Report (Bug-Fixed + 3000-Token Multi-Domain Suite)

All numbers below were measured directly on this Linux VM (`rustc 1.100.0`, `python 3.12.16`, `node v22.23.5`, `aleph v0.3.0` release binary: **799 KB / 0.78 MB**, zero external crates).

## 1. Bugs Found, Root Causes & Fixes (v0.2 → v0.3.0)

| # | Failure Found | Root Cause | Fix |
|---|---|---|---|
| 1 | `for i in 1..=n` parse error (`E107`) | Only exclusive `..` existed in lexer/AST/VM | Added `DotDotEq`, `ExprKind::RangeInclusive`, `inclusive` on `Stmt::For` across lexer, parser, printer, AI codec, types, pruner, and VM |
| 2 | `m: float { m >= 0 } kg` parse error (`E101`) | `looks_like_inline_refine()` only accepted `,` or `)` right after `}` | Skips optional unit tokens after `}` before checking `,` or `)` |
| 3 | `m: float kg { m >= 0 }` parse error (`E101`) | `parse_type()` did not check inline `{ pred }` after a unit | Now permits units either before or after `{ pred }` |
| 4 | `s += i` / `-=` / `*=` / `/=` parse error | Compound assignment operators were missing | Tokenized and desugared cleanly in `parser.rs` |
| 5 | False refutation `result = -5.0` on unbounded `kinetic_energy` | `eval_interval` lost parity on `(0.5*m*v)*v`, then `check_fn` probed un-substituted free `result` | Added multiplicative-chain parity flattening (`eval_mul_chain_interval`) and removed free-`result` fallback probing |
| 6 | `b != 0 && (10 / b > 0)` falsely refuted & crashed at runtime | `types.rs` didn't assume LHS in RHS of `&&`/`||`, and VM evaluated both sides eagerly | Added path-sensitive `&&`/`||` checking and true short-circuit jump bytecode |
| 7 | `min`/`max` ignored 3rd+ args | VM builtins only read `args[0]` and `args[1]` | Made `min`/`max` variadic over all arguments |
| 8 | `strict: true` CAD allowed bed overflow | `cmd_build` checked `!mr.watertight` without `!mr.bed_fit` | Enforced `!mr.watertight || !mr.bed_fit` |
| 9 | `distill` dropped `mut y = 10` before `y = x + 1` | Backward dead-let ignored later `Stmt::Assign` in the same block | Protected any binding targeted by a subsequent assignment |
| 10 | `if x <= bal { bal - x } else { 0 } >= 0` falsely refuted | `prove_expr` didn't split `if-expr` branches under path conditions | Added path-sensitive `BranchSplit` rule in `prove_expr` |

Also verified `eval_concrete` checks local env before `pi`/`tau`/`e` constants.

## 2. Re-Score: Previous 36-Submission Benchmark (`bench/eval_models.py`)

| Language | v0.2 Pass Rate | **v0.3.0 Pass Rate** | Total LOC | Total Bytes | Total Est. Tokens |
|---|---:|---:|---:|---:|---:|
| **Aleph v0.3.0** | 7 / 9 (77.8%) | **9 / 9 (100.0%)** | **112** | **2,056** | **818** |
| Python 3.12 | 8 / 9 (88.9%) | 8 / 9 (88.9%) | 225 | 6,193 | 2,132 |
| Node.js 22 | 8 / 9 (88.9%) | 8 / 9 (88.9%) | 208 | 6,094 | 2,346 |
| Rust 1.100 | 8 / 9 (88.9%) | 8 / 9 (88.9%) | 232 | 6,704 | 2,627 |

## 3. New 3,000-Token Unified Multi-Domain Benchmark (`bench/eval_3000.py`)

Each of the 3 live model tiers (`flash_lite`, `flash`, `pro`) wrote **one single self-contained program** per language covering:
1. `safe_div`, `sum_to(100)`, `fib(15)`, `kinetic_energy(10, 20)`, `min(9, 4, 2)`
2. Pythagorean / AM-GM verification (`prove` in Aleph; runtime assertions elsewhere)
3. Reactive balance ledger (`balance = 1000`, `inv balance >= 0`, `add`, `spend` clamped at `0`)
4. Watertight 12-tooth spur gear (`r=19mm, h=8mm, bore=4.2mm`, grounded at `z=0`)

| Model | Language | LOC | Bytes | Est. Tokens | Total ms | Status | Detail |
|---|---|---:|---:|---:|---:|---|---|
| `flash_lite` | **Aleph** | 60 | 1,350 | **496** | 95.5 | **PASS** | 7 proved, 0 refuted, 1 unproved \| `WT=ok` \| app + 6×CAD |
| `flash_lite` | Python | 54 | 1,381 | 452 | 24.4 | FAIL | `STL_wt=False tris=1` (stub) |
| `flash_lite` | JS | 41 | 1,280 | 504 | 59.2 | FAIL | `STL_wt=False tris=1` (stub) |
| `flash_lite` | Rust | 32 | 1,314 | 540 | 210.9 | FAIL | `STL_wt=False tris=1` (stub) |
| `flash` | **Aleph** | 64 | 1,420 | **505** | 102.1 | **PASS** | 13 proved, 0 refuted, 1 unproved \| `WT=ok` \| app + 6×CAD |
| `flash` | Python | 76 | 3,406 | 1,293 | 50.5 | PASS | `STL_wt=True tris=768` |
| `flash` | JS | 42 | 2,756 | 1,345 | 90.8 | PASS | `STL_wt=True tris=768` |
| `flash` | Rust | 46 | 2,842 | 1,427 | 342.6 | PASS | `STL_wt=True tris=768` |
| `pro` | **Aleph** | 61 | 1,368 | **532** | 96.5 | **PASS** | 13 proved, 0 refuted, 1 unproved \| `WT=ok` \| app + 6×CAD |
| `pro` | Python | 57 | 3,043 | 1,343 | 59.0 | PASS | `STL_wt=True tris=576` |
| `pro` | JS | 29 | 2,609 | 1,455 | 77.5 | PASS | `STL_wt=True tris=576` |
| `pro` | Rust | 23 | 2,734 | 1,597 | 396.7 | PASS | `STL_wt=True tris=576` |

**Aggregate (3000-token unified suite):**
- **Aleph v0.3.0**: **3 / 3 (100.0%)**, avg **511 est. tokens** (includes `app` HTML + 6 CAD formats `.obj`/`.stl`/`.3mf`/`.step`/`.svg`/`_3d.html`)
- **Python 3.12**: **2 / 3 (66.7%)**, avg passing **1,318 tokens** (**2.6×** Aleph)
- **Node.js 22**: **2 / 3 (66.7%)**, avg passing **1,400 tokens** (**2.7×** Aleph)
- **Rust 1.100**: **2 / 3 (66.7%)**, avg passing **1,512 tokens** (**3.0×** Aleph)

## 4. 28 Open-Source AI Models Harness (`bench/run_25_oss_models.py`)
**Status: Ready, NOT yet executed against external APIs.** This VM has 4 vCPUs, 15 GiB RAM, no GPU, no Ollama/vLLM, and no API keys configured — so zero open-source external model numbers are fabricated here.

The harness is pre-configured with **28 open-source coding models** (Qwen3/2.5-Coder, DeepSeek V3/R1, Llama 4/3.3/3.1, Mistral/Codestral/Devstral, Gemma 3/2, Phi-4, GLM-4.5, Kimi K2, MiniMax M2, Nemotron, Granite 4.0) at `--max-tokens 3000`:
```bash
python3 /home/antigravity/aleph/bench/run_25_oss_models.py --list
python3 /home/antigravity/aleph/bench/run_25_oss_models.py --provider openrouter --max-tokens 3000
```
