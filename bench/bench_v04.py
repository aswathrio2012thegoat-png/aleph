#!/usr/bin/env python3
"""
Reproducible Phase 5 benchmarks for ALEPH v0.4.0 vs Python 3.12, Node.js 22, C (gcc -O2), and Rust (rustc -O).
Measures median wall-clock latency, compile time (for C/Rust), peak RSS (via os.wait4 ru_maxrss),
source/IR/.alc bytes & estimated tokens, and toolchain footprint vs the 10 MB core target.
"""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
ALEPH = ROOT / "target" / "release" / "aleph"


def run_timed(cmd: list[str]) -> tuple[float, int, str]:
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    _, status, rusage = os.wait4(p.pid, 0)
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    out = p.stdout.read() if p.stdout else ""
    err = p.stderr.read() if p.stderr else ""
    p.stdout.close()
    p.stderr.close()
    if os.WEXITSTATUS(status) != 0:
        raise RuntimeError(f"cmd failed {cmd}: {err}\n{out}")
    # On Linux ru_maxrss is in KiB
    return elapsed_ms, int(rusage.ru_maxrss), out.strip()


def bench_median(cmd: list[str], runs: int = 7) -> dict:
    # 1 warmup
    run_timed(cmd)
    times = []
    rss = []
    last_out = ""
    for _ in range(runs):
        ms, kb, out = run_timed(cmd)
        times.append(ms)
        rss.append(kb)
        last_out = out
    return {
        "median_ms": round(statistics.median(times), 3),
        "min_ms": round(min(times), 3),
        "max_ms": round(max(times), 3),
        "peak_rss_kb": max(rss),
        "sample_out": last_out.splitlines()[-1] if last_out else "",
    }


def main() -> int:
    with tempfile.TemporaryDirectory() as td:
        d = pathlib.Path(td)
        results: dict = {"workloads": {}, "footprint": {}, "codecs": {}}

        # ── Footprint ──
        aleph_bytes = ALEPH.stat().st_size
        results["footprint"]["aleph_v04_mb"] = round(aleph_bytes / (1024 * 1024), 3)
        results["footprint"]["aleph_v04_bytes"] = aleph_bytes
        results["footprint"]["target_10mb_pass"] = aleph_bytes < 10 * 1024 * 1024
        node_bin = shutil.which("node")
        if node_bin:
            results["footprint"]["node_bin_mb"] = round(pathlib.Path(node_bin).stat().st_size / (1024 * 1024), 2)
        gcc_bin = shutil.which("gcc")
        if gcc_bin:
            results["footprint"]["gcc_bin_mb"] = round(pathlib.Path(gcc_bin).stat().st_size / (1024 * 1024), 2)

        # ── Workload 1: Recursive fib(18) (parse + verify + execute vs interp / compile+run) ──
        al_fib = d / "fib.al"
        al_fib.write_text(
            "fn fib(n: int[0..25]) -> int decreases n {\n"
            "  if n <= 1 { return n }\n"
            "  return fib(n - 1) + fib(n - 2)\n"
            "}\n"
            "fn main() { out fib(18) }\n"
        )
        py_fib = d / "fib.py"
        py_fib.write_text("def fib(n):\n  return n if n <= 1 else fib(n-1)+fib(n-2)\nprint(fib(18))\n")
        js_fib = d / "fib.js"
        js_fib.write_text("function fib(n){return n<=1?n:fib(n-1)+fib(n-2);} console.log(fib(18));\n")
        c_fib = d / "fib.c"
        c_fib.write_text('#include <stdio.h>\nint fib(int n){return n<=1?n:fib(n-1)+fib(n-2);}\nint main(){printf("%d\\n",fib(18));}\n')
        c_fib_bin = d / "fib_c"
        c_compile_ms, _, _ = run_timed(["gcc", "-O2", str(c_fib), "-o", str(c_fib_bin)])
        rs_fib = d / "fib.rs"
        rs_fib.write_text('fn fib(n:i64)->i64{if n<=1{n}else{fib(n-1)+fib(n-2)}} fn main(){println!("{}",fib(18));}\n')
        rs_fib_bin = d / "fib_rs"
        rs_compile_ms, _, _ = run_timed(["rustc", "-O", str(rs_fib), "-o", str(rs_fib_bin)])

        w1 = {
            "aleph_verify_and_vm": bench_median([str(ALEPH), "run", str(al_fib)]),
            "python3": bench_median(["python3", str(py_fib)]),
            "node": bench_median(["node", str(js_fib)]),
            "c_run_only": bench_median([str(c_fib_bin)]),
            "c_compile_ms": round(c_compile_ms, 2),
            "rust_run_only": bench_median([str(rs_fib_bin)]),
            "rust_compile_ms": round(rs_compile_ms, 2),
            "c_bin_bytes": c_fib_bin.stat().st_size,
            "rust_bin_bytes": rs_fib_bin.stat().st_size,
        }
        results["workloads"]["fib18"] = w1

        # ── Workload 2: Built-in SHA-256("abc") end-to-end process call ──
        py_sha = d / "sha.py"
        py_sha.write_text('import hashlib; print(hashlib.sha256(b"abc").hexdigest())\n')
        js_sha = d / "sha.js"
        js_sha.write_text('const c=require("crypto"); console.log(c.createHash("sha256").update("abc").digest("hex"));\n')
        results["workloads"]["sha256_cli"] = {
            "aleph_math_sha256": bench_median([str(ALEPH), "math", "sha256", "abc"]),
            "python3_hashlib": bench_median(["python3", str(py_sha)]),
            "node_crypto": bench_median(["node", str(js_sha)]),
        }

        # ── Workload 3: Deterministic u64 primality + Pollard-Rho factorization (CLI latency) ──
        al_num = d / "num.al"
        al_num.write_text(
            "fn main() {\n"
            "  out is_prime(2305843009213693951)\n"
            "  out gcd(48000012, 18000004)\n"
            "  out fib_exact(80)\n"
            "}\n"
        )
        results["workloads"]["prime_m61_cli"] = {
            "aleph_math_prime": bench_median([str(ALEPH), "math", "prime", "2305843009213693951"]),
            "aleph_math_factor_big": bench_median([str(ALEPH), "math", "factor", "1000000016000000063"]),
            "aleph_vm_math_bundle": bench_median([str(ALEPH), "run", str(al_num)]),
        }

        # ── Workload 4: DPLL SAT solver (CLI latency) ──
        results["workloads"]["logic_sat_cli"] = {
            "aleph_sat_3cnf": bench_median([str(ALEPH), "logic", "sat", "(a | b) & (!a | c) & (!b | !c) & (a | c)"]),
            "aleph_taut_mp": bench_median([str(ALEPH), "logic", "taut", "((p -> q) & (q -> r) & p) -> r"]),
        }

        # ── Codec sizes on examples/proofs.al ──
        proofs = ROOT / "examples" / "proofs.al"
        alc_out = d / "proofs.alc"
        ir_out = d / "proofs.ir1"
        run_timed([str(ALEPH), "pack", str(proofs), "-o", str(alc_out)])
        run_timed([str(ALEPH), "ir", str(proofs), "-o", str(ir_out)])
        src_bytes = proofs.stat().st_size
        results["codecs"]["proofs_al_bytes"] = src_bytes
        results["codecs"]["proofs_alc_bytes"] = alc_out.stat().st_size
        results["codecs"]["proofs_alc_saved_pct"] = round(100.0 * (1.0 - alc_out.stat().st_size / src_bytes), 1)
        results["codecs"]["proofs_ir1_bytes"] = ir_out.stat().st_size

        out_path = ROOT / "bench" / "v04_bench_results.json"
        out_path.write_text(json.dumps(results, indent=2) + "\n")
        print(json.dumps(results, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
