# ALEPH Language Specification (`v0.7.0`)

## Types, Units & Refinements
- Primitives: `int` (exact checked 64-bit integer; `BigInt` `u128` for exact combinatorics/`fib_exact`), `float`, `bool`, `str`, `void`, `list[T]`, affine `own T`.
- Dimensional units ($\mathbb{Z}^6$ abelian group): `m`, `s`, `kg`, `rad`, `px`, `norm`, `Hz`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`.
- Refinements (unit may appear before or after predicate; bounds scale by unit prefix and are checked at call sites and runtime; empty ranges rejected with `E210`): `int[0..100]`, `float[0..]`, `float[..10]`, `float { m >= 0 } kg`, `float kg { m >= 0 }`.
- Partial programs: `hole("name")` marks an incomplete expression; reported under `"holes"` in `--json` mode, emitted as an `Unproved` obligation, and rejected if executed on the VM.

## Functions, Contracts & Proofs
```aleph
fn kinetic_energy(m: float { m >= 0 } kg, v: float mps) -> float J post result >= 0 {
  return 0.5 * m * v * v
}

prove am_gm_bounded(a: float[0..100], b: float[0..100]) {
  (a + b) / 2 >= sqrt(a * b)
}

fn factorial(n: int[0..12]) -> int decreases n {
  if n <= 1 { return 1 }
  return n * factorial(n - 1)
}
```
Three-valued proof verdicts: `PROVED`, `REFUTED` (concrete counterexample), `UNPROVED` (`aleph check` / `aleph prove` exit non-zero on `UNPROVED` unless `--allow-unproved` is passed). Mutual recursion SCCs are rejected with `E211`. `aleph infer` auto-infers missing postconditions and inductive loop invariants; `aleph cert` / `aleph cert-verify` emit and verify tamper-evident SHA-256-chained `@ALEPH-CERT-1` proof certificates.

## Control Flow
- `let x = ...`, `mut x = ...`, compound assigns (`+=`, `-=`, `*=`, `/=`).
- `if cond { ... } else { ... }` (expression or statement; `BranchSplit` prover support).
- `for i in 0..n inv P { ... }`, `for i in 0..=n inv P { ... }`, `while c inv P { ... }` (inductive invariant verification + post-loop havoc; exact `i64` loop counter increment).
- Short-circuit `&&` and `||`; logical implication `=>`.
- `out expr` prints to VM output.

## Native Math, Logic & ML Builtins (VM)
`is_prime(n)`, `gcd(a, b)`, `lcm(a, b)`, `mod_pow(b, e, m)` (rejects `m == 0`), `totient(n)`, `ncr(n, r)`, `npr(n, r)`, `catalan(n)`, `fib_exact(n)` (exact up to `F(186)`), `normal_cdf(x, mu, sigma)`, `entropy_bits([...])`, `mat_det2(a, b, c, d)`, `mandelbrot(re, im, max_iter)`, `sha256_hex(s)`, `sat_check(formula)`, `relu(x)`, `sigmoid(x)`, `gelu(x)`, `softmax([...])`, `dot(a, b)`, `cosine_sim(a, b)`, `argmax([...])`, `sin`, `cos`, `tan`, `sqrt`, `abs`, `min`, `max`, `clamp`, `floor`, `ceil`, `exp`, `log`, `pow`, `len`.

## Multi-Target Codegen (`aleph emit`)
- `c` (C11, checked `int64_t` overflow helpers), `rust` (Rust 2021, checked `i64`, zero crates), `wasm` (binary WebAssembly 1.0 `.wasm`), `wat` (text summary), `python` (Python 3.12 with `_aleph_idiv`), `ts` (strict TypeScript with `Math.trunc`, `===`/`!==`).

## Domain Blocks
- `app "Name" { ... }` / `web "Name" { ... }` → self-contained XSS-escaped reactive HTML (emits helper `fn`s called by actions).
- `game "Name" { ... }` → playable HTML5 Canvas2D game (CSS color allowlist).
- `mesh "Name" { strict = true; solid = gridfinity_bin(2, 1, 6) | align_z0() }` → Sculta-Pipe CAD (`.obj`, `.stl`, `.3mf`, `.step`, `_blueprint.svg`, `_3d.html`) with `WT`/`FLIP`/`NM`/`B`/`χ`/`g`/overhang/bed-fit checks and BFS half-edge outward winding propagation.
- `video "Name" { ... }` → `GIF89a` LZW animation, 16-bit PCM `.wav`, and escaped HTML NLE studio.

## Dual Wire Formats
- `@ALC1` (`aleph pack`/`unpack`): AST-lossless compact AI wire format (comments dropped by lexer; on `examples/proofs.al`, `735 B` vs `1,001 B` comment-free `fmt` = `26.6%` smaller, vs `1,296 B` commented original = `43.3%` smaller; `gzip -9` of original = `684 B`).
- `@IR1` (`aleph ir`): canonical explicit S-expression tree carrying types, refinements, contracts, call dependencies, SCC cycle checks, and propositional precondition SAT warnings.
- `@ALEPH-CERT-1` (`aleph cert`/`cert-verify`): SHA-256-chained JSON proof certificate bound to source digest.

See [`GRAMMAR_CARD.md`](GRAMMAR_CARD.md) for the concise LLM few-shot reference.
