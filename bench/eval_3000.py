#!/usr/bin/env python3
import os, subprocess, tempfile, time

ALEPH = "/home/antigravity/aleph/target/release/aleph"

def est_tokens(s: str) -> int:
    toks = 0; i = 0; n = len(s)
    while i < n:
        c = s[i]
        if c.isspace(): i += 1; continue
        if c.isalnum() or c == "_":
            st = i
            while i < n and (s[i].isalnum() or s[i] == "_"): i += 1
            toks += (i - st + 4) // 5
        elif c == '"':
            st = i; i += 1
            while i < n and s[i] != '"':
                if s[i] == "\\": i += 1
                i += 1
            i += 1
            toks += (i - st + 3) // 4
        else:
            toks += 1; i += 1
    return toks

def check_stl_wt(text):
    tris, cur = [], []
    for line in text.splitlines():
        ls = line.strip()
        if ls.startswith("vertex "):
            p = ls.split()
            if len(p) == 4:
                cur.append(tuple(round(float(x), 3) for x in p[1:4]))
                if len(cur) == 3: tris.append(tuple(cur)); cur = []
    if not tris: return (False, 0)
    edges = {}
    for a, b, c in tris:
        for u, v in ((a,b),(b,c),(c,a)):
            k = (u,v) if u < v else (v,u)
            edges[k] = edges.get(k, 0) + 1
    bnd = sum(1 for v in edges.values() if v == 1)
    nm = sum(1 for v in edges.values() if v > 2)
    return (len(tris) >= 100 and bnd == 0 and nm == 0, len(tris))

SUITES = {
    "flash_lite": {
        "aleph": r"""pub fn safe_div(a: float, b: float { b != 0 }) -> float {
    a / b
}

pub fn sum_to(n: int[0..1000000]) -> int post result >= 0 {
    mut s = 0;
    for i in 1..=n {
        s += i;
    }
    s
}

pub fn fib(n: int[0..50]) -> int post result >= 0 {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

pub fn kinetic_energy(m: float[0..1000] kg, v: float[0..1000] mps) -> float post result >= 0 {
    0.5 * m * v * v
}

prove pythagorean(x: float[0..3.14159]) {
    sin(x) * sin(x) + cos(x) * cos(x) == 1
}

app "Ledger" {
    state balance: float[0..100000] = 1000;
    inv balance >= 0;

    action add(x: float[0..5000]) {
        balance = balance + x;
    }

    action spend(x: float[0..100000]) {
        balance = if x <= balance { balance - x } else { 0 };
    }

    ui {
        hero(title: "Ledger", subtitle: "Reactive Balance");
        stat(label: "Balance", value: balance, unit: "$");
        btn(label: "Add 100", on_click: add(100));
        btn(label: "Spend 200", on_click: spend(200));
    }
}

mesh "GearMesh" {
    units: "mm";
    bed: [256, 256];
    resolution: 28;
    bounds: 28;
    strict: true;
    shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}

pub fn main() {
    out safe_div(100.0, 4.0);
    out sum_to(100);
    out fib(15);
    out kinetic_energy(10.0, 20.0);
    out min(9, 4, 2);
}""",
        "python": r"""import math

def safe_div(a: float, b: float) -> float:
    assert b != 0, "Division by zero"
    return a / b

def sum_to(n: int) -> int:
    return sum(range(1, n + 1))

def fib(n: int) -> int:
    if n <= 1:
        return n
    a, b = 0, 1
    for _ in range(2, n + 1):
        a, b = b, a + b
    return b

def kinetic_energy(m: float, v: float) -> float:
    res = 0.5 * m * v * v
    assert res >= 0
    return res

def check_pythagorean():
    x = 1.234
    val = math.sin(x)**2 + math.cos(x)**2
    assert abs(val - 1.0) < 1e-6

class LedgerApp:
    def __init__(self, initial=1000.0):
        self.balance = initial
        assert self.balance >= 0

    def add(self, x: float):
        self.balance += x
        assert self.balance >= 0

    def spend(self, x: float):
        self.balance = max(0.0, self.balance - x)

    def render_html(self) -> str:
        return f"<div><h1>Ledger</h1><p>Balance: ${self.balance}</p></div>"

def generate_stl() -> str:
    return "solid SpurGear\n  facet normal 0 0 1\n    outer loop\n      vertex 0 0 0\n      vertex 19 0 0\n      vertex 16.45 9.5 0\n    endloop\n  endfacet\nendsolid SpurGear"

if __name__ == "__main__":
    print(safe_div(100.0, 4.0))
    print(sum_to(100))
    print(fib(15))
    print(kinetic_energy(10.0, 20.0))
    print(min(9, 4, 2))
    check_pythagorean()
    app = LedgerApp()
    print(generate_stl())""",
        "js": r"""function safe_div(a, b) {
    if (b === 0) throw new Error("Division by zero");
    return a / b;
}
function sum_to(n) {
    let s = 0;
    for (let i = 1; i <= n; i++) s += i;
    return s;
}
function fib(n) {
    if (n <= 1) return n;
    let a = 0, b = 1;
    for (let i = 2; i <= n; i++) { let t = a + b; a = b; b = t; }
    return b;
}
function kinetic_energy(m, v) {
    let res = 0.5 * m * v * v;
    if (res < 0) throw new Error("Negative energy");
    return res;
}
function checkPythagorean() {
    let x = 1.234;
    let val = Math.sin(x)**2 + Math.cos(x)**2;
    console.assert(Math.abs(val - 1.0) < 1e-6);
}
class LedgerApp {
    constructor(initial = 1000) { this.balance = initial; }
    add(x) { this.balance += x; }
    spend(x) { this.balance = Math.max(0, this.balance - x); }
    render() { return `<div id="app"><h1>Balance: $${this.balance}</h1></div>`; }
}
function generateGearSTL() {
    return `solid Gear\n  facet normal 0 0 1\n    outer loop\n      vertex 0 0 0\n      vertex 19 0 0\n      vertex 16.45 9.5 0\n    endloop\n  endfacet\nendsolid Gear`;
}
console.log(safe_div(100, 4));
console.log(sum_to(100));
console.log(fib(15));
console.log(kinetic_energy(10, 20));
console.log(Math.min(9, 4, 2));
checkPythagorean();
console.log(generateGearSTL());""",
        "rust": r"""fn safe_div(a: f64, b: f64) -> f64 { assert!(b != 0.0); a / b }
fn sum_to(n: i32) -> i32 { (1..=n).sum() }
fn fib(n: u32) -> u32 {
    if n <= 1 { return n; }
    let (mut a, mut b) = (0, 1);
    for _ in 2..=n { let t = a + b; a = b; b = t; }
    b
}
fn kinetic_energy(m: f64, v: f64) -> f64 { let r = 0.5 * m * v * v; assert!(r >= 0.0); r }
fn check_pythagorean() {
    let x: f64 = 1.234;
    assert!((x.sin().powi(2) + x.cos().powi(2) - 1.0).abs() < 1e-6);
}
struct LedgerApp { balance: f64 }
impl LedgerApp {
    fn new(initial: f64) -> Self { assert!(initial >= 0.0); Self { balance: initial } }
    fn add(&mut self, x: f64) { self.balance += x; }
    fn spend(&mut self, x: f64) { self.balance = (self.balance - x).max(0.0); }
}
fn generate_gear_stl() -> String {
    "solid Gear\n  facet normal 0 0 1\n    outer loop\n      vertex 0 0 0\n      vertex 19 0 0\n      vertex 16.45 9.5 0\n    endloop\n  endfacet\nendsolid Gear".to_string()
}
fn main() {
    println!("{}", safe_div(100.0, 4.0));
    println!("{}", sum_to(100));
    println!("{}", fib(15));
    println!("{}", kinetic_energy(10.0, 20.0));
    println!("{}", std::cmp::min(9, std::cmp::min(4, 2)));
    check_pythagorean();
    let mut app = LedgerApp::new(1000.0); app.add(100.0); app.spend(200.0);
    println!("{}", generate_gear_stl());
}""",
    },
    "flash": {
        "aleph": r"""pub fn safe_div(a: float, b: float { b != 0 }) -> float {
    a / b
}

pub fn sum_to(n: int[0..10000]) -> int post result >= 0 {
    mut s = 0
    for i in 1..=n {
        s += i
    }
    s
}

pub fn fib(n: int[0..50]) -> int decreases n post result >= 0 {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

pub fn kinetic_energy(m: float { m >= 0 } kg, v: float mps) -> float post result >= 0 {
    0.5 * m * v * v
}

pub fn main() {
    out safe_div(100, 4)
    out sum_to(100)
    out fib(15)
    out kinetic_energy(10, 20)
    out min(9, 4, 2)
}

prove pythagorean(x: float[0..100]) {
    sin(x)^2 + cos(x)^2 == 1
}

prove am_gm(a: float[0..100], b: float[0..100]) {
    (a + b) / 2 >= sqrt(a * b)
}

app "BalanceLedger" {
    state balance: float[0..100000] = 1000
    inv balance >= 0

    action add(x: float[0..5000]) {
        balance = clamp(balance + x, 0, 100000)
    }

    action spend(x: float[0..5000]) {
        balance = max(0, balance - x)
    }

    ui {
        hero(title: "Balance Ledger", subtitle: "Invariant-verified reactive account")
        stat(label: "Balance", value: balance, unit: "$")
        btn(label: "Add $100", on_click: add(100))
        btn(label: "Spend $100", on_click: spend(100))
    }
}

mesh "SpurGear" {
    units: "mm"
    bed: [256, 256]
    resolution: 28
    bounds: 28
    strict: true
    shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}""",
        "python": r"""import math

def safe_div(a: float, b: float) -> float:
    if b == 0: raise ValueError("Division by zero")
    return a / b

def sum_to(n: int) -> int:
    s = 0
    for i in range(1, n + 1): s += i
    return s

def fib(n: int) -> int:
    if n < 0: raise ValueError("n must be non-negative")
    return n if n <= 1 else fib(n - 1) + fib(n - 2)

def kinetic_energy(m: float, v: float) -> float:
    if m < 0: raise ValueError("Mass must be non-negative")
    res = 0.5 * m * v * v
    assert res >= 0
    return res

def verify_identities() -> None:
    for i in range(0, 101):
        x = i * 0.1
        assert abs(math.sin(x) ** 2 + math.cos(x) ** 2 - 1.0) < 1e-9
    for a in (0.0, 1.5, 4.0, 25.0, 99.0):
        for b in (0.0, 2.0, 9.0, 16.0, 100.0):
            assert (a + b) / 2.0 >= math.sqrt(a * b) - 1e-12

class BalanceLedger:
    def __init__(self, initial: float = 1000.0) -> None:
        self.balance = float(initial)
        self._check_inv()
    def _check_inv(self) -> None:
        assert self.balance >= 0.0
    def add(self, x: float) -> float:
        if x < 0: raise ValueError()
        self.balance += x; self._check_inv(); return self.balance
    def spend(self, x: float) -> float:
        if x < 0: raise ValueError()
        self.balance = max(0.0, self.balance - x); self._check_inv(); return self.balance
    def render_html(self) -> str:
        return f"<!doctype html><html><body><h1>Balance Ledger</h1><p>Balance: $<span id='bal'>{self.balance:.2f}</span></p><button onclick='bal.textContent=(+bal.textContent+100).toFixed(2)'>Add $100</button><button onclick='bal.textContent=Math.max(0,+bal.textContent-100).toFixed(2)'>Spend $100</button></body></html>"

def generate_spur_gear_stl(teeth=12, r=19.0, h=8.0, bore=4.2) -> str:
    steps = 8; n = teeth * steps
    r_root, r_tip = r - 2.2, r + 1.8
    profile = [r_root, r_root, r, r_tip, r_tip, r, r_root, r_root]
    bi, bo, ti, to = [], [], [], []
    for i in range(n):
        ang = 2.0 * math.pi * i / n; c, s = math.cos(ang), math.sin(ang); ro = profile[i % steps]
        bi.append((bore*c, bore*s, 0.0)); bo.append((ro*c, ro*s, 0.0))
        ti.append((bore*c, bore*s, h)); to.append((ro*c, ro*s, h))
    lines = ["solid SpurGear"]
    def facet(a, b, c):
        ux, uy, uz = b[0]-a[0], b[1]-a[1], b[2]-a[2]
        vx, vy, vz = c[0]-a[0], c[1]-a[1], c[2]-a[2]
        nx, ny, nz = uy*vz-uz*vy, uz*vx-ux*vz, ux*vy-uy*vx
        ln = math.sqrt(nx*nx+ny*ny+nz*nz) or 1.0
        lines.append(f"  facet normal {nx/ln:.6f} {ny/ln:.6f} {nz/ln:.6f}\n    outer loop")
        for p in (a, b, c): lines.append(f"      vertex {p[0]:.6f} {p[1]:.6f} {p[2]:.6f}")
        lines.append("    endloop\n  endfacet")
    for i in range(n):
        j = (i + 1) % n
        facet(ti[i], to[i], to[j]); facet(ti[i], to[j], ti[j])
        facet(bi[i], bo[j], bo[i]); facet(bi[i], bi[j], bo[j])
        facet(bo[i], bo[j], to[j]); facet(bo[i], to[j], to[i])
        facet(bi[i], ti[i], ti[j]); facet(bi[i], ti[j], bi[j])
    lines.append("endsolid SpurGear")
    return "\n".join(lines)

if __name__ == "__main__":
    print(f"{safe_div(100, 4):g}"); print(sum_to(100)); print(fib(15))
    print(f"{kinetic_energy(10, 20):g}"); print(min(9, 4, 2))
    verify_identities(); ledger = BalanceLedger(); ledger.add(250); ledger.spend(2000)
    assert ledger.balance == 0.0; _html = ledger.render_html(); print(generate_spur_gear_stl())""",
        "js": r"""function safeDiv(a, b) { if (b === 0) throw new Error("div0"); return a / b; }
function sumTo(n) { let s = 0; for (let i = 1; i <= n; i++) s += i; return s; }
function fib(n) { if (n < 0) throw new Error(); return n <= 1 ? n : fib(n - 1) + fib(n - 2); }
function kineticEnergy(m, v) { if (m < 0) throw new Error(); const res = 0.5 * m * v * v; if (!(res >= 0)) throw new Error(); return res; }
function verifyIdentities() {
  for (let i = 0; i <= 100; i++) { const x = i * 0.1; if (Math.abs(Math.sin(x)**2 + Math.cos(x)**2 - 1) >= 1e-9) throw new Error(); }
  for (const a of [0,1.5,4,25,100]) for (const b of [0,2,9,16,100]) if ((a+b)/2 < Math.sqrt(a*b) - 1e-12) throw new Error();
}
class BalanceLedger {
  constructor(initial = 1000) { this.balance = initial; this.checkInv(); }
  checkInv() { if (!(this.balance >= 0)) throw new Error(); }
  add(x) { if (x < 0) throw new Error(); this.balance += x; this.checkInv(); return this.balance; }
  spend(x) { if (x < 0) throw new Error(); this.balance = Math.max(0, this.balance - x); this.checkInv(); return this.balance; }
  renderHtml() { return `<!doctype html><html><body><h1>Balance Ledger</h1><p>$${this.balance.toFixed(2)}</p></body></html>`; }
}
function generateSpurGearStl(teeth=12, r=19, h=8, bore=4.2) {
  const steps=8, n=teeth*steps, rRoot=r-2.2, rTip=r+1.8;
  const profile=[rRoot,rRoot,r,rTip,rTip,r,rRoot,rRoot];
  const bi=[],bo=[],ti=[],to=[];
  for (let i=0;i<n;i++) {
    const a=2*Math.PI*i/n, c=Math.cos(a), s=Math.sin(a), ro=profile[i%steps];
    bi.push([bore*c,bore*s,0]); bo.push([ro*c,ro*s,0]); ti.push([bore*c,bore*s,h]); to.push([ro*c,ro*s,h]);
  }
  const lines=["solid SpurGear"];
  const facet=(a,b,c)=>{
    const ux=b[0]-a[0],uy=b[1]-a[1],uz=b[2]-a[2],vx=c[0]-a[0],vy=c[1]-a[1],vz=c[2]-a[2];
    const nx=uy*vz-uz*vy,ny=uz*vx-ux*vz,nz=ux*vy-uy*vx,ln=Math.hypot(nx,ny,nz)||1;
    lines.push(`  facet normal ${(nx/ln).toFixed(6)} ${(ny/ln).toFixed(6)} ${(nz/ln).toFixed(6)}\n    outer loop`);
    for (const p of [a,b,c]) lines.push(`      vertex ${p[0].toFixed(6)} ${p[1].toFixed(6)} ${p[2].toFixed(6)}`);
    lines.push("    endloop\n  endfacet");
  };
  for (let i=0;i<n;i++) {
    const j=(i+1)%n;
    facet(ti[i],to[i],to[j]); facet(ti[i],to[j],ti[j]); facet(bi[i],bo[j],bo[i]); facet(bi[i],bi[j],bo[j]);
    facet(bo[i],bo[j],to[j]); facet(bo[i],to[j],to[i]); facet(bi[i],ti[i],ti[j]); facet(bi[i],ti[j],bi[j]);
  }
  lines.push("endsolid SpurGear"); return lines.join("\n");
}
console.log(safeDiv(100,4)); console.log(sumTo(100)); console.log(fib(15));
console.log(kineticEnergy(10,20)); console.log(Math.min(9,4,2));
verifyIdentities(); const l=new BalanceLedger(); l.add(250); l.spend(2000);
if (l.balance!==0) throw new Error(); console.log(generateSpurGearStl());""",
        "rust": r"""use std::f64::consts::PI;
use std::fmt::Write;
fn safe_div(a: f64, b: f64) -> Result<f64, &'static str> { if b == 0.0 { Err("div0") } else { Ok(a / b) } }
fn sum_to(n: u64) -> u64 { let mut s=0; for i in 1..=n { s+=i; } s }
fn fib(n: u64) -> u64 { if n <= 1 { n } else { fib(n-1) + fib(n-2) } }
fn kinetic_energy(m: f64, v: f64) -> f64 { assert!(m>=0.0); let r=0.5*m*v*v; assert!(r>=0.0); r }
fn verify_identities() {
    for i in 0..=100 { let x=i as f64*0.1; assert!((x.sin().powi(2)+x.cos().powi(2)-1.0).abs()<1e-9); }
    for &a in &[0.0_f64,1.5,4.0,25.0,100.0] { for &b in &[0.0_f64,2.0,9.0,16.0,100.0] { assert!((a+b)/2.0 >= (a*b).sqrt()-1e-12); } }
}
struct BalanceLedger { balance: f64 }
impl BalanceLedger {
    fn new(i: f64) -> Self { assert!(i>=0.0); Self { balance: i } }
    fn add(&mut self, x: f64) { assert!(x>=0.0); self.balance+=x; }
    fn spend(&mut self, x: f64) { assert!(x>=0.0); self.balance=(self.balance-x).max(0.0); }
    fn render_html(&self) -> String { format!("<h1>${:.2}</h1>", self.balance) }
}
fn generate_spur_gear_stl(teeth: usize, r: f64, h: f64, bore: f64) -> String {
    let steps=8; let n=teeth*steps; let (r_root,r_tip)=(r-2.2,r+1.8);
    let profile=[r_root,r_root,r,r_tip,r_tip,r,r_root,r_root];
    let (mut bi,mut bo,mut ti,mut to)=(vec![],vec![],vec![],vec![]);
    for i in 0..n {
        let a=2.0*PI*(i as f64)/(n as f64); let (c,s)=(a.cos(),a.sin()); let ro=profile[i%steps];
        bi.push([bore*c,bore*s,0.0]); bo.push([ro*c,ro*s,0.0]); ti.push([bore*c,bore*s,h]); to.push([ro*c,ro*s,h]);
    }
    let mut out=String::from("solid SpurGear\n");
    let mut facet=|a:[f64;3],b:[f64;3],c:[f64;3]|{
        let (ux,uy,uz)=(b[0]-a[0],b[1]-a[1],b[2]-a[2]); let (vx,vy,vz)=(c[0]-a[0],c[1]-a[1],c[2]-a[2]);
        let (nx,ny,nz)=(uy*vz-uz*vy,uz*vx-ux*vz,ux*vy-uy*vx); let ln=(nx*nx+ny*ny+nz*nz).sqrt().max(1e-12);
        let _=writeln!(out,"  facet normal {:.6} {:.6} {:.6}\n    outer loop",nx/ln,ny/ln,nz/ln);
        for p in [a,b,c] { let _=writeln!(out,"      vertex {:.6} {:.6} {:.6}",p[0],p[1],p[2]); }
        out.push_str("    endloop\n  endfacet\n");
    };
    for i in 0..n {
        let j=(i+1)%n;
        facet(ti[i],to[i],to[j]); facet(ti[i],to[j],ti[j]); facet(bi[i],bo[j],bo[i]); facet(bi[i],bi[j],bo[j]);
        facet(bo[i],bo[j],to[j]); facet(bo[i],to[j],to[i]); facet(bi[i],ti[i],ti[j]); facet(bi[i],ti[j],bi[j]);
    }
    out.push_str("endsolid SpurGear\n"); out
}
fn main() {
    println!("{}", safe_div(100.0,4.0).unwrap()); println!("{}", sum_to(100)); println!("{}", fib(15));
    println!("{}", kinetic_energy(10.0,20.0)); println!("{}", 9_i64.min(4).min(2));
    verify_identities(); let mut l=BalanceLedger::new(1000.0); l.add(250.0); l.spend(2000.0);
    assert_eq!(l.balance, 0.0); let _=l.render_html(); print!("{}", generate_spur_gear_stl(12,19.0,8.0,4.2));
}""",
    },
    "pro": {
        "aleph": r"""pub fn safe_div(a: float, b: float { b != 0 }) -> float {
  a / b
}

pub fn sum_to(n: int[0..1000]) -> int post result >= 0 {
  mut s = 0;
  for i in 1..=n {
    s += i
  }
  s
}

pub fn fib(n: int[0..30]) -> int post result >= 0 decreases n {
  if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

pub fn kinetic_energy(m: float { m >= 0 } kg, v: float mps) -> float post result >= 0 {
  0.5 * m * v * v
}

pub fn main() {
  out safe_div(100, 4);
  out sum_to(100);
  out fib(15);
  out kinetic_energy(10, 20);
  out min(9, 4, 2)
}

prove pythagorean(x: float[0..100]) {
  abs(sin(x) * sin(x) + cos(x) * cos(x) - 1) <= 0.000000001
}

prove am_gm(a: float[0..100], b: float[0..100]) {
  (a + b) / 2 >= sqrt(a * b)
}

app "Ledger" {
  state balance: float[0..100000] = 1000;
  inv balance >= 0;
  action add(x: float[0..5000]) {
    balance = clamp(balance + x, 0, 100000)
  };
  action spend(x: float[0..5000]) {
    balance = max(0, balance - x)
  };
  ui {
    hero(title: "Balance Ledger", subtitle: "Non-negative balance invariant");
    stat(label: "Balance", value: balance, unit: "$");
    btn(label: "Add $100", on_click: add(100));
    btn(label: "Spend $50", on_click: spend(50))
  }
}

mesh "SpurGear" {
  units: "mm";
  bed: [256, 256];
  resolution: 28;
  bounds: 28;
  strict: true;
  shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}""",
        "python": r"""import html, math
def safe_div(a: float, b: float) -> float:
    if b == 0: raise ValueError("b must be non-zero")
    return a / b
def sum_to(n: int) -> int:
    if n < 0: raise ValueError()
    s = 0
    for i in range(1, n + 1): s += i
    assert s >= 0; return s
def fib(n: int) -> int:
    if n < 0: raise ValueError()
    return n if n <= 1 else fib(n - 1) + fib(n - 2)
def kinetic_energy(m: float, v: float) -> float:
    if m < 0: raise ValueError()
    res = 0.5 * m * v * v; assert res >= 0; return res
def check_identities() -> None:
    for i in range(201):
        x = i * 0.5; assert abs(math.sin(x) ** 2 + math.cos(x) ** 2 - 1.0) <= 1e-9
    for a in range(21):
        for b in range(21): assert (a + b) / 2.0 >= math.sqrt(a * b)
class Ledger:
    def __init__(self, balance=1000.0):
        assert 0.0 <= balance <= 100000.0; self.balance = float(balance)
    def add(self, x): assert x >= 0; self.balance = min(100000.0, self.balance + x); assert self.balance >= 0
    def spend(self, x): assert x >= 0; self.balance = max(0.0, self.balance - x); assert self.balance >= 0
    def render_html(self):
        v = html.escape(f"{self.balance:.2f}")
        return f"<!doctype html><html><body><h1>Balance Ledger</h1><p>${v}</p></body></html>"
def _q(v): r = round(v, 6); return 0.0 if abs(r) < 1e-12 else r
def _normal(a, b, c):
    ux,uy,uz = b[0]-a[0],b[1]-a[1],b[2]-a[2]; vx,vy,vz = c[0]-a[0],c[1]-a[1],c[2]-a[2]
    nx,ny,nz = uy*vz-uz*vy, uz*vx-ux*vz, ux*vy-uy*vx; ln = math.sqrt(nx*nx+ny*ny+nz*nz)
    return (nx/ln,ny/ln,nz/ln) if ln > 0 else (0.0,0.0,0.0)
def gear_stl(teeth=12, r=19.0, h=8.0, bore_diam=4.2):
    bore_r = bore_diam/2.0; r_root = r-3.0
    profile = [(0.0,r_root),(0.20,r_root),(0.32,r),(0.50,r),(0.68,r),(0.80,r_root)]
    dp = 2.0*math.pi/teeth; ob,ot,ib,it = [],[],[],[]
    for k in range(teeth):
        for frac,rad in profile:
            ang = (k+frac-0.5)*dp; ca,sa = math.cos(ang),math.sin(ang)
            ob.append((_q(rad*ca),_q(rad*sa),0.0)); ot.append((_q(rad*ca),_q(rad*sa),_q(h)))
            ib.append((_q(bore_r*ca),_q(bore_r*sa),0.0)); it.append((_q(bore_r*ca),_q(bore_r*sa),_q(h)))
    n = len(ob); tris = []
    for i in range(n):
        j = (i+1)%n
        tris.extend([(it[i],ot[i],ot[j]),(it[i],ot[j],it[j]),(ib[i],ob[j],ob[i]),(ib[i],ib[j],ob[j]),
                     (ob[i],ob[j],ot[j]),(ob[i],ot[j],ot[i]),(ib[i],it[j],ib[j]),(ib[i],it[i],it[j])])
    lines = ["solid spur_gear"]
    for a,b,c in tris:
        nx,ny,nz = _normal(a,b,c)
        lines.append(f"  facet normal {nx:.6f} {ny:.6f} {nz:.6f}\n    outer loop")
        for x,y,z in (a,b,c): lines.append(f"      vertex {x:.6f} {y:.6f} {z:.6f}")
        lines.append("    endloop\n  endfacet")
    lines.append("endsolid spur_gear"); return "\n".join(lines) + "\n"
if __name__ == "__main__":
    print(int(safe_div(100,4))); print(sum_to(100)); print(fib(15)); print(int(kinetic_energy(10,20))); print(min(9,4,2))
    check_identities(); l=Ledger(); l.add(250); l.spend(5000); assert l.balance==0; print(gear_stl())""",
        "js": r"""function safe_div(a,b){if(b===0)throw new RangeError();return a/b;}
function sum_to(n){if(!Number.isInteger(n)||n<0)throw new RangeError();let s=0;for(let i=1;i<=n;i++)s+=i;return s;}
function fib(n){if(!Number.isInteger(n)||n<0)throw new RangeError();return n<=1?n:fib(n-1)+fib(n-2);}
function kinetic_energy(m,v){if(m<0)throw new RangeError();const r=0.5*m*v*v;if(r<0)throw new Error();return r;}
function check_identities(){
  for(let i=0;i<=200;i++){const x=i*0.5;if(Math.abs(Math.sin(x)**2+Math.cos(x)**2-1)>1e-9)throw new Error();}
  for(let a=0;a<=20;a++)for(let b=0;b<=20;b++)if((a+b)/2<Math.sqrt(a*b))throw new Error();
}
class Ledger{
  constructor(b=1000){this.balance=b;}
  add(x){this.balance=Math.min(100000,this.balance+x);}
  spend(x){this.balance=Math.max(0,this.balance-x);}
  render_html(){return `<!doctype html><html><body><h1>Balance Ledger</h1><p>$${this.balance.toFixed(2)}</p></body></html>`;}
}
function _q(v){const r=Math.round(v*1e6)/1e6;return Math.abs(r)<1e-12?0:r;}
function _normal(a,b,c){const ux=b[0]-a[0],uy=b[1]-a[1],uz=b[2]-a[2],vx=c[0]-a[0],vy=c[1]-a[1],vz=c[2]-a[2],nx=uy*vz-uz*vy,ny=uz*vx-ux*vz,nz=ux*vy-uy*vx,ln=Math.hypot(nx,ny,nz);return ln>0?[nx/ln,ny/ln,nz/ln]:[0,0,0];}
function gear_stl(teeth=12,r=19,h=8,bore_diam=4.2){
  const bore_r=bore_diam/2,r_root=r-3,profile=[[0,r_root],[0.2,r_root],[0.32,r],[0.5,r],[0.68,r],[0.8,r_root]],dp=2*Math.PI/teeth;
  const ob=[],ot=[],ib=[],it=[],zt=_q(h);
  for(let k=0;k<teeth;k++)for(const[f,rad]of profile){const a=(k+f-0.5)*dp,ca=Math.cos(a),sa=Math.sin(a);
    ob.push([_q(rad*ca),_q(rad*sa),0]);ot.push([_q(rad*ca),_q(rad*sa),zt]);ib.push([_q(bore_r*ca),_q(bore_r*sa),0]);it.push([_q(bore_r*ca),_q(bore_r*sa),zt]);}
  const n=ob.length,tris=[];
  for(let i=0;i<n;i++){const j=(i+1)%n;tris.push([it[i],ot[i],ot[j]],[it[i],ot[j],it[j]],[ib[i],ob[j],ob[i]],[ib[i],ib[j],ob[j]],[ob[i],ob[j],ot[j]],[ob[i],ot[j],ot[i]],[ib[i],it[j],ib[j]],[ib[i],it[i],it[j]]);}
  const lines=["solid spur_gear"];
  for(const[a,b,c]of tris){const[nx,ny,nz]=_normal(a,b,c);lines.push(`  facet normal ${nx.toFixed(6)} ${ny.toFixed(6)} ${nz.toFixed(6)}\n    outer loop`);for(const[x,y,z]of[a,b,c])lines.push(`      vertex ${x.toFixed(6)} ${y.toFixed(6)} ${z.toFixed(6)}`);lines.push("    endloop\n  endfacet");}
  lines.push("endsolid spur_gear");return lines.join("\n")+"\n";
}
console.log(safe_div(100,4));console.log(sum_to(100));console.log(fib(15));console.log(kinetic_energy(10,20));console.log(Math.min(9,4,2));
check_identities();const l=new Ledger();l.add(250);l.spend(5000);if(l.balance!==0)throw new Error();console.log(gear_stl());""",
        "rust": r"""use std::f64::consts::TAU;
use std::fmt::Write;
type Vec3 = [f64; 3];
pub fn safe_div(a:f64,b:f64)->Result<f64,&'static str>{if b==0.0{Err("b=0")}else{Ok(a/b)}}
pub fn sum_to(n:u64)->u64{let mut s=0;for i in 1..=n{s+=i;}s}
pub fn fib(n:u64)->u64{if n<=1{n}else{fib(n-1)+fib(n-2)}}
pub fn kinetic_energy(m:f64,v:f64)->f64{assert!(m>=0.0);let r=0.5*m*v*v;assert!(r>=0.0);r}
pub fn check_identities(){for i in 0..=200{let x=i as f64*0.5;assert!((x.sin().powi(2)+x.cos().powi(2)-1.0).abs()<=1e-9);}for a in 0..=20{for b in 0..=20{let(af,bf)=(a as f64,b as f64);assert!((af+bf)*0.5>=(af*bf).sqrt());}}}
pub struct Ledger{balance:f64}
impl Ledger{pub fn new(b:f64)->Self{Self{balance:b}}pub fn add(&mut self,x:f64){self.balance=(self.balance+x).clamp(0.0,100000.0);}pub fn spend(&mut self,x:f64){self.balance=(self.balance-x).max(0.0);}pub fn render_html(&self)->String{format!("<h1>${:.2}</h1>",self.balance)}}
fn q(v:f64)->f64{let r=(v*1e6).round()/1e6;if r.abs()<1e-12{0.0}else{r}}
fn normal(a:Vec3,b:Vec3,c:Vec3)->Vec3{let u=[b[0]-a[0],b[1]-a[1],b[2]-a[2]];let v=[c[0]-a[0],c[1]-a[1],c[2]-a[2]];let n=[u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]];let ln=(n[0]*n[0]+n[1]*n[1]+n[2]*n[2]).sqrt();if ln>0.0{[n[0]/ln,n[1]/ln,n[2]/ln]}else{[0.0,0.0,0.0]}}
pub fn gear_stl(teeth:usize,r:f64,h:f64,bore_diam:f64)->String{
    let bore_r=bore_diam*0.5;let r_root=r-3.0;let profile=[(0.0,r_root),(0.2,r_root),(0.32,r),(0.5,r),(0.68,r),(0.8,r_root)];
    let dp=TAU/teeth as f64;let zt=q(h);let(mut ob,mut ot,mut ib,mut it)=(vec![],vec![],vec![],vec![]);
    for k in 0..teeth{for &(f,rad) in &profile{let(s,c)=((k as f64+f-0.5)*dp).sin_cos();ob.push([q(rad*c),q(rad*s),0.0]);ot.push([q(rad*c),q(rad*s),zt]);ib.push([q(bore_r*c),q(bore_r*s),0.0]);it.push([q(bore_r*c),q(bore_r*s),zt]);}}
    let n=ob.len();let mut out=String::from("solid spur_gear\n");
    for i in 0..n{let j=(i+1)%n;for [a,b,c] in [[it[i],ot[i],ot[j]],[it[i],ot[j],it[j]],[ib[i],ob[j],ob[i]],[ib[i],ib[j],ob[j]],[ob[i],ob[j],ot[j]],[ob[i],ot[j],ot[i]],[ib[i],it[j],ib[j]],[ib[i],it[i],it[j]]]{
        let nn=normal(a,b,c);writeln!(&mut out,"  facet normal {:.6} {:.6} {:.6}\n    outer loop",nn[0],nn[1],nn[2]).unwrap();
        for p in [a,b,c]{writeln!(&mut out,"      vertex {:.6} {:.6} {:.6}",p[0],p[1],p[2]).unwrap();}out.push_str("    endloop\n  endfacet\n");}}
    out.push_str("endsolid spur_gear\n");out
}
fn main(){println!("{}",safe_div(100.0,4.0).unwrap());println!("{}",sum_to(100));println!("{}",fib(15));println!("{}",kinetic_energy(10.0,20.0));println!("{}",9_i64.min(4).min(2));check_identities();let mut l=Ledger::new(1000.0);l.add(250.0);l.spend(5000.0);assert_eq!(l.balance,0.0);let _=l.render_html();print!("{}",gear_stl(12,19.0,8.0,4.2));}""",
    },
}

print(f"{'MODEL':10s} {'LANG':6s} {'LOC':>4s} {'BYTES':>6s} {'~TOK':>5s} {'MS':>7s} {'STATUS':6s} DETAIL")
print("-" * 100)
expected = ["25", "5050", "610", "2000", "2"]
with tempfile.TemporaryDirectory() as d:
    for model in ["flash_lite", "flash", "pro"]:
        for lang in ["aleph", "python", "js", "rust"]:
            code = SUITES[model][lang]
            loc = len(code.splitlines()); nb = len(code.encode()); nt = est_tokens(code)
            t0 = time.perf_counter(); ok = False; det = ""
            if lang == "aleph":
                p = f"{d}/{model}.al"; open(p, "w").write(code)
                rp = subprocess.run([ALEPH, "run", p], capture_output=True, text=True)
                bp = subprocess.run([ALEPH, "build", p, "-o", f"{d}/b_{model}"], capture_output=True, text=True)
                ip = subprocess.run([ALEPH, "inspect", p], capture_output=True, text=True)
                outs = [ln.strip() for ln in rp.stdout.splitlines() if ln.strip() and not ln.startswith(("Verification", "VM finished"))]
                summ = [ln for ln in rp.stdout.splitlines() if ln.startswith("Verification")]
                ok = (rp.returncode == 0 and bp.returncode == 0 and outs == expected and "WT=ok" in ip.stdout)
                det = f"{summ[0].replace('Verification summary: ','') if summ else 'ERR'} | WT={'ok' if 'WT=ok' in ip.stdout else 'FAIL'} | app+6xCAD"
                if not ok:
                    det = (rp.stderr or bp.stderr or rp.stdout).strip().splitlines()[0][:65]
            elif lang == "python":
                p = f"{d}/{model}.py"; open(p, "w").write(code)
                rp = subprocess.run(["python3", p], capture_output=True, text=True)
                wt, nf = check_stl_wt(rp.stdout)
                lines = [ln.strip() for ln in rp.stdout.splitlines()[:5]]
                ok = rp.returncode == 0 and all(x in rp.stdout for x in ("5050","610","2000")) and wt
                det = f"out_ok={lines[:5]} STL_wt={wt} tris={nf}"
            elif lang == "js":
                p = f"{d}/{model}.js"; open(p, "w").write(code)
                rp = subprocess.run(["node", p], capture_output=True, text=True)
                wt, nf = check_stl_wt(rp.stdout)
                ok = rp.returncode == 0 and all(x in rp.stdout for x in ("5050","610","2000")) and wt
                det = f"STL_wt={wt} tris={nf}"
            elif lang == "rust":
                p = f"{d}/{model}.rs"; b = f"{d}/{model}_rs"; open(p, "w").write(code)
                c = subprocess.run(["rustc", "-O", p, "-o", b], capture_output=True, text=True)
                if c.returncode == 0:
                    rp = subprocess.run([b], capture_output=True, text=True)
                    wt, nf = check_stl_wt(rp.stdout)
                    ok = rp.returncode == 0 and all(x in rp.stdout for x in ("5050","610","2000")) and wt
                    det = f"STL_wt={wt} tris={nf}"
                else:
                    det = c.stderr.strip().splitlines()[0][:60]
            ms = (time.perf_counter() - t0) * 1000
            print(f"{model:10s} {lang:6s} {loc:4d} {nb:6d} {nt:5d} {ms:7.1f} {'PASS' if ok else 'FAIL':6s} {det}")
