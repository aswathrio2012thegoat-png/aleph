// Aleph Formal Hyper-Math Verification Showcase
// Demonstrates: dimensional units, refinement types, polynomial identities,
// Pythagorean trig reduction, sum-of-squares, Fourier-Motzkin linear proofs,
// Interval Branch-and-Bound non-linear proofs, recursion totality, and linearity.

type Handle = int

pub fn kinetic_energy(mass: float[0..1000] kg, vel: float[-500..500] m/s) -> float[0..125000000]
  post result >= 0
{
  0.5 * mass * vel * vel
}

pub fn safe_div(a: float, b: float { b != 0 }) -> float {
  a / b
}

pub fn factorial(n: int[0..12]) -> int
  decreases n
{
  if n <= 1 {
    1
  } else {
    n * factorial(n - 1)
  }
}

pub fn close_handle(h: own Handle) -> int {
  consume(h)
  0
}

prove pythagorean(x: float[-10..10]) {
  sin(x)^2 + cos(x)^2 == 1
}

prove binomial_identity(a: float, b: float) {
  (a + b)^2 == a^2 + 2 * a * b + b^2
}

prove square_nonneg(x: float) {
  x * x - 2 * x + 1 >= 0
}

prove linear_ordering(x: int, y: int, z: int)
  pre x <= y && y <= z
{
  x <= z
}

prove am_gm_bounded(a: float[0..100], b: float[0..100]) {
  (a + b) / 2 >= sqrt(a * b)
}

prove cauchy_schwarz_2d(a: float, b: float) {
  a^2 + b^2 - 2 * a * b >= 0
}

fn main() {
  let e = kinetic_energy(10kg, 20mps)
  let r = safe_div(100, 4)
  let f = factorial(6)
  out e
  out r
  out f
}
