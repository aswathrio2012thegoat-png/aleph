---
name: aleph
description: Use the ALEPH v0.6.0 lightweight (~1.23 MB, zero-dependency) AI-native computational language, sound hyper-math formal prover, pure-Rust Math Engine, Logic/DPLL SAT Engine, Universal IR1, @ALC1 codec, semantic necessity distiller, and Sculta-Pipe 3D CAD toolchain via CLI or MCP (`aleph mcp`).
---

# ALEPH v0.6.0 — Universal AI-Agent Skill

ALEPH is a single `1.230 MB` (`1.173 MiB`, `<10 MB` budget) zero-dependency binary providing sound formal mathematical proof checking (zero hidden epsilons, outward-rounded intervals), dimensional units, pure-Rust math & logic engines, exact checked `i64`/`BigInt` VM execution, dead-code distillation, compact AI wire serialization, and zero-SDK domain compilation (`app`/`web`, `game`, `mesh`/CAD, `video`).

## Available MCP Tools (`aleph mcp`)
- `aleph_check(code)` — type-check, dimensional-unit-check, and verify proofs (errors on `REFUTED` or `UNPROVED`).
- `aleph_prove(code)` — return detailed `PROVED` / `REFUTED` / `UNPROVED` proof certificates.
- `aleph_run(code)` — verify and execute `fn main()` on the bytecode VM (refuses refuted proofs/type errors).
- `aleph_distill(code)` — prune dead/redundant code via PDG backward slicing, prover subsumption & mutation-safe CSE/copy-prop.
- `aleph_ir(code)` — lower to `IR1`, fold constants, detect SCC cycles & precondition SAT.
- `aleph_pack(code)` / `aleph_unpack(packed)` — AST-lossless `@ALC1` compact wire codec (comments dropped).
- `aleph_math(op, args)` — `prime`, `factor`, `gcd`, `lcm`, `modpow` (rejects `m == 0`), `totient`, `fib` (up to `F(186)`), `ncr`, `npr`, `catalan`, `det2`, `normal_cdf`, `entropy`, `fft`, `sha256`, `mandelbrot`, `list`.
- `aleph_logic(op, formula)` — `sat`, `taut`, `unsat`, `models`, `cnf`, `list`.
- `aleph_cad_inspect(code)` — Sculta-Pipe mesh checks (`WT`, `FLIP`, `NM`, `B`, `χ`, `g`, volume, overhang, bed fit).
- `aleph_build(code, out_dir, overwrite?)` — emit `.html`, `.obj`, `.stl`, `.3mf`, `.step`, `.svg`, `.gif`, `.wav` inside `ALEPH_BUILD_ROOT` (default: cwd).
- `aleph_audit()` — verify binary footprint vs `10 MB` budget and module inventory.

## Authoring Rules (Minimal-Error Workflow)
1. Always specify units when modeling physics (`m`, `s`, `kg`, `rad`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`).
2. Bound partial operations (`sqrt(x)` needs `x >= 0`, `log(x)` needs `x > 0`, division needs `b != 0`) using refinements (`int[1..100]`, `float { m >= 0 } kg`) or `pre`.
3. Write `prove name(params) { goal }` to discharge algebraic invariants formally.
4. Call `aleph_prove` and `aleph_run` (or `aleph_cad_inspect` for `mesh`) to verify before presenting results.
5. Note: `@ALC1` (`aleph_pack`) minimizes token wire size (AST-lossless; comments dropped), whereas `@IR1` (`aleph_ir`) is explicit lossless typed/constraint/dep interchange.

## CLI Quick Reference
```bash
aleph mcp
aleph check file.al | aleph prove file.al | aleph run file.al
aleph distill file.al -o out.al | aleph pack file.al -o out.alc
aleph ir file.al | aleph inspect part.al | aleph build part.al -o dist
aleph math prime 2305843009213693951
aleph logic sat "(a | b) & (!a | c) & (!b | !c)"
aleph audit
```
