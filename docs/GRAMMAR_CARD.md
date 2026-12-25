# ALEPH v0.7.0 Grammar & Few-Shot Card (AI-Native Reference)

Compact, synchronized quick-reference for LLMs and agents generating ALEPH v0.7.0.

## Core Syntax (EBNF Sketch)
```ebnf
program   := item*
item      := type_alias | global_let | prove_decl | fn_decl | domain_decl
type_alias:= "type" IDENT "=" type_expr
global_let:= "out"? "let" IDENT (":" type_expr)? "=" expr
prove_decl:= "prove" IDENT "(" params? ")" ("pre" expr)* "{" expr "}"
fn_decl   := "pub"? "fn" IDENT "(" params? ")" ("->" type_expr)?
             ("pre" expr)* ("post" expr)* ("decreases" expr)? block
param     := IDENT ":" type_expr
type_expr := "own"? base_type unit? refine?
base_type := "int" | "float" | "bool" | "str" | "list" "[" type_expr "]" | IDENT
unit      := "m" | "s" | "kg" | "rad" | "px" | "norm" | "Hz" | "mps" | "mps2" | "N" | "J" | "kJ" | "W" | "kW" | "Pa"
refine    := "[" expr? ".." expr? "]" | "{" expr "}"
stmt      := "out"? ("let" | "mut") IDENT (":" type_expr)? "=" expr
           | IDENT ("[" expr "]")? ("=" | "+=" | "-=" | "*=" | "/=") expr
           | "assert" expr ("," STR)?
           | "return" expr?
           | "out" expr
           | "for" IDENT "in" expr (".." | "..=") expr ("inv" expr)? block
           | "while" expr ("inv" expr)? block
           | expr
```

## Partial Programs & Holes
Use `hole("name")` as a typed placeholder inside incomplete code.
- `aleph check file.al --json` lists every hole under `"holes"` with line/col/repair hint and marks `"ok": false`.
- The VM refuses to execute any reachable `hole(...)`.

## Builtins
- **Math Engine (exact integers / BigInt):** `is_prime(n)`, `gcd(a, b)`, `lcm(a, b)`, `mod_pow(b, e, m)`, `totient(n)`, `ncr(n, r)`, `npr(n, r)`, `catalan(n)`, `fib_exact(n)`, `normal_cdf(x, mu, sigma)`, `entropy_bits([...])`, `mat_det2(a, b, c, d)`, `mandelbrot(re, im, iter)`, `sha256_hex(s)`.
- **Logic Engine:** `sat_check(formula)`.
- **Pure ML Inference:** `relu(x)`, `sigmoid(x)`, `gelu(x)`, `softmax([...])`, `dot(a, b)`, `cosine_sim(a, b)`, `argmax([...])`.
- **Scalar Math:** `sqrt`, `abs`, `min`, `max`, `clamp`, `floor`, `ceil`, `exp`, `log`, `pow`, `sin`, `cos`, `tan`, `len`.
- **Affine Resource Consumers:** `consume`, `close`, `free`, `drop`.

## Few-Shot Verified Examples

### 1. Refinement-Safe Division & Postcondition
```aleph
fn safe_div(a: float[0..1000], b: float[1..100]) -> float post result >= 0 {
    return a / b
}
fn main() { out safe_div(42, 6) }
```

### 2. Physics Units + Hyper-Math Proof
```aleph
fn kinetic(m: float[0..500] kg, v: float[-50..50] mps) -> float post result >= 0 {
    0.5 * m * v * v
}
prove sq_identity(a: float, b: float) {
    (a + b)^2 == a^2 + 2 * a * b + b^2
}
```

### 3. Recursive Function with Termination Measure (`decreases`)
```aleph
fn fib(n: int[0..40]) -> int decreases n {
    if n <= 1 { return n } else { return fib(n - 1) + fib(n - 2) }
}
fn main() { out fib(25) }
```

### 4. Loop with Verified Inductive Invariant
```aleph
fn sum_n(n: int[1..100]) -> int {
    mut acc = 0
    for i in 1..=n inv acc >= 0 {
        acc += i
    }
    return acc
}
```

### 5. Sculta-Pipe Watertight 3D CAD
```aleph
mesh "Bin" {
    strict = true
    solid = gridfinity_bin(2, 1, 6) | align_z0()
}
```

## Agent Workflow (`generate -> prove -> refine -> emit`)
```bash
aleph compat draft.py -o app.al         # Optional: lower Python/Unicode math notation
aleph check app.al --json               # Structured diagnostics + repair hints + holes
aleph infer app.al --json               # Auto-infer missing postconditions & loop invariants
aleph refine app.al                     # Parallel prove + infer + distill + @ALC1 + @ALEPH-CERT-1
aleph fuzz app.al --iters 64            # Refinement-aware deterministic fuzzing
aleph cert app.al -o app.cert.json      # Tamper-evident SHA-256-chained proof certificate
aleph cert-verify app.cert.json app.al  # Independent verification
aleph emit wasm app.al -o app.wasm      # Targets: c, rust, wasm, wat, python, ts
```

## MCP Tools (19 total via `aleph mcp`)
`aleph_check`, `aleph_prove`, `aleph_emit`, `aleph_infer`, `aleph_cert`, `aleph_refine`, `aleph_fuzz`, `aleph_search`, `aleph_stdlib`, `aleph_run`, `aleph_distill`, `aleph_ir`, `aleph_pack`, `aleph_unpack`, `aleph_math`, `aleph_logic`, `aleph_cad_inspect`, `aleph_build`, `aleph_audit`.
