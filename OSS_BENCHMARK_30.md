# Aleph v0.3.1 — 31 Live Open-Source AI Models Benchmark (`max_tokens = 3000`)

Measured live via OpenRouter on **2026-12-24** (**total API spend: \$0.094**; zero API keys stored in repository; zero fabricated scores).
Raw data: [`bench/oss_30_results.json`](file:///home/antigravity/aleph/bench/oss_30_results.json) (Run 1) and [`bench/oss_clean_30.json`](file:///home/antigravity/aleph/bench/oss_clean_30.json) (Run 2).

## Summary of Combined Coverage
- **31 unique live open-source models** returned real responses across 11 labs (Qwen, DeepSeek, Meta Llama, Mistral, Google Gemma, Microsoft Phi, NVIDIA Nemotron, Z.ai GLM, MiniMax, IBM Granite, Moonshot Kimi).
- **Run 1 (`bench/oss_30_results.json`)**: 25 live models responded to a single combined `max_tokens=3000` call requesting all 4 languages at once.
  - **0 / 25** produced a watertight 3D spur gear STL in Python, JS, or Rust.
  - 11 reasoning models exhausted all 3,000 tokens in hidden reasoning before emitting all 4 blocks.
  - Aleph's formal prover caught 4 real AI logic bugs (`qwen3-coder-next`, `qwen3-coder-30b-a3b-instruct`, `llama-3.3-70b-instruct`, `llama-3.1-8b-instruct`).
  - Surfaced missing SI derived units (`J`/`joule`), added in **Aleph v0.3.1** ([`units.rs`](file:///home/antigravity/aleph/src/units.rs), **802 KB** single binary).
- **Run 2 (`bench/oss_clean_30.json`)**: Clean apples-to-apples design — **1 independent `max_tokens=3000` call per language** per model (zero token starvation between languages).

## Run 2 Results — 12 Models With All 4 Language Calls Succeeding

| Language | Full Pass (`nums` + proof/app + watertight gear) | Math Numbers Only (`nums=True`) | Avg Passing Tokens |
|---|---:|---:|---:|
| **Aleph v0.3.1** | **8 / 12 (66.7%)** | **8 / 12** | **487.1** *(incl. app + 6 CAD formats)* |
| JavaScript (Node 22) | 1 / 12 (8.3%) | 5 / 12 | 2,433.0 (**5.0×** Aleph) |
| Python 3.12 | 0 / 12 (0.0%) | 5 / 12 | — |
| Rust 1.100 | 0 / 12 (0.0%) | 3 / 12 | — |

## Run 2 Results — All Non-API-Error Individual Calls

| Language | Full Pass | Avg Passing Tokens |
|---|---:|---:|
| **Aleph v0.3.1** | **12 / 19 (63.2%)** | **480.0** |
| JavaScript (Node 22) | 1 / 17 (5.9%) | 2,433.0 |
| Python 3.12 | 0 / 19 (0.0%) | — |
| Rust 1.100 | 0 / 15 (0.0%) | — |

*(Remaining calls returned `HTTP 402` credit-reservation cap under 12-way concurrency or `HTTP 429` provider rate limits.)*

### Models That Passed Aleph v0.3.1 End-to-End (12 / 19, Zero Prior Pretraining!)
1. `qwen/qwen3-coder` — **PASS (457 tok)** *(Python FAIL 2671, JS FAIL 2098, Rust FAIL 1756)*
2. `qwen/qwen3.5-9b` — **PASS (453 tok)** *(JS FAIL 3552, Rust FAIL 2809)*
3. `deepseek/deepseek-v4-flash` — **PASS (455 tok)** *(Python/JS burned 3000 tok with 0 code; Rust FAIL 2053)*
4. `deepseek/deepseek-v4.1-flash-1214` — **PASS (457 tok)** *(Python/JS/Rust all burned 3000 tok with 0 code)*
5. `meta-llama/llama-4-maverick` — **PASS (452 tok)** *(Python FAIL 1031, JS FAIL 2329)*
6. `meta-llama/llama-4-scout` — **PASS (510 tok)** *(Python FAIL `numpy` missing, JS FAIL, Rust FAIL)*
7. `meta-llama/llama-3.1-8b-instruct` — **PASS (457 tok)** *(Python/JS/Rust all FAIL)*
8. `mistralai/codestral-2508` — **PASS (498 tok)**
9. `mistralai/mistral-nemo` — **PASS (498 tok)** *(Python/JS/Rust all FAIL)*
10. `google/gemma-4-26b-a4b-it` — **PASS (552 tok)** *(JS also **PASS 2433 tok**; Python/Rust FAIL)*
11. `microsoft/phi-4` — **PASS (511 tok)** *(Python `B=0 NM=3`, JS `B=96`, Rust format error)*
12. `nvidia/nemotron-3-super-120b-a12b` — **PASS (460 tok)**

### Aleph v0.3.1 Failures Inspected (7 / 19)
- 3 reasoning models hit `finish=length` at 3,000 tokens with 0 output (`qwen3-32b`, `nemotron-3.5-lightning`, `granite-4.2-8b`)
- `z-ai/glm-5.3-flash`: truncated markdown fence (`finish=length`, 179 tok)
- `mistralai/ministral-8b-2512`: wrote `->` instead of `{` (`E101`)
- `google/gemma-3-27b-it`: shadowed builtin `min` with a 3-arg user `fn min` (`'min' expects 3 args, got 2`)
- `google/gemma-3-12b-it`: placed `prove` inside a function block (`E107`)

## Honest Interpretation
- Why Aleph won by such a wide margin (`66.7%` vs `0–8.3%`): Task 4 required a **watertight, 0-boundary, 0-non-manifold 3D spur gear STL** without external packages. Models writing raw Python/JS/Rust routinely emitted open meshes (`B=40–144`), non-manifold edges (`NM=3–240`), missing imports (`numpy`), or blew the 3,000-token reasoning budget. Aleph's built-in **Sculta-Pipe** CAD kernel turned that into 1 line (`gear(...) | cut(cyl(...)) | align_z0()`) — fitting **5× fewer tokens** even for reasoning models like `deepseek-v4-flash` and `deepseek-v4.1-flash-1214`.
- Note on fair scope: the prompt supplied a concise grammar card for Aleph (since it has zero pretraining data), while Python/JS/Rust relied on pretrained knowledge. On pure arithmetic (`nums=True`), Python/JS succeeded on 5/12 complete models, and Aleph succeeded on 8/12.
