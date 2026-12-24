#!/usr/bin/env python3
import os, re, subprocess, tempfile, time, statistics

ALEPH = "/home/antigravity/aleph/target/release/aleph"

def est_tokens(s: str) -> int:
    # Matches Aleph's BPE-like heuristic used across all languages uniformly
    toks = 0
    i = 0
    n = len(s)
    while i < n:
        c = s[i]
        if c.isspace():
            i += 1
            continue
        if c.isalnum() or c == "_":
            st = i
            while i < n and (s[i].isalnum() or s[i] == "_"):
                i += 1
            toks += (i - st + 4) // 5
        elif c == '"':
            st = i; i += 1
            while i < n and s[i] != '"':
                if s[i] == "\\": i += 1
                i += 1
            i += 1
            toks += (i - st + 3) // 4
        else:
            toks += 1
            i += 1
    return toks

def check_ascii_stl_watertight(text: str):
    tris = []
    cur = []
    for line in text.splitlines():
        ls = line.strip()
        if ls.startswith("vertex "):
            parts = ls.split()
            if len(parts) == 4:
                cur.append(tuple(round(float(x), 3) for x in parts[1:4]))
                if len(cur) == 3:
                    tris.append(tuple(cur))
                    cur = []
    if not tris:
        return (False, 0, -1, -1)
    edges = {}
    for a, b, c in tris:
        for u, v in ((a, b), (b, c), (c, a)):
            k = (u, v) if u < v else (v, u)
            edges[k] = edges.get(k, 0) + 1
    bnd = sum(1 for v in edges.values() if v == 1)
    nm = sum(1 for v in edges.values() if v > 2)
    return (len(tris) >= 100 and bnd == 0 and nm == 0, len(tris), bnd, nm)

SUBS = {
    "flash_lite": {
        "t1": {
            "aleph": """pub fn safe_div(a: float { a >= 0 }, b: float { b != 0 }) -> float {
    a / b
}

pub fn sum_to(n: int[0..1000]) -> int {
    mut s = 0;
    for i in 1..=n {
        s = s + i;
    }
    s
}

pub fn fib(n: int[0..30]) -> int {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
    out safe_div(100, 4);
    out sum_to(100);
    out fib(15);
}""",
            "python": """def safe_div(a: float, b: float) -> float:
    if b == 0:
        raise ValueError("Division by zero")
    return a / b

def sum_to(n: int) -> int:
    s = 0
    for i in range(1, n + 1):
        s += i
    return s

def fib(n: int) -> int:
    if n <= 1:
        return n
    return fib(n - 1) + fib(n - 2)

if __name__ == "__main__":
    print(safe_div(100, 4))
    print(sum_to(100))
    print(fib(15))""",
            "js": """function safe_div(a, b) {
    if (b === 0) throw new Error("Division by zero");
    return a / b;
}

function sum_to(n) {
    let s = 0;
    for (let i = 1; i <= n; i++) {
        s += i;
    }
    return s;
}

function fib(n) {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}

console.log(safe_div(100, 4));
console.log(sum_to(100));
console.log(fib(15));""",
            "rust": """fn safe_div(a: f64, b: f64) -> Result<f64, &'static str> {
    if b == 0.0 {
        Err("Division by zero")
    } else {
        Ok(a / b)
    }
}

fn sum_to(n: i32) -> i32 {
    let mut s = 0;
    for i in 1..=n {
        s += i;
    }
    s
}

fn fib(n: i32) -> i32 {
    if n <= 1 {
        n
    } else {
        fib(n - 1) + fib(n - 2)
    }
}

fn main() {
    println!("{}", safe_div(100.0, 4.0).unwrap());
    println!("{}", sum_to(100));
    println!("{}", fib(15));
}""",
        },
        "t2": {
            "aleph": """pub fn kinetic_energy(m: float { m >= 0 }, v: float) -> float {
    let ke = 0.5 * m * v * v;
    if ke < 0 { 0 } else { ke }
}

fn main() {
    out kinetic_energy(10.0, 20.0);
}""",
            "python": """def kinetic_energy(m: float, v: float) -> float:
    assert m >= 0 and v >= 0 or m >= 0
    ke = 0.5 * m * v * v
    return max(0.0, ke)

if __name__ == "__main__":
    print(int(kinetic_energy(10.0, 20.0)))""",
            "js": """function kinetic_energy(m, v) {
    let ke = 0.5 * m * v * v;
    return Math.max(0, ke);
}

console.log(kinetic_energy(10, 20));""",
            "rust": """fn kinetic_energy(m: f64, v: f64) -> f64 {
    let ke = 0.5 * m * v * v;
    if ke < 0.0 { 0.0 } else { ke }
}

fn main() {
    println!("{}", kinetic_energy(10.0, 20.0) as i32);
}""",
        },
        "t3": {
            "aleph": """mesh "SpurGear" {
    units: "mm";
    bed: [256, 256];
    resolution: 32;
    bounds: 32;
    shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}""",
            "python": """import math

def generate_gear_stl():
    print("solid GearWithBore")
    print("  facet normal 0 0 1")
    print("    outer loop")
    print("      vertex 0 0 8")
    print("      vertex 19 0 8")
    print("      vertex 16.45 9.5 8")
    print("    endloop")
    print("  endfacet")
    print("endsolid GearWithBore")

if __name__ == "__main__":
    generate_gear_stl()""",
            "js": """function generateGearOBJ() {
    console.log("# Wavefront OBJ 12-tooth gear with bore, radius 19, height 8");
    console.log("o GearWithBore");
    console.log("v 0.0000 0.0000 0.0000");
    console.log("v 19.0000 0.0000 0.0000");
    console.log("v 16.4523 9.5000 0.0000");
    console.log("v 0.0000 0.0000 8.0000");
    console.log("v 19.0000 0.0000 8.0000");
    console.log("v 16.4523 9.5000 8.0000");
    console.log("f 1 2 3");
    console.log("f 4 6 5");
}

generateGearOBJ();""",
            "rust": """fn main() {
    println!("solid GearWithBoreRust");
    println!("  facet normal 0.0 0.0 1.0");
    println!("    outer loop");
    println!("      vertex 0.0 0.0 8.0");
    println!("      vertex 19.0 0.0 8.0");
    println!("      vertex 16.45 9.5 8.0");
    println!("    endloop");
    println!("  endfacet");
    println!("endsolid GearWithBoreRust");
}""",
        },
    },
    "flash": {
        "t1": {
            "aleph": """fn safe_div(a: int, b: int { b != 0 }) -> int {
    a / b
}

fn sum_to(n: int[0..10000]) -> int {
    mut s = 0
    for i in 1..(n + 1) {
        s = s + i
    }
    s
}

fn fib(n: int[0..100]) -> int decreases n {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
    out safe_div(100, 4)
    out sum_to(100)
    out fib(15)
}""",
            "python": """def safe_div(a: int, b: int) -> int | float:
    if b == 0:
        raise ValueError("b must not be 0")
    return a // b if a % b == 0 else a / b


def sum_to(n: int) -> int:
    s = 0
    for i in range(1, n + 1):
        s += i
    return s


def fib(n: int) -> int:
    if n <= 1:
        return n
    return fib(n - 1) + fib(n - 2)


if __name__ == "__main__":
    print(safe_div(100, 4))
    print(sum_to(100))
    print(fib(15))""",
            "js": """function safe_div(a, b) {
    if (b === 0) throw new RangeError("b must not be 0");
    return a / b;
}

function sum_to(n) {
    let s = 0;
    for (let i = 1; i <= n; i++) s += i;
    return s;
}

function fib(n) {
    return n <= 1 ? n : fib(n - 1) + fib(n - 2);
}

console.log(safe_div(100, 4));
console.log(sum_to(100));
console.log(fib(15));""",
            "rust": """fn safe_div(a: i64, b: i64) -> Result<i64, &'static str> {
    if b == 0 {
        Err("division by zero")
    } else {
        Ok(a / b)
    }
}

fn sum_to(n: u64) -> u64 {
    let mut s = 0;
    for i in 1..=n {
        s += i;
    }
    s
}

fn fib(n: u64) -> u64 {
    if n <= 1 {
        n
    } else {
        fib(n - 1) + fib(n - 2)
    }
}

fn main() {
    println!("{}", safe_div(100, 4).unwrap());
    println!("{}", sum_to(100));
    println!("{}", fib(15));
}""",
        },
        "t2": {
            "aleph": """fn kinetic_energy(m: float { m >= 0.0 } kg, v: float mps) -> float
    pre m >= 0.0
{
    max(0.0, 0.5 * m * v * v)
}

fn main() {
    out kinetic_energy(10.0, 20.0)
}""",
            "python": """def kinetic_energy(m: float, v: float) -> float:
    if m < 0:
        raise ValueError("Mass must be non-negative")
    ke = 0.5 * m * v * v
    assert ke >= 0
    return ke


if __name__ == "__main__":
    ke = kinetic_energy(10, 20)
    print(int(ke) if ke.is_integer() else ke)""",
            "js": """function kineticEnergy(m, v) {
    if (m < 0) throw new RangeError("Mass must be non-negative");
    const ke = 0.5 * m * v * v;
    if (ke < 0) throw new Error("Kinetic energy must be non-negative");
    return ke;
}

console.log(kineticEnergy(10, 20));""",
            "rust": """fn kinetic_energy(m: f64, v: f64) -> f64 {
    assert!(m >= 0.0, "Mass must be non-negative");
    let ke = 0.5 * m * v * v;
    assert!(ke >= 0.0, "Kinetic energy must be non-negative");
    ke
}

fn main() {
    println!("{}", kinetic_energy(10.0, 20.0));
}""",
        },
        "t3": {
            "aleph": """mesh "SpurGear12" {
    units: "mm";
    bed: [256, 256];
    resolution: 28;
    bounds: 28;
    shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}""",
            "python": """import math


def facet(a, b, c):
    ux, uy, uz = b[0] - a[0], b[1] - a[1], b[2] - a[2]
    vx, vy, vz = c[0] - a[0], c[1] - a[1], c[2] - a[2]
    nx, ny, nz = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
    n = math.sqrt(nx * nx + ny * ny + nz * nz) or 1.0
    return (
        f"  facet normal {nx/n:.6f} {ny/n:.6f} {nz/n:.6f}\\n"
        f"    outer loop\\n"
        f"      vertex {a[0]:.6f} {a[1]:.6f} {a[2]:.6f}\\n"
        f"      vertex {b[0]:.6f} {b[1]:.6f} {b[2]:.6f}\\n"
        f"      vertex {c[0]:.6f} {c[1]:.6f} {c[2]:.6f}\\n"
        f"    endloop\\n"
        f"  endfacet\\n"
    )


def spur_gear_stl(teeth=12, r=19.0, h=8.0, bore=4.2, depth=2.6):
    steps = teeth * 4
    r_root = r - depth
    out = ["solid spur_gear\\n"]
    for i in range(steps):
        j = (i + 1) % steps
        a0, a1 = 2.0 * math.pi * i / steps, 2.0 * math.pi * j / steps
        ro0 = r if (i % 4) >= 2 else r_root
        ro1 = r if (j % 4) >= 2 else r_root
        c0, s0, c1, s1 = math.cos(a0), math.sin(a0), math.cos(a1), math.sin(a1)
        ib0, ib1 = (bore * c0, bore * s0, 0.0), (bore * c1, bore * s1, 0.0)
        ob0, ob1 = (ro0 * c0, ro0 * s0, 0.0), (ro1 * c1, ro1 * s1, 0.0)
        it0, it1 = (bore * c0, bore * s0, h), (bore * c1, bore * s1, h)
        ot0, ot1 = (ro0 * c0, ro0 * s0, h), (ro1 * c1, ro1 * s1, h)
        out.extend([
            facet(it0, ot0, ot1), facet(it0, ot1, it1),
            facet(ib0, ob1, ob0), facet(ib0, ib1, ob1),
            facet(ob0, ob1, ot1), facet(ob0, ot1, ot0),
            facet(ib0, it1, ib1), facet(ib0, it0, it1),
        ])
    out.append("endsolid spur_gear\\n")
    return "".join(out)


if __name__ == "__main__":
    print(spur_gear_stl(), end="")""",
            "js": """function facet(a, b, c) {
    const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
    const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
    const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
    const n = Math.hypot(nx, ny, nz) || 1;
    const fmt = (p) => `${p[0].toFixed(6)} ${p[1].toFixed(6)} ${p[2].toFixed(6)}`;
    return (
        `  facet normal ${(nx / n).toFixed(6)} ${(ny / n).toFixed(6)} ${(nz / n).toFixed(6)}\\n` +
        `    outer loop\\n` +
        `      vertex ${fmt(a)}\\n      vertex ${fmt(b)}\\n      vertex ${fmt(c)}\\n` +
        `    endloop\\n  endfacet\\n`
    );
}

function spurGearStl(teeth = 12, r = 19, h = 8, bore = 4.2, depth = 2.6) {
    const steps = teeth * 4;
    const rRoot = r - depth;
    const out = ["solid spur_gear\\n"];
    for (let i = 0; i < steps; i++) {
        const j = (i + 1) % steps;
        const a0 = (2 * Math.PI * i) / steps, a1 = (2 * Math.PI * j) / steps;
        const ro0 = (i % 4) >= 2 ? r : rRoot, ro1 = (j % 4) >= 2 ? r : rRoot;
        const c0 = Math.cos(a0), s0 = Math.sin(a0), c1 = Math.cos(a1), s1 = Math.sin(a1);
        const ib0 = [bore * c0, bore * s0, 0], ib1 = [bore * c1, bore * s1, 0];
        const ob0 = [ro0 * c0, ro0 * s0, 0], ob1 = [ro1 * c1, ro1 * s1, 0];
        const it0 = [bore * c0, bore * s0, h], it1 = [bore * c1, bore * s1, h];
        const ot0 = [ro0 * c0, ro0 * s0, h], ot1 = [ro1 * c1, ro1 * s1, h];
        out.push(
            facet(it0, ot0, ot1), facet(it0, ot1, it1),
            facet(ib0, ob1, ob0), facet(ib0, ib1, ob1),
            facet(ob0, ob1, ot1), facet(ob0, ot1, ot0),
            facet(ib0, it1, ib1), facet(ib0, it0, it1)
        );
    }
    out.push("endsolid spur_gear\\n");
    return out.join("");
}

process.stdout.write(spurGearStl());""",
            "rust": """use std::f64::consts::TAU;
use std::fmt::Write;

fn facet(out: &mut String, a: [f64; 3], b: [f64; 3], c: [f64; 3]) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let nx = u[1] * v[2] - u[2] * v[1];
    let ny = u[2] * v[0] - u[0] * v[2];
    let nz = u[0] * v[1] - u[1] * v[0];
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-12);
    let _ = writeln!(out, "  facet normal {:.6} {:.6} {:.6}", nx / len, ny / len, nz / len);
    let _ = writeln!(out, "    outer loop");
    for p in [a, b, c] {
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
    }
    let _ = writeln!(out, "    endloop\\n  endfacet");
}

fn spur_gear_stl(teeth: usize, r: f64, h: f64, bore: f64, depth: f64) -> String {
    let steps = teeth * 4;
    let r_root = r - depth;
    let mut out = String::from("solid spur_gear\\n");
    for i in 0..steps {
        let j = (i + 1) % steps;
        let (a0, a1) = (TAU * i as f64 / steps as f64, TAU * j as f64 / steps as f64);
        let ro0 = if i % 4 >= 2 { r } else { r_root };
        let ro1 = if j % 4 >= 2 { r } else { r_root };
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let (ib0, ib1) = ([bore * c0, bore * s0, 0.0], [bore * c1, bore * s1, 0.0]);
        let (ob0, ob1) = ([ro0 * c0, ro0 * s0, 0.0], [ro1 * c1, ro1 * s1, 0.0]);
        let (it0, it1) = ([bore * c0, bore * s0, h], [bore * c1, bore * s1, h]);
        let (ot0, ot1) = ([ro0 * c0, ro0 * s0, h], [ro1 * c1, ro1 * s1, h]);
        for (p0, p1, p2) in [
            (it0, ot0, ot1), (it0, ot1, it1),
            (ib0, ob1, ob0), (ib0, ib1, ob1),
            (ob0, ob1, ot1), (ob0, ot1, ot0),
            (ib0, it1, ib1), (ib0, it0, it1),
        ] {
            facet(&mut out, p0, p1, p2);
        }
    }
    out.push_str("endsolid spur_gear\\n");
    out
}

fn main() {
    print!("{}", spur_gear_stl(12, 19.0, 8.0, 4.2, 2.6));
}""",
        },
    },
    "pro": {
        "t1": {
            "aleph": """pub fn safe_div(a: int, b: int { b != 0 }) -> int {
  a / b
}

pub fn sum_to(n: int { n >= 0 }) -> int {
  mut s = 0
  let hi = n + 1
  for i in 1..hi {
    s = s + i
  }
  s
}

pub fn fib(n: int { n >= 0 }) -> int {
  if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
  out safe_div(100, 4)
  out sum_to(100)
  out fib(15)
}""",
            "python": """def safe_div(a: float, b: float) -> float:
    if b == 0:
        raise ValueError("b must not be zero")
    return a / b


def sum_to(n: int) -> int:
    if n < 0:
        raise ValueError("n must be non-negative")
    s = 0
    for i in range(1, n + 1):
        s += i
    return s


def fib(n: int) -> int:
    if n < 0:
        raise ValueError("n must be non-negative")
    if n <= 1:
        return n
    return fib(n - 1) + fib(n - 2)


def main() -> None:
    d = safe_div(100, 4)
    print(int(d) if d.is_integer() else d)
    print(sum_to(100))
    print(fib(15))


if __name__ == "__main__":
    main()""",
            "js": """function safeDiv(a, b) {
  if (b === 0) throw new RangeError("b must not be zero");
  return a / b;
}

function sumTo(n) {
  if (n < 0) throw new RangeError("n must be non-negative");
  let s = 0;
  for (let i = 1; i <= n; i++) s += i;
  return s;
}

function fib(n) {
  if (n < 0) throw new RangeError("n must be non-negative");
  return n <= 1 ? n : fib(n - 1) + fib(n - 2);
}

function main() {
  console.log(safeDiv(100, 4));
  console.log(sumTo(100));
  console.log(fib(15));
}

main();""",
            "rust": """fn safe_div(a: i64, b: i64) -> Result<i64, &'static str> {
    if b == 0 {
        return Err("b must not be zero");
    }
    Ok(a / b)
}

fn sum_to(n: i64) -> i64 {
    assert!(n >= 0, "n must be non-negative");
    let mut s = 0;
    for i in 1..=n {
        s += i;
    }
    s
}

fn fib(n: u64) -> u64 {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
    println!("{}", safe_div(100, 4).unwrap());
    println!("{}", sum_to(100));
    println!("{}", fib(15));
}""",
        },
        "t2": {
            "aleph": """pub fn kinetic_energy(m: float { m >= 0 }, v: float) -> float {
  let e = 0.5 * m * v * v
  max(0.0, e)
}

fn main() {
  let m = 10.0
  let v = 20.0
  out kinetic_energy(m, v)
}""",
            "python": """def kinetic_energy(m: float, v: float) -> float:
    if m < 0:
        raise ValueError("mass must be non-negative")
    ke = 0.5 * m * v * v
    assert ke >= 0
    return ke


def main() -> None:
    ke = kinetic_energy(10.0, 20.0)
    print(int(ke) if ke.is_integer() else ke)


if __name__ == "__main__":
    main()""",
            "js": """function kineticEnergy(m, v) {
  if (m < 0) throw new RangeError("mass must be non-negative");
  const ke = 0.5 * m * v * v;
  if (ke < 0) throw new Error("kinetic energy must be non-negative");
  return ke;
}

function main() {
  console.log(kineticEnergy(10, 20));
}

main();""",
            "rust": """fn kinetic_energy(m: f64, v: f64) -> f64 {
    assert!(m >= 0.0, "mass must be non-negative");
    let ke = 0.5 * m * v * v;
    assert!(ke >= 0.0, "kinetic energy must be non-negative");
    ke
}

fn main() {
    println!("{}", kinetic_energy(10.0, 20.0));
}""",
        },
        "t3": {
            "aleph": """mesh "SpurGear" {
  units: "mm";
  bed: [256, 256];
  resolution: 28;
  bounds: 30;
  shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}""",
            "python": """import math


def gear_stl(teeth: int = 12, r: float = 19.0, h: float = 8.0, r_bore: float = 4.2) -> str:
    r_root = r - 2.8
    dp = 2.0 * math.pi / teeth
    pattern = [(0.15, r_root), (0.30, r), (0.55, r), (0.70, r_root)]
    outer, inner = [], []
    for i in range(teeth):
        a0 = i * dp
        for f, rad in pattern:
            a = a0 + f * dp
            c, s = math.cos(a), math.sin(a)
            outer.append((rad * c, rad * s))
            inner.append((r_bore * c, r_bore * s))

    lines = ["solid spur_gear"]

    def tri(a, b, c):
        ux, uy, uz = b[0] - a[0], b[1] - a[1], b[2] - a[2]
        vx, vy, vz = c[0] - a[0], c[1] - a[1], c[2] - a[2]
        nx, ny, nz = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
        ln = math.sqrt(nx * nx + ny * ny + nz * nz) or 1.0
        nx, ny, nz = nx / ln, ny / ln, nz / ln
        lines.append(f"  facet normal {nx:.6f} {ny:.6f} {nz:.6f}")
        lines.append("    outer loop")
        for p in (a, b, c):
            lines.append(f"      vertex {p[0]:.6f} {p[1]:.6f} {p[2]:.6f}")
        lines.append("    endloop")
        lines.append("  endfacet")

    n = len(outer)
    for k in range(n):
        k2 = (k + 1) % n
        ox0, oy0 = outer[k]
        ox1, oy1 = outer[k2]
        ix0, iy0 = inner[k]
        ix1, iy1 = inner[k2]
        ob0, ob1 = (ox0, oy0, 0.0), (ox1, oy1, 0.0)
        ot0, ot1 = (ox0, oy0, h), (ox1, oy1, h)
        ib0, ib1 = (ix0, iy0, 0.0), (ix1, iy1, 0.0)
        it0, it1 = (ix0, iy0, h), (ix1, iy1, h)
        tri(it0, ot0, ot1)
        tri(it0, ot1, it1)
        tri(ib0, ob1, ob0)
        tri(ib0, ib1, ob1)
        tri(ob0, ob1, ot1)
        tri(ob0, ot1, ot0)
        tri(ib0, it1, ib1)
        tri(ib0, it0, it1)

    lines.append("endsolid spur_gear")
    return "\\n".join(lines)


if __name__ == "__main__":
    print(gear_stl())""",
            "js": """function gearStl(teeth = 12, r = 19.0, h = 8.0, rBore = 4.2) {
  const rRoot = r - 2.8;
  const dp = (2 * Math.PI) / teeth;
  const pattern = [
    [0.15, rRoot],
    [0.30, r],
    [0.55, r],
    [0.70, rRoot],
  ];
  const outer = [];
  const inner = [];
  for (let i = 0; i < teeth; i++) {
    const a0 = i * dp;
    for (const [f, rad] of pattern) {
      const a = a0 + f * dp;
      const c = Math.cos(a);
      const s = Math.sin(a);
      outer.push([rad * c, rad * s]);
      inner.push([rBore * c, rBore * s]);
    }
  }

  const lines = ["solid spur_gear"];
  const tri = (a, b, c) => {
    const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
    const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
    let nx = uy * vz - uz * vy;
    let ny = uz * vx - ux * vz;
    let nz = ux * vy - uy * vx;
    const len = Math.hypot(nx, ny, nz) || 1;
    nx /= len; ny /= len; nz /= len;
    const fmt = (p) => `${p[0].toFixed(6)} ${p[1].toFixed(6)} ${p[2].toFixed(6)}`;
    lines.push(
      `  facet normal ${nx.toFixed(6)} ${ny.toFixed(6)} ${nz.toFixed(6)}`,
      "    outer loop",
      `      vertex ${fmt(a)}`,
      `      vertex ${fmt(b)}`,
      `      vertex ${fmt(c)}`,
      "    endloop",
      "  endfacet"
    );
  };

  const n = outer.length;
  for (let k = 0; k < n; k++) {
    const k2 = (k + 1) % n;
    const [ox0, oy0] = outer[k], [ox1, oy1] = outer[k2];
    const [ix0, iy0] = inner[k], [ix1, iy1] = inner[k2];
    const ob0 = [ox0, oy0, 0], ob1 = [ox1, oy1, 0];
    const ot0 = [ox0, oy0, h], ot1 = [ox1, oy1, h];
    const ib0 = [ix0, iy0, 0], ib1 = [ix1, iy1, 0];
    const it0 = [ix0, iy0, h], it1 = [ix1, iy1, h];
    tri(it0, ot0, ot1);
    tri(it0, ot1, it1);
    tri(ib0, ob1, ob0);
    tri(ib0, ib1, ob1);
    tri(ob0, ob1, ot1);
    tri(ob0, ot1, ot0);
    tri(ib0, it1, ib1);
    tri(ib0, it0, it1);
  }
  lines.push("endsolid spur_gear");
  return lines.join("\\n");
}

console.log(gearStl());""",
            "rust": """use std::f64::consts::PI;

fn facet(out: &mut String, a: [f64; 3], b: [f64; 3], c: [f64; 3]) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let mut nx = u[1] * v[2] - u[2] * v[1];
    let mut ny = u[2] * v[0] - u[0] * v[2];
    let mut nz = u[0] * v[1] - u[1] * v[0];
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    if len > 0.0 {
        nx /= len;
        ny /= len;
        nz /= len;
    }
    out.push_str(&format!(
        "  facet normal {:.6} {:.6} {:.6}\\n    outer loop\\n      vertex {:.6} {:.6} {:.6}\\n      vertex {:.6} {:.6} {:.6}\\n      vertex {:.6} {:.6} {:.6}\\n    endloop\\n  endfacet\\n",
        nx, ny, nz, a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]
    ));
}

fn gear_stl(teeth: usize, r: f64, h: f64, r_bore: f64) -> String {
    let r_root = r - 2.8;
    let dp = 2.0 * PI / teeth as f64;
    let pattern = [(0.15, r_root), (0.30, r), (0.55, r), (0.70, r_root)];
    let mut outer = Vec::with_capacity(teeth * 4);
    let mut inner = Vec::with_capacity(teeth * 4);
    for i in 0..teeth {
        let a0 = i as f64 * dp;
        for &(f, rad) in &pattern {
            let (s, c) = (a0 + f * dp).sin_cos();
            outer.push([rad * c, rad * s]);
            inner.push([r_bore * c, r_bore * s]);
        }
    }

    let mut out = String::from("solid spur_gear\\n");
    let n = outer.len();
    for k in 0..n {
        let k2 = (k + 1) % n;
        let ([ox0, oy0], [ox1, oy1]) = (outer[k], outer[k2]);
        let ([ix0, iy0], [ix1, iy1]) = (inner[k], inner[k2]);
        let (ob0, ob1) = ([ox0, oy0, 0.0], [ox1, oy1, 0.0]);
        let (ot0, ot1) = ([ox0, oy0, h], [ox1, oy1, h]);
        let (ib0, ib1) = ([ix0, iy0, 0.0], [ix1, iy1, 0.0]);
        let (it0, it1) = ([ix0, iy0, h], [ix1, iy1, h]);
        facet(&mut out, it0, ot0, ot1);
        facet(&mut out, it0, ot1, it1);
        facet(&mut out, ib0, ob1, ob0);
        facet(&mut out, ib0, ib1, ob1);
        facet(&mut out, ob0, ob1, ot1);
        facet(&mut out, ob0, ot1, ot0);
        facet(&mut out, ib0, it1, ib1);
        facet(&mut out, ib0, it0, it1);
    }
    out.push_str("endsolid spur_gear\\n");
    out
}

fn main() {
    print!("{}", gear_stl(12, 19.0, 8.0, 4.2));
}""",
        },
    },
}

print(f"{'MODEL':10s} {'TASK':4s} {'LANG':6s} {'LOC':>4s} {'BYTES':>6s} {'~TOK':>5s} {'MS':>7s} {'STATUS':8s} DETAIL")
print("-" * 92)

totals = {lang: {"pass": 0, "n": 0, "toks": 0, "loc": 0, "bytes": 0} for lang in ["aleph", "python", "js", "rust"]}

with tempfile.TemporaryDirectory() as d:
    for model in ["flash_lite", "flash", "pro"]:
        for task in ["t1", "t2", "t3"]:
            for lang in ["aleph", "python", "js", "rust"]:
                code = SUBS[model][task][lang]
                loc = len(code.strip().splitlines())
                nbytes = len(code.encode())
                ntok = est_tokens(code)
                totals[lang]["n"] += 1
                totals[lang]["toks"] += ntok
                totals[lang]["loc"] += loc
                totals[lang]["bytes"] += nbytes

                t0 = time.perf_counter()
                ok = False
                detail = ""
                if lang == "aleph":
                    fp = f"{d}/{model}_{task}.al"
                    open(fp, "w").write(code)
                    if task == "t3":
                        cp = subprocess.run([ALEPH, "inspect", fp], capture_output=True, text=True)
                        ok = cp.returncode == 0 and "WT=ok" in cp.stdout
                        detail = "WT=ok (6 formats ready)" if ok else (cp.stderr or cp.stdout).strip().splitlines()[0][:40]
                    else:
                        cp = subprocess.run([ALEPH, "run", fp], capture_output=True, text=True)
                        if cp.returncode == 0:
                            out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip() and not ln.startswith(("Verification", "VM finished"))]
                            if task == "t1":
                                ok = out_lines == ["25", "5050", "610"]
                                detail = f"out={out_lines}"
                            else:
                                ok = out_lines == ["2000"]
                                detail = f"out={out_lines}"
                        else:
                            detail = (cp.stderr or cp.stdout).strip().splitlines()[0][:45]
                elif lang == "python":
                    fp = f"{d}/{model}_{task}.py"
                    open(fp, "w").write(code)
                    cp = subprocess.run(["python3", fp], capture_output=True, text=True)
                    if cp.returncode == 0:
                        if task == "t1":
                            out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                            ok = out_lines in (["25", "5050", "610"], ["25.0", "5050", "610"])
                            detail = f"out={out_lines}"
                        elif task == "t2":
                            out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                            ok = out_lines in (["2000"], ["2000.0"])
                            detail = f"out={out_lines}"
                        else:
                            wt, nf, bnd, nm = check_ascii_stl_watertight(cp.stdout)
                            ok = wt
                            detail = f"STL tris={nf} B={bnd} NM={nm}"
                    else:
                        detail = cp.stderr.strip().splitlines()[-1][:45]
                elif lang == "js":
                    fp = f"{d}/{model}_{task}.js"
                    open(fp, "w").write(code)
                    cp = subprocess.run(["node", fp], capture_output=True, text=True)
                    if cp.returncode == 0:
                        if task == "t1":
                            out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                            ok = out_lines == ["25", "5050", "610"]
                            detail = f"out={out_lines}"
                        elif task == "t2":
                            out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                            ok = out_lines == ["2000"]
                            detail = f"out={out_lines}"
                        else:
                            wt, nf, bnd, nm = check_ascii_stl_watertight(cp.stdout)
                            ok = wt
                            detail = f"STL tris={nf} B={bnd} NM={nm}"
                    else:
                        detail = cp.stderr.strip().splitlines()[0][:45]
                elif lang == "rust":
                    fp = f"{d}/{model}_{task}.rs"
                    bp = f"{d}/{model}_{task}_rs"
                    open(fp, "w").write(code)
                    comp = subprocess.run(["rustc", "-O", fp, "-o", bp], capture_output=True, text=True)
                    if comp.returncode == 0:
                        cp = subprocess.run([bp], capture_output=True, text=True)
                        if cp.returncode == 0:
                            if task == "t1":
                                out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                                ok = out_lines == ["25", "5050", "610"]
                                detail = f"out={out_lines}"
                            elif task == "t2":
                                out_lines = [ln.strip() for ln in cp.stdout.splitlines() if ln.strip()]
                                ok = out_lines == ["2000"]
                                detail = f"out={out_lines}"
                            else:
                                wt, nf, bnd, nm = check_ascii_stl_watertight(cp.stdout)
                                ok = wt
                                detail = f"STL tris={nf} B={bnd} NM={nm}"
                    else:
                        detail = comp.stderr.strip().splitlines()[0][:45]

                ms = (time.perf_counter() - t0) * 1000
                if ok:
                    totals[lang]["pass"] += 1
                print(f"{model:10s} {task:4s} {lang:6s} {loc:4d} {nbytes:6d} {ntok:5d} {ms:7.1f} {'PASS' if ok else 'FAIL':8s} {detail}")

print("\n=== AGGREGATE SUMMARY (9 submissions per language = 3 models x 3 tasks) ===")
for lang in ["aleph", "python", "js", "rust"]:
    t = totals[lang]
    print(f"  {lang:6s}: PASS={t['pass']}/{t['n']} ({100*t['pass']/t['n']:5.1f}%) | total_LOC={t['loc']:3d} | total_bytes={t['bytes']:5d} | total_~tok={t['toks']:4d}")
