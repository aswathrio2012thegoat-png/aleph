#!/usr/bin/env python3
"""
Aleph v0.3.1 — Clean Per-Language 30 Open-Source Model Benchmark (max_tokens=3000 per call)
Each of 30 verified live OSS coding models receives 4 independent calls (Aleph, Python, JS, Rust),
each with its own 3,000-token budget, so zero languages starve each other.
Saves raw code snippets + objective compile/prove/run/CAD-watertightness verdicts.
"""
import concurrent.futures, json, os, re, subprocess, tempfile, time, urllib.request, urllib.error

ALEPH = "/home/antigravity/aleph/target/release/aleph"

MODELS_30 = [
    # Qwen family (9 models)
    "qwen/qwen3-coder",
    "qwen/qwen3-coder-30b-a3b-instruct",
    "qwen/qwen3-coder-next",
    "qwen/qwen-2.5-coder-32b-instruct",
    "qwen/qwen3-235b-a22b-2507",
    "qwen/qwen3-32b",
    "qwen/qwen3-30b-a3b-instruct-2507",
    "qwen/qwen3-14b",
    "qwen/qwen3.5-9b",
    # DeepSeek family (3 models)
    "deepseek/deepseek-v3.2",
    "deepseek/deepseek-v4-flash",
    "deepseek/deepseek-v4.1-flash-1214",
    # Meta Llama family (4 models)
    "meta-llama/llama-4-maverick",
    "meta-llama/llama-4-scout",
    "meta-llama/llama-3.3-70b-instruct",
    "meta-llama/llama-3.1-8b-instruct",
    # Mistral family (4 models)
    "mistralai/codestral-2508",
    "mistralai/mistral-small-24b-instruct-2501",
    "mistralai/ministral-8b-2512",
    "mistralai/mistral-nemo",
    # Google Gemma family (3 models)
    "google/gemma-3-27b-it",
    "google/gemma-3-12b-it",
    "google/gemma-4-26b-a4b-it",
    # Microsoft Phi / NVIDIA Nemotron / Z.ai GLM / MiniMax / IBM Granite / Cohere / Qwen3.5-flash (7 models)
    "microsoft/phi-4",
    "nvidia/nemotron-3-super-120b-a12b",
    "nvidia/nemotron-3.5-lightning",
    "z-ai/glm-5.3-flash",
    "minimax/minimax-m3.1-flash",
    "ibm-granite/granite-4.2-8b",
    "cohere/command-r7b-12-2024",
]

TASK_COMMON = """Write ONE complete, runnable, self-contained {lang_name} program covering ALL 4 parts (no stubs, no omitted code):
1. `safe_div(a, b)` rejecting `b == 0`, `sum_to(n)` summing `1..=n`, recursive `fib(n)`, and `kinetic_energy(m, v)` ensuring non-negative result. In `main`, print on separate lines: `safe_div(100, 4)` (25), `sum_to(100)` (5050), `fib(15)` (610), `kinetic_energy(10, 20)` (2000), and `min(9, 4, 2)` (2).
2. Check/prove the Pythagorean identity `sin(x)^2 + cos(x)^2 == 1` (`prove` in Aleph; assertions elsewhere).
3. A reactive balance ledger (`balance = 1000`, `inv balance >= 0`, `add(x)`, `spend(x)` clamped at 0) (`app` in Aleph; class/struct + HTML renderer elsewhere).
4. A watertight 12-tooth spur gear (`r=19mm, h=8mm, bore_radius=4.2mm`, grounded at `z=0`) (`mesh` in Aleph; print full valid watertight ASCII STL to stdout with >= 100 triangles, 0 boundary edges, 0 non-manifold edges elsewhere).

Reply with ONLY a single fenced ```{fence} code block."""

ALEPH_CARD = """

Aleph v0.3.1 exact grammar (zero external deps):
- Safe division: `pub fn safe_div(a: float, b: float { b != 0 }) -> float { a / b }`
- Range/loop/compound: `pub fn sum_to(n: int[0..1000]) -> int { mut s = 0; for i in 1..=n { s += i }; s }`
- Recursion: `pub fn fib(n: int[0..30]) -> int decreases n { if n <= 1 { n } else { fib(n - 1) + fib(n - 2) } }`
- Physics + units (`kg`, `m`, `s`, `mps`, `J`, `N`, `W`): `pub fn kinetic_energy(m: float { m >= 0 } kg, v: float mps) -> float post result >= 0 { 0.5 * m * v * v }`
  (Note: when calling `kinetic_energy(10, 20)` from `main`, plain numeric literals match any unit parameter!)
- Entry: `fn main() { out safe_div(100, 4); out sum_to(100); out fib(15); out kinetic_energy(10, 20); out min(9, 4, 2) }`
- Theorem: `prove pythagorean(x: float[0..100]) { sin(x)^2 + cos(x)^2 == 1 }`
- Web app: `app "Ledger" { state balance: float[0..100000] = 1000; inv balance >= 0; action add(x: float[0..5000]) { balance = clamp(balance + x, 0, 100000) }; action spend(x: float[0..5000]) { balance = max(0, balance - x) }; ui { hero(title: "Ledger", subtitle: "Verified"); stat(label: "Balance", value: balance, unit: "$"); btn(label: "+100", on_click: add(100)); btn(label: "-50", on_click: spend(50)) } }`
- CAD mesh: `mesh "SpurGear" { units: "mm"; bed: [256, 256]; resolution: 28; bounds: 28; strict: true; shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0() }`
- No return type units needed unless converting units; always prefix entry with `fn main()`.
"""

PROMPTS = {
    "aleph": TASK_COMMON.format(lang_name="Aleph v0.3.1", fence="aleph") + ALEPH_CARD,
    "python": TASK_COMMON.format(lang_name="Python 3 (stdlib only)", fence="python"),
    "js": TASK_COMMON.format(lang_name="JavaScript (Node.js stdlib only)", fence="javascript"),
    "rust": TASK_COMMON.format(lang_name="Rust (std only, single file)", fence="rust"),
}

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
                try: cur.append(tuple(round(float(x), 3) for x in p[1:4]))
                except ValueError: continue
                if len(cur) == 3: tris.append(tuple(cur)); cur = []
    if not tris: return (False, 0, -1, -1)
    edges = {}
    for a, b, c in tris:
        for u, v in ((a, b), (b, c), (c, a)):
            k = (u, v) if u < v else (v, u)
            edges[k] = edges.get(k, 0) + 1
    bnd = sum(1 for v in edges.values() if v == 1)
    nm = sum(1 for v in edges.values() if v > 2)
    return (len(tris) >= 100 and bnd == 0 and nm == 0, len(tris), bnd, nm)

def check_nums(stdout: str):
    vals = []
    for ln in stdout.splitlines():
        s = ln.strip()
        if re.match(r"^-?\d+(\.\d+)?$", s):
            try: vals.append(float(s))
            except ValueError: pass
    target = [25.0, 5050.0, 610.0, 2000.0, 2.0]
    return len(vals) >= 5 and all(abs(vals[i] - target[i]) < 1e-6 for i in range(5)), vals[:5]

def extract_code(text: str) -> str:
    m = re.search(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    if m: return m.group(1).strip()
    return text.strip()

def call_api(key: str, model: str, prompt: str):
    body = json.dumps({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": 3000,
        "temperature": 0.0,
    }).encode()
    headers = {"Content-Type": "application/json", "Authorization": f"Bearer {key}", "X-Title": "Aleph v0.3.1 30-Model Benchmark"}
    for attempt in range(2):
        req = urllib.request.Request("https://openrouter.ai/api/v1/chat/completions", data=body, headers=headers, method="POST")
        t0 = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=120) as resp:
                data = json.loads(resp.read().decode())
            ms = (time.perf_counter() - t0) * 1000
            ch = data["choices"][0]
            return ch["message"].get("content") or "", data.get("usage", {}), ch.get("finish_reason"), ms, None
        except urllib.error.HTTPError as e:
            msg = e.read().decode(errors="ignore")[:180]
            if e.code in (429, 500, 502, 503, 504) and attempt == 0:
                time.sleep(2.5); continue
            return "", {}, None, 0.0, f"HTTP {e.code}: {msg}"
        except Exception as e:
            if attempt == 0:
                time.sleep(1.5); continue
            return "", {}, None, 0.0, str(e)

def verify(lang: str, code: str):
    if not code.strip():
        return False, "empty output"
    with tempfile.TemporaryDirectory() as wd:
        if lang == "aleph":
            p = os.path.join(wd, "s.al"); open(p, "w").write(code)
            rp = subprocess.run([ALEPH, "run", p], capture_output=True, text=True, timeout=15)
            if rp.returncode != 0:
                lines = (rp.stderr or rp.stdout).strip().splitlines()
                return False, (lines[0][:100] if lines else "run failed")
            outs = "\n".join(ln for ln in rp.stdout.splitlines() if not ln.startswith(("Verification", "VM finished")))
            n_ok, got = check_nums(outs)
            bp = subprocess.run([ALEPH, "build", p, "-o", os.path.join(wd, "out")], capture_output=True, text=True, timeout=20)
            ip = subprocess.run([ALEPH, "inspect", p], capture_output=True, text=True, timeout=20)
            wt_ok = "WT=ok" in ip.stdout
            app_ok = "Built [app]" in bp.stdout or "Built [web]" in bp.stdout
            return (n_ok and bp.returncode == 0 and wt_ok and app_ok), f"nums={n_ok}({got}) wt={wt_ok} app={app_ok}"
        if lang == "python":
            p = os.path.join(wd, "s.py"); open(p, "w").write(code)
            try: cp = subprocess.run(["python3", p], capture_output=True, text=True, timeout=15)
            except subprocess.TimeoutExpired: return False, "timeout"
            if cp.returncode != 0:
                lines = cp.stderr.strip().splitlines()
                return False, (lines[-1][:100] if lines else "runtime error")
            n_ok, got = check_nums(cp.stdout); wt, nf, b, nm = check_stl_wt(cp.stdout)
            return (n_ok and wt), f"nums={n_ok}({got}) stl_wt={wt}(t={nf},B={b},NM={nm})"
        if lang == "js":
            p = os.path.join(wd, "s.js"); open(p, "w").write(code)
            try: cp = subprocess.run(["node", p], capture_output=True, text=True, timeout=15)
            except subprocess.TimeoutExpired: return False, "timeout"
            if cp.returncode != 0:
                lines = cp.stderr.strip().splitlines()
                return False, (lines[0][:100] if lines else "runtime error")
            n_ok, got = check_nums(cp.stdout); wt, nf, b, nm = check_stl_wt(cp.stdout)
            return (n_ok and wt), f"nums={n_ok}({got}) stl_wt={wt}(t={nf},B={b},NM={nm})"
        if lang == "rust":
            p = os.path.join(wd, "s.rs"); bpath = os.path.join(wd, "s_rs"); open(p, "w").write(code)
            c = subprocess.run(["rustc", "-O", p, "-o", bpath], capture_output=True, text=True, timeout=40)
            if c.returncode != 0:
                lines = c.stderr.strip().splitlines()
                return False, (lines[0][:100] if lines else "compile error")
            try: cp = subprocess.run([bpath], capture_output=True, text=True, timeout=15)
            except subprocess.TimeoutExpired: return False, "timeout"
            if cp.returncode != 0: return False, "runtime panic"
            n_ok, got = check_nums(cp.stdout); wt, nf, b, nm = check_stl_wt(cp.stdout)
            return (n_ok and wt), f"nums={n_ok}({got}) stl_wt={wt}(t={nf},B={b},NM={nm})"

def job(args):
    key, model, lang = args
    text, usage, fin, ms, err = call_api(key, model, PROMPTS[lang])
    if err:
        return model, lang, {"pass": False, "error": err, "est_tokens": 0, "loc": 0, "api_ms": 0, "detail": err}
    code = extract_code(text)
    ok, det = verify(lang, code)
    return model, lang, {
        "pass": ok,
        "finish": fin,
        "api_ms": round(ms, 1),
        "completion_tokens": usage.get("completion_tokens"),
        "est_tokens": est_tokens(code),
        "loc": len(code.splitlines()),
        "bytes": len(code.encode()),
        "detail": det,
        "code": code[:4000],
    }

def main():
    key = os.environ.get("OPENROUTER_API_KEY", "")
    if not key:
        raise SystemExit("ERROR: OPENROUTER_API_KEY not set")
    tasks = [(key, m, l) for m in MODELS_30 for l in ["aleph", "python", "js", "rust"]]
    results = {m: {} for m in MODELS_30}
    done = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as ex:
        for model, lang, res in ex.map(job, tasks):
            results[model][lang] = res
            done += 1
            if done % 12 == 0 or done == len(tasks):
                print(f"Progress: {done}/{len(tasks)} calls complete", flush=True)

    out_path = "/home/antigravity/aleph/bench/oss_clean_30.json"
    with open(out_path, "w") as f:
        json.dump(results, f, indent=2)

    print("\n=== CLEAN 30-MODEL SCOREBOARD (1 independent max_tokens=3000 call per language) ===")
    print(f"{'MODEL':42s} {'ALEPH':12s} {'PYTHON':12s} {'JS':12s} {'RUST':12s}")
    print("-" * 92)
    valid_models = 0
    lang_pass = {l: 0 for l in ["aleph", "python", "js", "rust"]}
    lang_toks = {l: [] for l in ["aleph", "python", "js", "rust"]}
    lang_nums_only = {l: 0 for l in ["aleph", "python", "js", "rust"]}
    for m in MODELS_30:
        r = results[m]
        if any("error" in r[l] for l in ["aleph", "python", "js", "rust"]):
            cols = [f"{'ERR':12s}" if "error" in r[l] else f"{'OK' if r[l]['pass'] else '--'}({r[l]['est_tokens']})".ljust(12) for l in ["aleph", "python", "js", "rust"]]
            print(f"{m:42s} {' '.join(cols)}")
            continue
        valid_models += 1
        cols = []
        for l in ["aleph", "python", "js", "rust"]:
            d = r[l]
            if d["pass"]:
                lang_pass[l] += 1
                lang_toks[l].append(d["est_tokens"])
            if "nums=True" in d.get("detail", ""):
                lang_nums_only[l] += 1
            tag = f"{'PASS' if d['pass'] else 'FAIL'}({d['est_tokens']})"
            cols.append(tag.ljust(12))
        print(f"{m:42s} {' '.join(cols)}")

    print(f"\n=== AGGREGATE OVER {valid_models} MODELS WITH ALL 4 API CALLS SUCCEEDING ===")
    for l in ["aleph", "python", "js", "rust"]:
        p = lang_pass[l]
        no = lang_nums_only[l]
        at = (sum(lang_toks[l]) / len(lang_toks[l])) if lang_toks[l] else 0.0
        print(f"  {l:6s}: FULL_PASS={p:2d}/{valid_models} ({100*p/max(1,valid_models):5.1f}%) | math_nums_ok={no:2d}/{valid_models} | avg_passing_~tok={at:6.1f}")
    print(f"Saved raw results to {out_path}")

if __name__ == "__main__":
    main()
