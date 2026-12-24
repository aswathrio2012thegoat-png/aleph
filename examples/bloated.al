// Deliberately bloated program to demonstrate Aleph's Semantic Necessity Analyzer (`distill`).
// Run: aleph distill examples/bloated.al -o examples/distilled.al

type UnusedAlias = float

let unused_global = 999

fn dead_helper(z: int) -> int {
  z * z + 1
}

pub fn compute(x: int[1..100]) -> int {
  let unused_temp = x * 42 + 7
  let a = x * 1 + 0
  let b = x * 1 + 0
  let trig = sin(x)^2 + cos(x)^2
  assert x > 0
  let safe_x = clamp(a, 1, 100)
  if x < 0 {
    out 999999
  }
  let res = safe_x + b + trig
  return res
  out 123456
}
