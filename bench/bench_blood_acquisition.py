#!/usr/bin/env python3
"""Reproducible baseline-vs-new benchmark suite for ALEPH Blood Capability Acquisition.

Measures on identical hardware and workloads (no fabricated numbers):
- Binary size (bytes)
- Standard CLI check/prove/effects/ir/inspect/fuzz latency & per-process peak RSS (os.wait4)
- AIE cold / warm / single-function-edit incremental / comment-churn latency & hit rates
- ASME safety + IR1 verification latency
- AES capability analysis + deterministic mocks
- AVF property testing + shrinking + replay + finite-state BFS model checking
- DX formatter check, linter, @derive expansion, structured concurrency throughput
- Phase 6 Stage-0 ALEPH self-host seed (`check` + `run`)
"""
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(REPO, "target", "release", "aleph")


def run_measured(cmd, cwd=REPO):
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    _, status, ru = os.wait4(p.pid, 0)
    ms = (time.perf_counter() - t0) * 1000.0
    out = p.stdout.read()
    err = p.stderr.read()
    p.stdout.close()
    p.stderr.close()
    rc = os.waitstatus_to_exitcode(status)
    return rc, ms, ru.ru_maxrss, out, err


def stats_ms(samples):
    s = sorted(samples)
    med = round(statistics.median(s), 2)
    p95 = round(s[min(len(s) - 1, max(0, int((0.95 * len(s)) + 0.999) - 1))], 2)
    return {"median_ms": med, "p95_ms": p95, "samples_ms": [round(x, 2) for x in s]}


def bench_cmd(args, runs=7, allow_fail=False):
    ms_list, rss_list = [], []
    last_out, last_rc = "", 0
    for _ in range(runs):
        rc, ms, rss, out, err = run_measured([BIN] + args)
        if not allow_fail and rc != 0:
            raise RuntimeError(f"Command {args} failed rc={rc}: {err}\n{out}")
        ms_list.append(ms)
        rss_list.append(rss)
        last_out, last_rc = out, rc
    return {
        **stats_ms(ms_list),
        "peak_rss_kib_median": int(statistics.median(rss_list)),
        "exit_code": last_rc,
        "last_stdout_bytes": len(last_out),
    }


def main():
    assert os.path.isfile(BIN), f"Missing release binary: {BIN}"
    results = {
        "env": {
            "platform": platform.platform(),
            "cpus": os.cpu_count(),
            "python": sys.version.split()[0],
        },
        "binary_bytes": os.path.getsize(BIN),
        "baseline_cli": {},
        "aie": {},
        "new_capabilities": {},
        "stage0_selfhost": {},
    }

    # 1. Existing ALEPH CLI workloads (direct comparison vs pre-acquisition baseline)
    for label, args in [
        ("check proofs.al", ["check", "examples/proofs.al", "--json"]),
        ("prove proofs.al", ["prove", "examples/proofs.al", "--json"]),
        ("effects proofs.al", ["effects", "examples/proofs.al", "--json"]),
        ("ir proofs.al", ["ir", "examples/proofs.al"]),
        ("inspect sculta_gear.al", ["inspect", "examples/sculta_gear.al"]),
        ("fuzz proofs.al", ["fuzz", "examples/proofs.al", "--iters", "64"]),
    ]:
        results["baseline_cli"][label] = bench_cmd(args, runs=7)

    # 2. Phase 1 AIE cold / warm / comment-churn / single-fn edit / parallel sweep
    tmp = tempfile.mkdtemp(prefix="aleph_aie_bench_")
    try:
        cache_dir = os.path.join(tmp, "cache")
        src_lines = []
        for i in range(24):
            src_lines.append(
                f"fn worker_{i}(x: int[1..100]) -> int[1..10000] {{ return x * x; }}"
            )
        src_lines.append("fn root(z: int[1..100]) -> int[1..10000] { return worker_0(z); }")
        f_v1 = os.path.join(tmp, "big.al")
        with open(f_v1, "w") as fh:
            fh.write("\n".join(src_lines) + "\n")

        # Cold (jobs=1)
        shutil.rmtree(cache_dir, ignore_errors=True)
        rc, ms_cold1, rss_c1, out_c1, err_c1 = run_measured([BIN, "aie", "check", f_v1, "--cache-dir", cache_dir, "--jobs", "1", "--json"])
        assert rc == 0, err_c1
        j_c1 = json.loads(out_c1)

        # Cold (jobs=4)
        shutil.rmtree(cache_dir, ignore_errors=True)
        rc, ms_cold4, rss_c4, out_c4, err_c4 = run_measured([BIN, "aie", "check", f_v1, "--cache-dir", cache_dir, "--jobs", "4", "--json"])
        assert rc == 0, err_c4
        j_c4 = json.loads(out_c4)

        # Warm (all hit)
        rc, ms_warm, rss_w, out_w, err_w = run_measured([BIN, "aie", "check", f_v1, "--cache-dir", cache_dir, "--jobs", "4", "--json"])
        assert rc == 0, err_w
        j_w = json.loads(out_w)

        # Comment-only churn (should still be 100% hit!)
        f_cmt = os.path.join(tmp, "big_cmt.al")
        with open(f_cmt, "w") as fh:
            fh.write("// added header comment\n" + "\n".join(src_lines) + "\n")
        rc, ms_cmt, _, out_cmt, _ = run_measured([BIN, "aie", "check", f_cmt, "--cache-dir", cache_dir, "--jobs", "4", "--json"])
        assert rc == 0
        j_cmt = json.loads(out_cmt)

        # Edit ONLY worker_0 (only worker_0 + root should miss; 23 workers hit!)
        src_v2 = [l if not l.startswith("fn worker_0(") else "fn worker_0(x: int[1..100]) -> int[1..10000] { return (x * x) / 1; }" for l in src_lines]
        f_v2 = os.path.join(tmp, "big_v2.al")
        with open(f_v2, "w") as fh:
            fh.write("\n".join(src_v2) + "\n")
        rc, ms_inc, rss_inc, out_inc, _ = run_measured([BIN, "aie", "check", f_v2, "--cache-dir", cache_dir, "--jobs", "4", "--json"])
        assert rc == 0
        j_inc = json.loads(out_inc)

        # Compare against non-incremental full check on exact same file
        rc, ms_full, rss_full, _, _ = run_measured([BIN, "check", f_v1, "--allow-unproved", "--json"])
        assert rc == 0

        results["aie"] = {
            "total_items": j_c1["total_items"],
            "full_non_incremental_ms": round(ms_full, 2),
            "full_non_incremental_rss_kib": rss_full,
            "cold_jobs1_ms": round(ms_cold1, 2),
            "cold_jobs1_internal_ms": round(j_c1["elapsed_ms"], 2),
            "cold_jobs1_rss_kib": rss_c1,
            "cold_jobs4_ms": round(ms_cold4, 2),
            "cold_jobs4_internal_ms": round(j_c4["elapsed_ms"], 2),
            "cold_jobs4_rss_kib": rss_c4,
            "warm_ms": round(ms_warm, 2),
            "warm_internal_ms": round(j_w["elapsed_ms"], 2),
            "warm_hits": j_w["hits"],
            "warm_misses": j_w["misses"],
            "warm_rss_kib": rss_w,
            "comment_churn_hits": j_cmt["hits"],
            "comment_churn_misses": j_cmt["misses"],
            "edit_1_fn_ms": round(ms_inc, 2),
            "edit_1_fn_internal_ms": round(j_inc["elapsed_ms"], 2),
            "edit_1_fn_hits": j_inc["hits"],
            "edit_1_fn_misses": j_inc["misses"],
            "edit_1_fn_miss_items": j_inc["miss_items"],
            "cache_bytes": j_inc["cache_bytes"],
        }
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    # 3. Phases 2–5 CLI benchmarks
    for label, args, allow_fail in [
        ("safety proofs.al --with-ir", ["safety", "examples/proofs.al", "--with-ir", "--json"], False),
        ("caps proofs.al --allow-caps io", ["caps", "examples/proofs.al", "--allow-caps", "io", "--json"], False),
        ("mock-test seed=42", ["mock-test", "--seed", "42"], False),
        ("verify-prop 2000 trials", ["verify-prop", "--seed", "7", "--trials", "2000"], False),
        ("verify-prop demo-fail shrink", ["verify-prop", "--demo-fail", "--seed", "7", "--trials", "500"], True),
        ("model-check mutex", ["model-check", "--demo", "mutex"], False),
        ("model-check deadlock", ["model-check", "--demo", "deadlock"], True),
        ("lint examples/proofs.al", ["lint", "examples/proofs.al", "--json"], False),
        ("conc-demo 16 tasks 4 workers", ["conc-demo", "--tasks", "16", "--workers", "4"], False),
    ]:
        results["new_capabilities"][label] = bench_cmd(args, runs=5, allow_fail=allow_fail)

    # 4. Phase 6 Stage-0 self-host seed module
    results["stage0_selfhost"]["check"] = bench_cmd(["check", "selfhost/stage0_lexer_subset.al", "--json"], runs=5)
    rc, ms_run, rss_run, out_run, err_run = run_measured([BIN, "run", "selfhost/stage0_lexer_subset.al"])
    results["stage0_selfhost"]["run"] = {
        "exit_code": rc,
        "ms": round(ms_run, 2),
        "rss_kib": rss_run,
        "stdout": out_run.strip(),
        "stderr": err_run.strip(),
    }

    out_path = os.path.join(REPO, "bench", "results_blood_acquisition.json")
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    with open(out_path, "w") as fh:
        json.dump(results, fh, indent=2)
    print(json.dumps(results, indent=2))
    print(f"\nSaved to {out_path}")


if __name__ == "__main__":
    main()
