# ALEPH Language Specification (`v0.5.0`)

## Types, Units & Refinements
- Primitives: `int`, `float`, `bool`, `str`, `void`, `list[T]`, affine `own T`.
- Dimensional units ($\mathbb{Z}^6$ abelian group): `m`, `s`, `kg`, `rad`, `px`, `norm`, `Hz`, `mps`, `mps2`, `N`, `J`, `kJ`, `W`, `kW`, `Pa`.
- Refinements (unit may appear before or after predicate): `int[0..100]`, `float[0..]`, `float[..10]`, `float { m >= 0 } kg`, `float kg { m >= 0 }`.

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
Three-valued proof verdicts: `PROVED`, `REFUTED` (concrete counterexample), `UNPROVED` (never silently claimed sound).

## Control Flow
- `let x = ...`, `mut x = ...`, compound assigns (`+=`, `-=`, `*=`, `/=`).
- `if cond { ... } else { ... }` (expression or statement; `BranchSplit` prover support).
- `for i in 0..n { ... }`, `for i in 0..=n { ... }`, `while cond { ... }`.
- Short-circuit `&&` and `||`; logical implication `=>`.
- `out expr` prints to VM output.

## Native Math & Logic Builtins (VM)
`is_prime(n)`, `gcd(a, b)`, `lcm(a, b)`, `mod_pow(b, e, m)`, `totient(n)`, `ncr(n, r)`, `npr(n, r)`, `catalan(n)`, `fib_exact(n)`, `normal_cdf(x, mu, sigma)`, `entropy_bits([...])`, `mat_det2(a, b, c, d)`, `mandelbrot(re, im, max_iter)`, `sha256_hex(s)`, `sat_check(formula)`, `sin`, `cos`, `tan`, `sqrt`, `abs`, `min`, `max`, `clamp`, `floor`, `ceil`, `exp`, `log`, `pow`, `len`.

## Domain Blocks
- `app "Name" { ... }` / `web "Name" { ... }` → self-contained reactive HTML.
- `game "Name" { ... }` → playable HTML5 Canvas2D game.
- `mesh "Name" { strict = true; solid = gridfinity_bin(2, 1, 6) | align_z0() }` → Sculta-Pipe CAD (`.obj`, `.stl`, `.3mf`, `.step`, `_blueprint.svg`, `_3d.html`) with `WT`/`NM`/`B`/`χ`/`g`/overhang/bed-fit checks.
- `video "Name" { ... }` → `GIF89a` LZW animation, 16-bit PCM `.wav`, and HTML NLE studio.

## Dual Wire Formats
- `@ALC1` (`aleph pack`/`unpack`): lossless compact AI wire format (~43% smaller bytes on `examples/proofs.al`).
- `@IR1` (`aleph ir`): canonical explicit S-expression tree carrying types, refinements, contracts, call dependencies, SCC cycle checks, and propositional precondition SAT warnings.
