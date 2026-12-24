#!/usr/bin/env python3
"""
ALEPH v0.4.0 — Phase 4 Free AI Model Development Ecosystem & Feedback Loop.

Closed loop:
  spec -> OpenRouter :free model -> aleph check/prove -> aleph ir -> aleph run/inspect
       -> structured diagnostic feedback -> retry -> verified JSONL dataset.

Important:
  OpenRouter provides API inference only; it does NOT automatically modify or train
  model weights. This loop improves generation accuracy via specification grounding,
  compiler/prover/logic feedback, and collects verified examples into
  `datasets/verified_aleph.jsonl` for future evaluation, few-shot retrieval, or
  optional offline fine-tuning.

Security:
  Reads API key exclusively from the `OPENROUTER_API_KEY` environment variable.
  Never hardcode, echo, or save API keys inside the repository or dataset.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from typing import Any

ROOT = pathlib.Path(__file__).resolve().parent.parent
ALEPH_BIN = ROOT / "target" / "release" / "aleph"
DEFAULT_DATASET = ROOT / "datasets" / "verified_aleph.jsonl"

FREE_MODELS = [
    "google/gemma-4-26b-a4b-it:free",
    "google/gemma-4-31b-it:free",
    "nvidia/nemotron-3.5-lightning:free",
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
    "z-ai/glm-5.3:free",
]

ALEPH_SYSTEM_SPEC = """You are an expert ALEPH v0.4.0 programmer. Emit ONLY raw ALEPH code (no markdown fences).
Key syntax:
- Functions: `fn name(x: int[1..100]) -> int pre x > 0 post result >= x { return x }`
- Types: `int`, `float`, `bool`, `str`, units (`m`, `s`, `kg`, `rad`, `mps`, `J`, `N`, `W`, `Pa`), refinements (`int[0..100]`, `float { m >= 0 } kg`), affine `own`.
- Theorems: `prove id(x: float[-10..10]) { x * x >= 0 }`
- Control flow: `if c { ... } else { ... }`, `for i in 0..n { ... }`, `for i in 0..=n { ... }`, `while c { ... }`, `mut x = 0`, `x += 1`, `out expr`.
- Native v0.4.0 Math & Logic builtins: `is_prime(n)`, `gcd(a, b)`, `lcm(a, b)`, `mod_pow(b, e, m)`, `totient(n)`, `ncr(n, r)`, `npr(n, r)`, `catalan(n)`, `fib_exact(n)`, `normal_cdf(x, mu, sigma)`, `entropy_bits([0.5, 0.5])`, `mat_det2(a, b, c, d)`, `mandelbrot(re, im, max_iter)`, `sha256_hex(s)`, `sat_check("(a | b) & !a")`, `sqrt(x)`, `abs(x)`, `min(...)`, `max(...)`, `clamp(x, lo, hi)`.
- Sculta-Pipe CAD: `mesh "name" { solid = box(w, d, h) | align_z0() }`
- Always define `fn main() { ... }` when producing runnable output via `out`.
"""

DEFAULT_TASKS = [
    {
        "id": "prime_and_gcd",
        "kind": "run",
        "spec": "Write an ALEPH program with a verified helper `fn coprime(a: int[1..1000], b: int[1..1000]) -> bool` returning `gcd(a, b) == 1`, and `fn main()` printing `is_prime(1000000007)`, `coprime(35, 64)`, and `ncr(10, 3)`.",
    },
    {
        "id": "entropy_and_sat",
        "kind": "run",
        "spec": "Write an ALEPH program whose `fn main()` prints `entropy_bits([0.5, 0.5])`, `sat_check(\"(a -> b) & a & !b\")`, and `sha256_hex(\"abc\")`.",
    },
    {
        "id": "physics_ke_proof",
        "kind": "run",
        "spec": "Write an ALEPH program proving kinetic energy non-negativity: `fn ke(m: float { m >= 0 } kg, v: float mps) -> float J post result >= 0 { return 0.5 * m * v * v }` and `fn main()` outputting `ke(2.0kg, 10.0mps)`.",
    },
    {
        "id": "matrix_det_proof",
        "kind": "run",
        "spec": "Write an ALEPH program with `prove sq_nonneg(x: float[-100..100]) { x * x >= 0 }` and `fn main()` outputting `mat_det2(4.0, 7.0, 2.0, 6.0)` and `normal_cdf(0.0, 0.0, 1.0)`.",
    },
]


def run_aleph(args: list[str], timeout: int = 15) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [str(ALEPH_BIN), *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def verify_aleph_file(path: pathlib.Path, kind: str = "run") -> dict[str, Any]:
    chk = run_aleph(["check", str(path)])
    if chk.returncode != 0:
        return {
            "ok": False,
            "stage": "check",
            "stderr": (chk.stderr + "\n" + chk.stdout).strip(),
        }
    ir_res = run_aleph(["ir", str(path)])
    if ir_res.returncode != 0:
        return {
            "ok": False,
            "stage": "ir",
            "stderr": (ir_res.stderr + "\n" + ir_res.stdout).strip(),
        }
    if kind == "inspect":
        run_res = run_aleph(["inspect", str(path)])
    elif kind == "check_only":
        run_res = chk
    else:
        run_res = run_aleph(["run", str(path)])
    if run_res.returncode != 0:
        return {
            "ok": False,
            "stage": kind,
            "stderr": (run_res.stderr + "\n" + run_res.stdout).strip(),
        }
    return {
        "ok": True,
        "stage": "verified",
        "check_summary": chk.stdout.strip().splitlines()[-1] if chk.stdout.strip() else "",
        "ir": ir_res.stdout.strip(),
        "ir_summary": ir_res.stderr.strip(),
        "stdout": run_res.stdout.strip(),
    }


def strip_fences(text: str) -> str:
    m = re.search(r"```(?:aleph|al|rust|text)?\s*\n(.*?)```", text, re.S)
    if m:
        return m.group(1).strip()
    return text.strip()


def call_openrouter(api_key: str, model: str, messages: list[dict[str, str]], max_tokens: int) -> str:
    payload = json.dumps(
        {
            "model": model,
            "messages": messages,
            "temperature": 0.1,
            "max_tokens": max_tokens,
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        "https://openrouter.ai/api/v1/chat/completions",
        data=payload,
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
            "HTTP-Referer": "https://aleph-lang.local",
            "X-Title": "ALEPH v0.4.0 Free Ecosystem Feedback Loop",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=90) as resp:
        body = json.loads(resp.read().decode("utf-8"))
    choice = body["choices"][0]["message"]
    return (choice.get("content") or "").strip()


def append_jsonl(path: pathlib.Path, record: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as f:
        f.write(json.dumps(record, ensure_ascii=False) + "\n")


def seed_local(dataset: pathlib.Path) -> int:
    """Populate verified dataset deterministically from real ALEPH examples."""
    if not ALEPH_BIN.exists():
        print(f"error: build release binary first ({ALEPH_BIN})", file=sys.stderr)
        return 1
    examples = [
        ("proofs", "examples/proofs.al", "run", "Verified formal proofs (polynomial identity, AM-GM radical SOS, unit physics, recursion totality)"),
        ("bloated", "examples/bloated.al", "check_only", "Redundant code suitable for semantic necessity pruning (`aleph distill`)"),
        ("app", "examples/app.al", "check_only", "Verified reactive banking web app with invariant conservation"),
        ("game", "examples/game.al", "check_only", "Verified 2D arcade game with bounded player & collision logic"),
        ("model3d", "examples/model3d.al", "inspect", "Parametric 3D SDF/CSG model with watertight inspection"),
        ("video", "examples/video.al", "check_only", "Procedural animation & synthesized audio timeline"),
        ("sculta_gridfinity", "examples/sculta_gridfinity.al", "inspect", "Sculta-Pipe parametric Gridfinity bin CAD with strict manifold & bed fit"),
        ("sculta_gear", "examples/sculta_gear.al", "inspect", "Sculta-Pipe parametric involute gear (genus 1 torus topology)"),
    ]
    dataset.parent.mkdir(parents=True, exist_ok=True)
    # Overwrite cleanly when re-seeding local examples so entries don't duplicate.
    records: list[dict[str, Any]] = []
    for spec_id, rel_path, kind, desc in examples:
        p = ROOT / rel_path
        if not p.exists():
            continue
        res = verify_aleph_file(p, kind)
        if not res["ok"]:
            print(f"warning: seed '{spec_id}' failed at {res['stage']}: {res['stderr']}", file=sys.stderr)
            continue
        records.append(
            {
                "timestamp": dt.datetime.now(dt.timezone.utc).isoformat(),
                "source": "seed_verified",
                "model": "human_author_reference",
                "spec_id": spec_id,
                "spec": desc,
                "code": p.read_text(encoding="utf-8"),
                "ir": res["ir"],
                "check_summary": res["check_summary"],
                "ir_summary": res["ir_summary"],
                "stdout": res["stdout"],
                "attempts": 1,
                "verified": True,
            }
        )
    with dataset.open("w", encoding="utf-8") as f:
        for r in records:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    print(f"Seeded {len(records)} verified records into {dataset}")
    return 0


def run_live(args: argparse.Namespace) -> int:
    api_key = os.environ.get("OPENROUTER_API_KEY", "").strip()
    if not api_key:
        print("error: OPENROUTER_API_KEY environment variable is not set.", file=sys.stderr)
        print("       Supply it via environment or use `--seed-local` for offline dataset seeding.", file=sys.stderr)
        return 2
    if not ALEPH_BIN.exists():
        print(f"error: build release binary first ({ALEPH_BIN})", file=sys.stderr)
        return 1

    models = args.models.split(",") if args.models else FREE_MODELS
    verified = 0
    attempted = 0
    with tempfile.TemporaryDirectory() as td:
        tmp_path = pathlib.Path(td) / "candidate.al"
        for model in models:
            model = model.strip()
            for task in DEFAULT_TASKS:
                attempted += 1
                messages = [
                    {"role": "system", "content": ALEPH_SYSTEM_SPEC},
                    {"role": "user", "content": task["spec"]},
                ]
                ok = False
                for attempt in range(1, args.max_attempts + 1):
                    try:
                        raw = call_openrouter(api_key, model, messages, args.max_tokens)
                    except urllib.error.HTTPError as e:
                        print(f"[{model} | {task['id']}] HTTP {e.code} on attempt {attempt}")
                        break
                    except Exception as e:
                        print(f"[{model} | {task['id']}] error on attempt {attempt}: {e}")
                        break
                    code = strip_fences(raw)
                    tmp_path.write_text(code, encoding="utf-8")
                    res = verify_aleph_file(tmp_path, task["kind"])
                    if res["ok"]:
                        append_jsonl(
                            args.dataset,
                            {
                                "timestamp": dt.datetime.now(dt.timezone.utc).isoformat(),
                                "source": "openrouter_free_loop",
                                "model": model,
                                "spec_id": task["id"],
                                "spec": task["spec"],
                                "code": code,
                                "ir": res["ir"],
                                "check_summary": res["check_summary"],
                                "ir_summary": res["ir_summary"],
                                "stdout": res["stdout"],
                                "attempts": attempt,
                                "verified": True,
                            },
                        )
                        print(f"[PASS] {model} | {task['id']} (attempt {attempt})")
                        verified += 1
                        ok = True
                        break
                    messages.append({"role": "assistant", "content": code})
                    messages.append(
                        {
                            "role": "user",
                            "content": (
                                f"ALEPH rejected the code at stage `{res['stage']}` with diagnostics:\n"
                                f"{res['stderr']}\n"
                                "Fix the error and emit ONLY the corrected raw ALEPH program."
                            ),
                        }
                    )
                if not ok:
                    print(f"[FAIL] {model} | {task['id']}")
    print(f"Feedback loop complete: {verified}/{attempted} verified -> {args.dataset}")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="ALEPH v0.4.0 Free AI Model Feedback Loop")
    ap.add_argument("--seed-local", action="store_true", help="Seed verified JSONL from local reference examples")
    ap.add_argument("--models", type=str, default="", help="Comma-separated OpenRouter model IDs (defaults to :free list)")
    ap.add_argument("--max-attempts", type=int, default=3, help="Max generate->compile->repair attempts per task")
    ap.add_argument("--max-tokens", type=int, default=1500, help="Max completion tokens per call")
    ap.add_argument("--dataset", type=pathlib.Path, default=DEFAULT_DATASET, help="Output JSONL dataset path")
    args = ap.parse_args()
    if args.seed_local:
        return seed_local(args.dataset)
    return run_live(args)


if __name__ == "__main__":
    raise SystemExit(main())
