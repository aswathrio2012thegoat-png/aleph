---
name: aleph
description: Use the ALEPH v0.7.0 lightweight (~1.46 MB, zero-dependency) AI-native computational language, parallel hyper-math formal prover, @ALEPH-CERT-1 proof certs, 12-domain stdlib, multi-target codegen (C/Rust/WASM/WAT/Python/TS), pure-Rust Math/Logic/ML engines, Universal IR1, @ALC1 codec, semantic necessity distiller, and Sculta-Pipe 3D CAD toolchain via CLI or MCP (`aleph mcp`).
---

# ALEPH v0.7.0 — Universal AI-Agent Skill

ALEPH is a single `1.456 MB` (`1.388 MiB`, `14.6%` of `<10 MB` budget) zero-dependency binary providing sound parallel formal verification, tamper-evident `@ALEPH-CERT-1` proof certificates, 12 stdlib domains (CBOR/MsgPack/Proto, DB, QuadTree2D, PersistentMap, Bloom/LRU, ML, bounded concurrency, HTTP/WS, sandboxed FS, SHA-256 pkg digests), 6 production codegen targets (`c`, `rust`, binary `wasm`, `wat`, `python`, `ts`), flat-arena bytecode VM (`fib(25)` `51.21 ms` median), dead-code distillation, compact AI wire serialization, and zero-SDK domain compilation (`app`/`web`, `game`, `mesh`/CAD, `video`).

## Available MCP Tools (19 total via `aleph mcp`)
- `aleph_check(code, json?)` — parallel type/unit/proof verification (`json: true` returns repair hints, counterexamples & `holes`).
- `aleph_prove(code, json?)` — detailed `PROVED` / `REFUTED` / `UNPROVED` proof obligations.
- `aleph_emit(target, code)` — emit `c`, `rust`, `wasm` (binary 1.0 base64), `wat`, `python`, or `ts`.
- `aleph_infer(code)` — auto-infer and soundly verify missing postconditions & inductive loop invariants.
- `aleph_cert(code, cert?)` — emit or independently verify tamper-evident `@ALEPH-CERT-1` SHA-256-chained certificates.
- `aleph_refine(code)` — one-shot parse → parallel prove → infer → distill → `@ALC1` pack → `@ALEPH-CERT-1` digest.
- `aleph_fuzz(code, fn_name?, iters?)` — deterministic refinement-aware property-based VM fuzzing.
- `aleph_search(query, max_hits?)` — sandboxed substring search inside `ALEPH_FS_ROOT` (default: cwd).
- `aleph_stdlib(op, args?)` — `list`, `cbor_hex`, `msgpack_hex`, `ws_accept`, `digest`, `relu`, `sigmoid`, `gelu`, `softmax`.
- `aleph_run(code)` — verify and execute `fn main()` on the flat-arena bytecode VM (incl. pure ML builtins; refuses `hole()`).
- `aleph_distill(code)` — prune dead/redundant code via PDG backward slicing, prover subsumption & mutation-safe CSE/copy-prop.
- `aleph_ir(code)` — lower to `IR1`, fold constants, detect SCC cycles & precondition SAT.
- `aleph_pack(code)` / `aleph_unpack(packed)` — AST-lossless `@ALC1` compact wire codec (comments dropped).
- `aleph_math(op, args)` — `prime`, `factor`, `gcd`, `lcm`, `modpow`, `totient`, `fib`, `ncr`, `npr`, `catalan`, `det2`, `normal_cdf`, `entropy`, `fft`, `sha256`, `mandelbrot`, `list`.
- `aleph_logic(op, formula)` — `sat`, `taut`, `unsat`, `models`, `cnf`, `list`.
- `aleph_cad_inspect(code)` — Sculta-Pipe mesh checks (`WT`, `FLIP`, `NM`, `B`, `χ`, `g`, volume, overhang, bed fit).
- `aleph_build(code, out_dir, overwrite?)` — emit `.html`, `.obj`, `.stl`, `.3mf`, `.step`, `.svg`, `.gif`, `.wav` inside `ALEPH_BUILD_ROOT`.
- `aleph_audit()` — verify binary footprint vs `10 MB` budget and full module inventory.

## Authoring Rules (Minimal-Error Workflow)
1. Always specify units when modeling physics (`m`, `s`, `kg`, `rad`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`).
2. Bound partial operations (`sqrt(x)` needs `x >= 0`, `log(x)` needs `x > 0`, division needs `b != 0`) using refinements (`int[1..100]`, `float { m >= 0 } kg`) or `pre`.
3. Use `hole("name")` while drafting incomplete logic; fill every hole before final verification/execution.
4. Use `aleph_refine` or `aleph_check(json: true)` to iterate cleanly, `aleph_cert` to bind proofs to source SHA-256, and `aleph_emit` when targeting C, Rust, WASM, Python, or TypeScript.

## CLI Quick Reference
```bash
aleph mcp
aleph check file.al --json | aleph infer file.al --json | aleph refine file.al
aleph cert file.al -o out.cert.json | aleph cert-verify out.cert.json file.al
aleph emit wasm file.al -o out.wasm   # targets: c, rust, wasm, wat, python, ts
aleph fuzz file.al --iters 64 | aleph compat draft.py -o app.al | aleph search "query"
aleph corpus --count 64 -o datasets/verified_corpus_v07.jsonl | aleph stdlib list
aleph run file.al | aleph distill file.al -o out.al | aleph pack file.al -o out.alc
aleph ir file.al | aleph inspect part.al | aleph build part.al -o dist | aleph audit
```
