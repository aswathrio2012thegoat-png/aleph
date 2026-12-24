#!/usr/bin/env python3
"""
Aleph v0.3.0 — 30 Live Open-Source AI Models Benchmark Harness (max_tokens=3000)

Apples-to-apples verification across Aleph v0.3.0, Python 3.12, Node.js 22, and Rust 1.100:
  - Aleph: `aleph run` (exact outputs 25/5050/610/2000/2, 0 refuted), `aleph build` (app + 6x CAD), `aleph inspect` (WT=ok)
  - Python / JS / Rust: exact numeric outputs + watertight STL check (>=100 tris, B=0, NM=0)
Never stores or prints API keys. Never fabricates missing model scores.
"""
import argparse, concurrent.futures, json, os, re, subprocess, tempfile, time, urllib.request, urllib.error

ALEPH = "/home/antigravity/aleph/target/release/aleph"

OSS_MODELS_30 = [
    # Qwen (Alibaba)
    "qwen/qwen3-coder",
    "qwen/qwen3-coder-30b-a3b-instruct",
    "qwen/qwen3-coder-next",
    "qwen/qwen-2.5-coder-32b-instruct",
    "qwen/qwen4-35b-a3b",
    "qwen/qwen3.7-flash",
    "qwen/qwen3.5-9b",
    "qwen/qwen3-32b",
    "qwen/qwen3-235b-a22b-2507",
    # DeepSeek
    "deepseek/deepseek-v4.1-flash-1214",
    "deepseek/deepseek-v4-flash",
    "deepseek/deepseek-v4-pro",
    "deepseek/deepseek-v3.2",
    # Meta Llama
    "meta-llama/llama-4-maverick",
    "meta-llama/llama-4-scout",
    "meta-llama/llama-3.3-70b-instruct",
    "meta-llama/llama-3.1-8b-instruct",
    # Mistral
    "mistralai/codestral-2508",
    "mistralai/mistral-small-24b-instruct-2501",
    "mistralai/mistral-nemo",
    # Google Gemma
    "google/gemma-4-31b-it:free",
    "google/gemma-4-26b-a4b-it:free",
    "google/gemma-3-27b-it",
    # Microsoft Phi
    "microsoft/phi-4",
    # NVIDIA Nemotron
    "nvidia/nemotron-3-ultra-550b-a55b:free",
    "nvidia/nemotron-3.5-lightning:free",
    # Z.ai GLM / MiniMax / IBM Granite / Moonshot Kimi
    "z-ai/glm-5.3:free",
    "minimax/minimax-m3.1-flash",
    "ibm-granite/granite-4.2-8b",
    "moonshotai/kimi-k2.5",
]

PROMPT_3000 = """3000-TOKEN CODING BENCHMARK comparing Aleph v0.3 vs Python 3, JavaScript (Node), and Rust (std only).
Return ONLY 4 fenced code blocks with exact labels: ```aleph-suite, ```python-suite, ```js-suite, ```rust-suite. Do NOT omit code or leave stubs.

Aleph v0.3 grammar (all features native, zero external deps):
- Functions: `pub fn name(x: int[0..100], y: float { y != 0 } kg) -> float post result >= 0 { expr }` (units allowed before or after `{ pred }`: `kg`, `m`, `s`, `mps`; `decreases expr` optional; implicit tail return)
- Vars/Control: `let x = expr`, `mut s = 0`, `s += i` (`-=`, `*=`, `/=`), `for i in 1..=n { ... }` (inclusive) or `1..n` (exclusive), `while c { ... }`, `if c { a } else if d { b } else { e }`, `out expr` prints
- Short-circuit `&&`/`||`, pipe `expr | op(args)`, variadic `min`/`max`, `sin`, `cos`, `sqrt`, `abs`, `clamp`, lists `[1, 2, 3]`
- Theorems: `prove pythagorean(x: float[0..100]) { sin(x)^2 + cos(x)^2 == 1 }`
- Reactive Web App: `app "Ledger" { state balance: float[0..100000] = 1000; inv balance >= 0; action add(x: float[0..5000]) { balance = clamp(balance + x, 0, 100000) }; action spend(x: float[0..5000]) { balance = max(0, balance - x) }; ui { hero(title: "Ledger", subtitle: "Balance"); stat(label: "Balance", value: balance, unit: "$"); btn(label: "+100", on_click: add(100)); btn(label: "-50", on_click: spend(50)) } }`
- Parametric CAD: `mesh "SpurGear" { units: "mm"; bed: [256, 256]; resolution: 28; bounds: 28; strict: true; shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0() }`

Implement ONE self-contained program per language covering ALL 4 parts:
1. `safe_div(a, b)` rejecting `b == 0`, `sum_to(n)` summing `1..=n`, `fib(n)` recursively, and `kinetic_energy(m, v)` ensuring non-negative result; in `main`, print `safe_div(100, 4)` (25), `sum_to(100)` (5050), `fib(15)` (610), `kinetic_energy(10, 20)` (2000), and `min(9, 4, 2)` (2) on separate lines.
2. Prove/check Pythagorean identity (`sin(x)^2 + cos(x)^2 == 1`) (`prove` in Aleph; runtime assertions in Python/JS/Rust).
3. Reactive balance ledger (`balance = 1000`, `inv balance >= 0`, `add(x)`, `spend(x)` clamped at 0) (`app` in Aleph; class/struct + HTML renderer in Python/JS/Rust).
4. Watertight 12-tooth spur gear (`r=19mm, h=8mm, bore=4.2mm`, grounded at `z=0`) (`mesh` in Aleph; Python/JS/Rust MUST print the complete valid watertight ASCII STL to stdout, >= 100 triangles, 0 open/non-manifold edges).
"""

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

def check_stl_wt(text: str):
    tris, cur = [], []
    for line in text.splitlines():
        ls = line.strip()
        if ls.startswith("vertex "):
            p = ls.split()
            if len(p) == 4:
                try:
                    cur.append(tuple(round(float(x), 3) for x in p[1:4]))
                except ValueError:
                    continue
                if len(cur) == 3:
                    tris.append(tuple(cur)); cur = []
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

def call_chat_api(base_url, api_key, model, prompt, max_tokens):
    url = base_url.rstrip("/") + "/chat/completions"
    body = json.dumps({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tokens,
        "temperature": 0.0,
    }).encode()
    headers = {"Content-Type": "application/json", "HTTP-Referer": "https://aleph.local", "X-Title": "Aleph v0.3 Benchmark"}
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"
    last_err = None
    for attempt in range(2):
        req = urllib.request.Request(url, data=body, headers=headers, method="POST")
        t0 = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=180) as resp:
                data = json.loads(resp.read().decode())
            ms = (time.perf_counter() - t0) * 1000
            ch = data["choices"][0]
            text = ch["message"].get("content") or ""
            return text, data.get("usage", {}), ch.get("finish_reason"), ms
        except urllib.error.HTTPError as e:
            err_body = e.read().decode(errors="ignore")[:240]
            last_err = f"HTTP {e.code}: {err_body}"
            if e.code in (429, 500, 502, 503, 504) and attempt == 0:
                time.sleep(3)
                continue
            raise RuntimeError(last_err)
        except Exception as e:
            last_err = str(e)
            if attempt == 0:
                time.sleep(2)
                continue
            raise RuntimeError(last_err)
    raise RuntimeError(last_err)

def extract_blocks(text):
    out = {}
    for lang in ["aleph-suite", "python-suite", "js-suite", "rust-suite"]:
        m = re.search(rf"```{lang}\s*\n(.*?)```", text, re.S)
        if m:
            out[lang.split("-")[0]] = m.group(1).strip()
    return out

def check_nums(stdout: str):
    vals = []
    for ln in stdout.splitlines():
        s = ln.strip()
        if re.match(r"^-?\d+(\.\d+)?$", s):
            try:
                vals.append(float(s))
            except ValueError:
                pass
    target = [25.0, 5050.0, 610.0, 2000.0, 2.0]
    return len(vals) >= 5 and all(abs(vals[i] - target[i]) < 1e-6 for i in range(5)), vals[:5]

def verify_submission(lang, code, workdir):
    if lang == "aleph":
        p = os.path.join(workdir, "s.al")
        open(p, "w").write(code)
        rp = subprocess.run([ALEPH, "run", p], capture_output=True, text=True, timeout=15)
        if rp.returncode != 0:
            err = (rp.stderr or rp.stdout).strip().splitlines()
            return False, (err[0][:100] if err else "run failed"), {}
        outs = "\n".join(ln for ln in rp.stdout.splitlines() if not ln.startswith(("Verification", "VM finished")))
        nums_ok, got = check_nums(outs)
        bp = subprocess.run([ALEPH, "build", p, "-o", os.path.join(workdir, "out")], capture_output=True, text=True, timeout=20)
        ip = subprocess.run([ALEPH, "inspect", p], capture_output=True, text=True, timeout=20)
        wt_ok = "WT=ok" in ip.stdout
        has_app = "Built [app]" in bp.stdout or "Built [web]" in bp.stdout
        ok = nums_ok and bp.returncode == 0 and wt_ok and has_app
        summ = next((ln for ln in rp.stdout.splitlines() if ln.startswith("Verification")), "")
        return ok, f"nums={nums_ok}({got}) wt={wt_ok} app={has_app} | {summ}", {"nums_ok": nums_ok, "wt_ok": wt_ok, "has_app": has_app, "verify": summ}
    if lang == "python":
        p = os.path.join(workdir, "s.py")
        open(p, "w").write(code)
        try:
            cp = subprocess.run(["python3", p], capture_output=True, text=True, timeout=15)
        except subprocess.TimeoutExpired:
            return False, "timeout", {}
        if cp.returncode != 0:
            err = cp.stderr.strip().splitlines()
            return False, (err[-1][:100] if err else "runtime error"), {}
        nums_ok, got = check_nums(cp.stdout)
        wt_ok, nf, bnd, nm = check_stl_wt(cp.stdout)
        ok = nums_ok and wt_ok
        return ok, f"nums={nums_ok}({got}) stl_wt={wt_ok}(tris={nf},B={bnd},NM={nm})", {"nums_ok": nums_ok, "wt_ok": wt_ok, "tris": nf}
    if lang == "js":
        p = os.path.join(workdir, "s.js")
        open(p, "w").write(code)
        try:
            cp = subprocess.run(["node", p], capture_output=True, text=True, timeout=15)
        except subprocess.TimeoutExpired:
            return False, "timeout", {}
        if cp.returncode != 0:
            err = cp.stderr.strip().splitlines()
            return False, (err[0][:100] if err else "runtime error"), {}
        nums_ok, got = check_nums(cp.stdout)
        wt_ok, nf, bnd, nm = check_stl_wt(cp.stdout)
        ok = nums_ok and wt_ok
        return ok, f"nums={nums_ok}({got}) stl_wt={wt_ok}(tris={nf},B={bnd},NM={nm})", {"nums_ok": nums_ok, "wt_ok": wt_ok, "tris": nf}
    if lang == "rust":
        p = os.path.join(workdir, "s.rs")
        b = os.path.join(workdir, "s_rs")
        open(p, "w").write(code)
        c = subprocess.run(["rustc", "-O", p, "-o", b], capture_output=True, text=True, timeout=40)
        if c.returncode != 0:
            err = c.stderr.strip().splitlines()
            return False, (err[0][:100] if err else "compile error"), {}
        try:
            cp = subprocess.run([b], capture_output=True, text=True, timeout=15)
        except subprocess.TimeoutExpired:
            return False, "timeout", {}
        if cp.returncode != 0:
            return False, "runtime panic", {}
        nums_ok, got = check_nums(cp.stdout)
        wt_ok, nf, bnd, nm = check_stl_wt(cp.stdout)
        ok = nums_ok and wt_ok
        return ok, f"nums={nums_ok}({got}) stl_wt={wt_ok}(tris={nf},B={bnd},NM={nm})", {"nums_ok": nums_ok, "wt_ok": wt_ok, "tris": nf}
    return False, "unknown lang", {}

def run_one(model, base_url, api_key, max_tokens):
    try:
        text, usage, finish_reason, api_ms = call_chat_api(base_url, api_key, model, PROMPT_3000, max_tokens)
        blocks = extract_blocks(text)
        row = {
            "model": model,
            "api_ms": round(api_ms, 1),
            "finish_reason": finish_reason,
            "usage": usage,
            "langs": {},
        }
        with tempfile.TemporaryDirectory() as wd:
            for lang in ["aleph", "python", "js", "rust"]:
                if lang not in blocks:
                    row["langs"][lang] = {"pass": False, "loc": 0, "bytes": 0, "est_tokens": 0, "detail": f"missing block (finish={finish_reason})"}
                    continue
                code = blocks[lang]
                ok, det, meta = verify_submission(lang, code, wd)
                row["langs"][lang] = {
                    "pass": ok,
                    "loc": len(code.splitlines()),
                    "bytes": len(code.encode()),
                    "est_tokens": est_tokens(code),
                    "detail": det,
                    "meta": meta,
                }
        return row
    except Exception as e:
        return {"model": model, "error": str(e)}

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--provider", choices=["openrouter", "ollama", "openai"], default="openrouter")
    ap.add_argument("--base-url", default=None)
    ap.add_argument("--max-tokens", type=int, default=3000)
    ap.add_argument("--workers", type=int, default=6)
    ap.add_argument("--out", default="/home/antigravity/aleph/bench/oss_30_results.json")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--limit", type=int, default=len(OSS_MODELS_30))
    args = ap.parse_args()

    if args.list:
        print(f"Configured {len(OSS_MODELS_30)} live open-source models (max_tokens={args.max_tokens}):")
        for i, m in enumerate(OSS_MODELS_30, 1):
            print(f"  {i:2d}. {m}")
        return

    if args.provider == "openrouter":
        base_url = args.base_url or "https://openrouter.ai/api/v1"
        api_key = os.environ.get("OPENROUTER_API_KEY", "")
        if not api_key:
            raise SystemExit("ERROR: OPENROUTER_API_KEY not set.")
    elif args.provider == "ollama":
        base_url = args.base_url or "http://localhost:11434/v1"
        api_key = ""
    else:
        base_url = args.base_url or "https://api.openai.com/v1"
        api_key = os.environ.get("OPENAI_API_KEY", "")

    models = OSS_MODELS_30[:args.limit]
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as ex:
        futs = {ex.submit(run_one, m, base_url, api_key, args.max_tokens): m for m in models}
        for fut in concurrent.futures.as_completed(futs):
            r = fut.result()
            results.append(r)
            if "error" in r:
                print(f"[ERR ] {r['model']:48s} -> {r['error'][:80]}", flush=True)
            else:
                st = " ".join(f"{l[0].upper()}:{'OK' if r['langs'][l]['pass'] else '--'}({r['langs'][l]['est_tokens']})" for l in ["aleph", "python", "js", "rust"])
                print(f"[DONE] {r['model']:48s} {r['api_ms']:7.0f}ms fin={r['finish_reason']} | {st}", flush=True)

    # Preserve catalog order in output JSON
    order = {m: i for i, m in enumerate(models)}
    results.sort(key=lambda r: order.get(r["model"], 999))
    with open(args.out, "w") as f:
        json.dump(results, f, indent=2)

    ok_models = [r for r in results if "langs" in r]
    print(f"\n=== SUMMARY ({len(ok_models)}/{len(models)} models returned valid API responses, max_tokens={args.max_tokens}) ===")
    for lang in ["aleph", "python", "js", "rust"]:
        passes = sum(1 for r in ok_models if r["langs"][lang]["pass"])
        toks = [r["langs"][lang]["est_tokens"] for r in ok_models if r["langs"][lang]["pass"]]
        avg_t = (sum(toks) / len(toks)) if toks else 0.0
        print(f"  {lang:6s}: PASS={passes:2d}/{len(ok_models)} ({(100*passes/max(1,len(ok_models))):5.1f}%) | avg_passing_~tok={avg_t:6.1f}")
    print(f"Saved detailed JSON to {args.out}")

if __name__ == "__main__":
    main()
