#!/usr/bin/env python3
"""Reproducible ALEPH Phase 9 AI-Agent Benchmark Harness.

Compares ALEPH CLI workflows against straightforward baseline alternatives
(Python stdlib json/py_compile, naive dict check, source-only SHA-256 check, rustc, gcc)
and writes raw measurements + environment metadata to bench/results_phase9.json.
"""

import json
import os
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ALEPH = ROOT / "target" / "release" / "aleph"
OUT_JSON = ROOT / "bench" / "results_phase9.json"


def time_cmd(cmd, runs=15, stdin=None):
    times_ms = []
    rc = 0
    for _ in range(runs):
        t0 = time.perf_counter()
        p = subprocess.run(cmd, input=stdin, capture_output=True, text=True)
        times_ms.append((time.perf_counter() - t0) * 1000.0)
        rc = p.returncode
    times_ms.sort()
    p95_idx = min(len(times_ms) - 1, int(round(0.95 * (len(times_ms) - 1))))
    return {
        "runs": runs,
        "last_rc": rc,
        "median_ms": round(statistics.median(times_ms), 2),
        "p95_ms": round(times_ms[p95_idx], 2),
        "min_ms": round(times_ms[0], 2),
        "max_ms": round(times_ms[-1], 2),
    }


def bench_check_latency(tmp: Path):
    al = tmp / "sq.al"
    al.write_text("fn sq_pos(x: int[1..10]) -> int post result >= 1 { x * x }\nfn main() { out sq_pos(3) }\n")
    py = tmp / "sq.py"
    py.write_text("def sq_pos(x: int) -> int:\n    return x * x\nif __name__ == '__main__':\n    print(sq_pos(3))\n")
    rs = tmp / "sq.rs"
    rs.write_text("fn sq_pos(x: i64) -> i64 { x * x }\nfn main() { println!(\"{}\", sq_pos(3)); }\n")
    cc = tmp / "sq.c"
    cc.write_text("#include <stdio.h>\n#include <stdint.h>\nint64_t sq_pos(int64_t x){return x*x;}\nint main(void){printf(\"%lld\\n\",(long long)sq_pos(3));return 0;}\n")
    return {
        "aleph_check_json": time_cmd([str(ALEPH), "check", str(al), "--json"], runs=15),
        "aleph_check_and_effects": time_cmd([str(ALEPH), "effects", str(al), "--json", "--require-pure", "sq_pos"], runs=15),
        "python_py_compile_syntax_only": time_cmd(["python3", "-m", "py_compile", str(py)], runs=15),
        "gcc_c11_compile_only": time_cmd(["gcc", "-std=c11", "-O2", str(cc), "-o", str(tmp / "sq_c")], runs=9),
        "rustc_2021_compile_only": time_cmd(["rustc", "--edition=2021", "-O", str(rs), "-o", str(tmp / "sq_rs")], runs=5),
    }


def bench_json_repair():
    repairable = [
        ("fenced_trailing_comma", "```json\n{\"a\": 1, \"b\": [2, 3,],}\n```"),
        ("bare_keys_single_quotes", "{name: 'aleph', ok: true}"),
        ("comments_and_bare_keys", "{\n // note\n x: 10,\n y: 20,\n}"),
        ("smart_quotes", "{\u201ca\u201d: \u201chello\u201d}"),
        ("trailing_prose", '{"a": 1}\nHope this helps!'),
        ("truncated_nested", '{"a": [1, {"b": 2'),
        ("truncated_string", '{"a": "hello'),
        ("url_with_double_slash", '{"url": "https://example.com//v1",}'),
    ]
    must_reject = [
        ("duplicate_closing", '{"a": 1}}}'),
        ("invalid_undefined", "{a: undefined}"),
        ("bare_smart_quote_scalar", "\u201ca\u201d: 1"),
        ("excessive_nesting_300", "[" * 300 + "1"),
    ]
    aleph_repaired = 0
    py_repaired = 0
    repair_details = []
    for name, raw in repairable:
        p = subprocess.run([str(ALEPH), "json-repair", raw], capture_output=True, text=True)
        a_ok = p.returncode == 0
        try:
            json.loads(raw)
            b_ok = True
        except Exception:
            b_ok = False
        aleph_repaired += int(a_ok)
        py_repaired += int(b_ok)
        repair_details.append({"case": name, "aleph_ok": a_ok, "py_strict_ok": b_ok})

    aleph_rejected = 0
    py_rejected = 0
    reject_details = []
    for name, raw in must_reject:
        p = subprocess.run([str(ALEPH), "json-repair", raw], capture_output=True, text=True)
        a_rej = p.returncode != 0
        try:
            json.loads(raw)
            b_rej = False
        except Exception:
            b_rej = True
        aleph_rejected += int(a_rej)
        py_rejected += int(b_rej)
        reject_details.append({"case": name, "aleph_rejected": a_rej, "py_strict_rejected": b_rej})

    return {
        "repairable_total": len(repairable),
        "aleph_repaired": aleph_repaired,
        "python_json_loads_repaired": py_repaired,
        "must_reject_total": len(must_reject),
        "aleph_strictly_rejected": aleph_rejected,
        "python_json_loads_rejected": py_rejected,
        "repair_details": repair_details,
        "reject_details": reject_details,
    }


def bench_tool_call_validation(tmp: Path):
    src = r'''
fn main() {
  let sc = {"type": "map", "required": ["name", "score"], "additional": false, "properties": {"name": {"type": "str", "min_len": 1}, "score": {"type": "int", "min": 0, "max": 100}}}
  out is_ok(tool_call("grade", {"name": "a", "score": 50}, sc))
  out is_err(tool_call("grade", {"name": "a"}, sc))
  out is_err(tool_call("grade", {"name": "a", "score": "50"}, sc))
  out is_err(tool_call("grade", {"name": "a", "score": 50.5}, sc))
  out is_err(tool_call("grade", {"name": "a", "score": 101}, sc))
  out is_err(tool_call("grade", {"name": "a", "score": 50, "extra": 1}, sc))
  out is_err(tool_call("grade", {"name": "a", "score": 50}, {"type": "map", "required": "bad"}))
  out is_err(tool_call("bad tool!", {"name": "a", "score": 50}, sc))
}
'''
    p = tmp / "tc.al"
    p.write_text(src)
    t0 = time.perf_counter()
    r = subprocess.run([str(ALEPH), "run", str(p)], capture_output=True, text=True, check=True)
    dt_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    flags = [ln.strip() for ln in r.stdout.splitlines() if ln.strip() in ("true", "false")]
    passed = sum(1 for f in flags if f == "true")

    # Baseline: naive Python required-key check only
    def naive_ok(args, req):
        return isinstance(args, dict) and all(k in args for k in req)

    baseline_caught = sum([
        naive_ok({"name": "a", "score": 50}, ["name", "score"]),          # valid -> True
        not naive_ok({"name": "a"}, ["name", "score"]),                   # missing -> caught
        not naive_ok({"name": "a", "score": "50"}, ["name", "score"]),    # wrong type -> missed
        not naive_ok({"name": "a", "score": 50.5}, ["name", "score"]),    # float-as-int -> missed
        not naive_ok({"name": "a", "score": 101}, ["name", "score"]),     # range -> missed
        not naive_ok({"name": "a", "score": 50, "extra": 1}, ["name", "score"]),  # extra -> missed
        False,  # malformed schema not checked
        False,  # bad tool name not checked
    ])
    return {
        "total_cases": len(flags),
        "aleph_correct": passed,
        "naive_dict_check_correct": baseline_caught,
        "aleph_run_ms": dt_ms,
        "case_results": flags,
    }


def bench_hole_fill(tmp: Path):
    p = tmp / "hole.al"
    p.write_text('fn inc(x: int[0..10]) -> int post result > x {\n  return hole("body")\n}\n')
    cases = [
        ("valid_fill", "body", "x + 1", True),
        ("postcondition_refuted", "body", "x - 1", False),
        ("type_error", "body", '"oops"', False),
        ("brace_injection", "body", "x } fn evil() { return 1", False),
        ("missing_hole", "nope", "x + 1", False),
    ]
    results = []
    latencies = []
    ok_count = 0
    for name, hole, expr, expect_ok in cases:
        t0 = time.perf_counter()
        r = subprocess.run([str(ALEPH), "fill", str(p), "--hole", hole, "--expr", expr], capture_output=True, text=True)
        dt = (time.perf_counter() - t0) * 1000.0
        latencies.append(dt)
        if r.returncode != 0:
            actual_ok = False
        else:
            j = json.loads(r.stdout)
            actual_ok = bool(j.get("verification", {}).get("ok"))
        matched = actual_ok == expect_ok
        ok_count += int(matched)
        results.append({"case": name, "expect_ok": expect_ok, "actual_ok": actual_ok, "matched": matched, "ms": round(dt, 2)})
    return {
        "total": len(cases),
        "matched_expected": ok_count,
        "median_ms": round(statistics.median(latencies), 2),
        "cases": results,
    }


def bench_bundle_and_cert_tamper(tmp: Path):
    import hashlib
    src_ok = "fn leaf() { out 1 }\n"
    al_ok = tmp / "ok.al"
    al_ok.write_text(src_ok)
    bp = tmp / "ok.json"
    t0 = time.perf_counter()
    subprocess.run([str(ALEPH), "bundle", str(al_ok), "-o", str(bp)], check=True)
    emit_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    t1 = time.perf_counter()
    rv = subprocess.run([str(ALEPH), "bundle-verify", str(bp)], capture_output=True, text=True)
    verify_ms = round((time.perf_counter() - t1) * 1000.0, 2)
    raw = json.loads(bp.read_text())
    src_hash_baseline = hashlib.sha256(src_ok.encode()).hexdigest()

    def try_bundle(obj):
        tp = tmp / "tmp_b.json"
        tp.write_text(json.dumps(obj))
        return subprocess.run([str(ALEPH), "bundle-verify", str(tp)], capture_output=True, text=True).returncode != 0

    attacks = []
    # 1. Source modified
    b1 = json.loads(json.dumps(raw)); b1["source"] = "fn leaf() { out 2 }\n"
    attacks.append(("source_modified", try_bundle(b1), hashlib.sha256(b1["source"].encode()).hexdigest() != src_hash_baseline))
    # 2. Effects spoofed (io -> pure)
    b2 = json.loads(json.dumps(raw)); b2["effects"]["leaf"] = ["pure"]
    attacks.append(("effects_spoofed", try_bundle(b2), hashlib.sha256(b2["source"].encode()).hexdigest() != src_hash_baseline))
    # 3. alc1 spoofed
    b3 = json.loads(json.dumps(raw)); b3["alc1"] = b3["alc1"].replace("@ALC1", "@ALC2")
    attacks.append(("alc1_spoofed", try_bundle(b3), hashlib.sha256(b3["source"].encode()).hexdigest() != src_hash_baseline))
    # 4. ir1 spoofed
    b4 = json.loads(json.dumps(raw)); b4["ir1"] = b4["ir1"].replace('("io")', '("pure")')
    attacks.append(("ir1_spoofed", try_bundle(b4), hashlib.sha256(b4["source"].encode()).hexdigest() != src_hash_baseline))
    # 5. Refuted theorem bundle
    al_bad = tmp / "bad.al"; al_bad.write_text("prove bad(x: int) { x > x }\n")
    bp_bad = tmp / "bad.json"
    subprocess.run([str(ALEPH), "bundle", str(al_bad), "-o", str(bp_bad)], check=True)
    bad_obj = json.loads(bp_bad.read_text())
    attacks.append(("refuted_theorem_bundle", subprocess.run([str(ALEPH), "bundle-verify", str(bp_bad)], capture_output=True, text=True).returncode != 0, False))
    # 6. Top-level cert count tampered
    bad_obj2 = json.loads(json.dumps(bad_obj)); bad_obj2["certificate"]["refuted"] = 0
    attacks.append(("cert_count_tampered", try_bundle(bad_obj2), False))

    return {
        "valid_bundle_accepted": rv.returncode == 0,
        "bundle_emit_ms": emit_ms,
        "bundle_verify_ms": verify_ms,
        "attacks_total": len(attacks),
        "aleph_detected": sum(1 for _, a, _ in attacks if a),
        "source_sha256_only_detected": sum(1 for _, _, b in attacks if b),
        "attacks": [{"name": n, "aleph_detected": a, "source_sha256_only_detected": b} for n, a, b in attacks],
    }


def bench_context_budget(tmp: Path):
    items = "\n".join(f'  ctx_put(c, "k{i}", "token budget stress entry number {i} with extra padding words")' for i in range(20))
    src = f'''
fn main() {{
  let c = ctx_new(32)
{items}
  let ev = ctx_compact(c)
  out ev
  out ctx_tokens(c)
}}
'''
    p = tmp / "ctx.al"
    p.write_text(src)
    r = subprocess.run([str(ALEPH), "run", str(p)], capture_output=True, text=True, check=True)
    nums = [int(ln.strip()) for ln in r.stdout.splitlines() if ln.strip().isdigit()]
    return {
        "entries_inserted": 20,
        "max_tokens_budget": 32,
        "evicted": nums[0],
        "tokens_after_compact": nums[1],
        "within_budget": nums[1] <= 32,
    }


def main():
    size_bytes = ALEPH.stat().st_size
    with tempfile.TemporaryDirectory(prefix="aleph_p9_bench_") as td:
        tmp = Path(td)
        results = {
            "meta": {
                "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "platform": platform.platform(),
                "python": platform.python_version(),
                "binary_path": "target/release/aleph",
                "binary_bytes": size_bytes,
                "binary_mb_decimal": round(size_bytes / 1_000_000.0, 3),
                "budget_mb_decimal": 10.0,
                "budget_pct": round(100.0 * (size_bytes / 1_000_000.0) / 10.0, 1),
                "external_rust_crates": 0,
            },
            "check_latency": bench_check_latency(tmp),
            "json_repair": bench_json_repair(),
            "tool_call_validation": bench_tool_call_validation(tmp),
            "hole_fill_loop": bench_hole_fill(tmp),
            "bundle_and_cert_tamper": bench_bundle_and_cert_tamper(tmp),
            "context_memory_budget": bench_context_budget(tmp),
            "limitations": [
                "Subprocess latency includes OS process spawn; MCP stdio stays warm and avoids spawn overhead.",
                "py_compile only checks syntax (not types, units, proofs, or effects); rustc/gcc compile native binaries (different work than ALEPH check).",
                "json_repair benchmark uses 12 hand-crafted representative fixtures, not a large in-the-wild LLM output sample.",
                "No live external LLM accuracy benchmark was run (no model API key configured in this VM).",
                "tool_call validates schemas and tool names locally; actual host tool dispatch remains the caller's responsibility (executed: false).",
            ],
        }
    OUT_JSON.write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
