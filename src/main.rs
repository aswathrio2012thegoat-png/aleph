#![allow(dead_code)]
mod aes;
mod agent;
mod agent_primitives;
mod ai_runtime;
mod aie;
mod asme;
mod ast;
mod avf;
mod codegen;
mod domains;
mod dx;
mod effects;
mod expr_ops;
mod gates;
mod ir;
mod json;
mod lexer;
mod logic;
mod math;
mod mcp;
mod modules;
mod parser;
mod printer;
mod prover;
mod prover_ext;
mod prune;
mod repl_lsp;
mod span;
mod stdlib;
mod sym;
mod trust;
mod types;
mod units;
mod vm;
mod vm_stdlib;
mod vm_value;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_engine;
#[cfg(test)]
mod tests_adversarial;
#[cfg(test)]
mod tests_v07;
#[cfg(test)]
mod tests_v08;
#[cfg(test)]
mod tests_phase9;
#[cfg(test)]
mod tests_cycle1;
#[cfg(test)]
mod tests_blood;
#[cfg(test)]
mod tests_v1;

use ast::{DomainKind, Item};
use printer::{estimate_tokens, format_program, pack_ai, unpack_ai};
use prover::ProofStatus;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;

fn out_str(s: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    if let Err(e) = lock.write_all(s.as_bytes()).and_then(|_| lock.flush()) {
        if e.kind() == io::ErrorKind::BrokenPipe {
            process::exit(0);
        }
    }
}

fn out_line(s: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    if let Err(e) = lock.write_all(s.as_bytes()).and_then(|_| lock.write_all(b"\n")).and_then(|_| lock.flush()) {
        if e.kind() == io::ErrorKind::BrokenPipe {
            process::exit(0);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(0);
    }

    let allow_unproved = args.iter().any(|a| a == "--allow-unproved");
    let json_mode = args.iter().any(|a| a == "--json");
    let cmd = args[1].as_str();
    let res = match cmd {
        "info" | "version" | "--version" | "-v" => cmd_info(),
        "audit" => cmd_audit(),
        "spec" | "grammar" => {
            out_str(effects::GRAMMAR_CARD_V08);
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        "mcp" => cmd_mcp(&args[2..]),
        "repl" => repl_lsp::run_repl(),
        "lsp" => repl_lsp::run_lsp_stdio(),
        "fill" => require_file(&args, 2).and_then(|f| {
            let hole = find_opt(&args, "--hole").ok_or("missing --hole <name>")?;
            let expr = find_opt(&args, "--expr").ok_or("missing --expr <expr>")?;
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let out = ai_runtime::fill_hole_in_source(&src, &hole, &expr)?;
            out_line(&out.stringify());
            Ok(())
        }),
        "json-repair" => args.get(2).ok_or_else(|| "missing raw JSON string or file path".to_string()).and_then(|arg| {
            let raw = if Path::new(arg).is_file() {
                fs::read_to_string(arg).map_err(|e| format!("failed to read '{}': {}", arg, e))?
            } else {
                arg.clone()
            };
            let v = ai_runtime::json_repair(&raw)?;
            out_line(&v.stringify());
            Ok(())
        }),
        "ir-query" => require_file(&args, 2).and_then(|f| {
            let op = args.get(3).ok_or("missing ir-query op (pure_fns, with_effect, deps, fold, match_arms)")?;
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let out = ai_runtime::ir_query(&src, op, args.get(4).map(String::as_str))?;
            out_line(&out.stringify());
            Ok(())
        }),
        "bundle" => require_file(&args, 2).and_then(|f| {
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let b = ai_runtime::emit_portable_bundle(&src)?.stringify();
            if let Some(op) = find_opt(&args, "-o") {
                write_file_ensuring_parent(&op, b.as_bytes())?;
            } else {
                out_line(&b);
            }
            Ok(())
        }),
        "bundle-verify" => require_file(&args, 2).and_then(|f| {
            let raw = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            out_line(&ai_runtime::verify_portable_bundle(&raw)?);
            Ok(())
        }),
        "effects" => require_file(&args, 2).and_then(|f| {
            let pure_req = find_opt(&args, "--require-pure")
                .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>())
                .unwrap_or_default();
            cmd_effects(&f, json_mode, &pure_req)
        }),
        "check" => require_file(&args, 2).and_then(|f| cmd_check(&f, false, allow_unproved, json_mode)),
        "prove" => require_file(&args, 2).and_then(|f| cmd_check(&f, true, allow_unproved, json_mode)),
        "emit" => cmd_emit(&args[2..]),
        "infer" => require_file(&args, 2).and_then(|f| cmd_infer(&f, json_mode)),
        "cert" => require_file(&args, 2).and_then(|f| cmd_cert(&f, find_opt(&args, "-o").as_deref())),
        "cert-verify" => require_file(&args, 2).and_then(|cf| cmd_cert_verify(&cf, args.get(3).map(|s| s.as_str()))),
        "cert-v2" => require_file(&args, 2).and_then(|f| cmd_cert_v2(&f, find_opt(&args, "-o").as_deref(), allow_unproved)),
        "cert-v2-verify" => require_file(&args, 2).and_then(|cf| {
            let src_opt = args.get(3).filter(|s| !s.starts_with('-')).map(String::as_str);
            cmd_cert_v2_verify(&cf, src_opt, allow_unproved)
        }),
        "gate" => require_file(&args, 2).and_then(|f| cmd_gate(&f, &args, allow_unproved)),
        "workspace-check" => require_file(&args, 2).and_then(|f| {
            let res = dx::verify_workspace_manifest(Path::new(&f))?;
            out_line(&res.stringify());
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) { Ok(()) } else { Err("workspace check failed".into()) }
        }),
        "lint-safety" => require_file(&args, 2).and_then(|f| {
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let res = dx::lint_program_json_with_safety(&src)?;
            out_line(&res.stringify());
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) { Ok(()) } else { Err("lint-safety check failed".into()) }
        }),
        "refine" => require_file(&args, 2).and_then(|f| cmd_refine(&f)),
        "fuzz" => cmd_fuzz(&args[2..]),
        "search" => args.get(2).ok_or_else(|| "missing search query".to_string()).and_then(|q| cmd_search(q)),
        "compat" => require_file(&args, 2).and_then(|f| cmd_compat(&f, find_opt(&args, "-o").as_deref())),
        "corpus" => cmd_corpus(&args[2..]),
        "stdlib" => cmd_stdlib(&args[2..]),
        "ir" => require_file(&args, 2).and_then(|f| cmd_ir(&f, find_opt(&args, "-o").as_deref())),
        "math" => cmd_math(&args[2..]),
        "logic" => cmd_logic(&args[2..]),
        "inspect" => require_file(&args, 2).and_then(|f| cmd_inspect(&f)),
        "run" => require_file(&args, 2).and_then(|f| cmd_run(&f)),
        "distill" | "prune" => {
            let file = require_file(&args, 2);
            let out = find_opt(&args, "-o");
            file.and_then(|f| cmd_distill(&f, out.as_deref()))
        }
        "build" => {
            let file = require_file(&args, 2);
            let out = find_opt(&args, "-o");
            file.and_then(|f| cmd_build(&f, out.as_deref()))
        }
        "pack" => {
            let file = require_file(&args, 2);
            let out = find_opt(&args, "-o");
            file.and_then(|f| cmd_pack(&f, out.as_deref()))
        }
        "unpack" => {
            let file = require_file(&args, 2);
            let out = find_opt(&args, "-o");
            file.and_then(|f| cmd_unpack(&f, out.as_deref()))
        }
        "aie" => cmd_aie(&args[2..], json_mode),
        "safety" => require_file(&args, 2).and_then(|f| {
            let (_src, prog) = read_parse(&f)?;
            let with_ir = args.iter().any(|a| a == "--with-ir");
            if with_ir {
                let rep = asme::verify_with_ir(&prog);
                out_line(&rep.to_json().stringify());
                if !rep.ok() { return Err("ASME safety check failed".into()); }
                Ok(())
            } else {
                let rep = asme::analyze_program(&prog);
                if json_mode {
                    out_line(&rep.to_json().stringify());
                } else {
                    for d in &rep.diagnostics { out_line(&d.to_string()); }
                    out_line(&format!("ASME safety: {} ({} error(s))", if rep.has_errors() { "FAILED" } else { "OK" }, rep.diagnostics.len()));
                }
                if rep.has_errors() { Err("ASME safety check failed".into()) } else { Ok(()) }
            }
        }),
        "caps" => require_file(&args, 2).and_then(|f| {
            let (_src, prog) = read_parse(&f)?;
            let allow = find_opt(&args, "--allow-caps").map(|s| {
                s.split(',').filter_map(aes::Cap::parse).collect::<std::collections::BTreeSet<_>>()
            });
            let prov = find_opt(&args, "--provide").map(|s| {
                s.split(',').filter_map(aes::Cap::parse).collect::<std::collections::BTreeSet<_>>()
            });
            let rep = aes::analyze_capabilities(&prog, allow.as_ref(), prov.as_ref());
            out_line(&rep.to_json().stringify());
            if rep.has_errors() { Err("AES capability check failed".into()) } else { Ok(()) }
        }),
        "mock-test" => {
            let seed = find_opt(&args, "--seed").and_then(|s| s.parse::<u64>().ok()).unwrap_or(42);
            out_line(&aes::TestServiceEnv::run_self_test(seed).stringify());
            Ok(())
        }
        "verify-prop" => {
            let seed = find_opt(&args, "--seed").and_then(|s| s.parse::<u64>().ok()).unwrap_or(7);
            let trials = find_opt(&args, "--trials").and_then(|s| s.parse::<usize>().ok()).unwrap_or(200);
            let replay = find_opt(&args, "--replay");
            let demo_fail = args.iter().any(|a| a == "--demo-fail");
            let res = if demo_fail {
                avf::check_property_i64("bounded_1000", seed, trials, 0, 100_000, replay.as_deref(), |x| x <= 1000)
            } else {
                avf::check_property_i64("abs_nonneg", seed, trials, -1_000_000, 1_000_000, replay.as_deref(), |x| x.saturating_abs() >= 0)
            };
            out_line(&res.to_json().stringify());
            if res.verdict == avf::Verdict::Violated { Err("property violated".into()) } else { Ok(()) }
        }
        "model-check" => {
            let kind = find_opt(&args, "--demo").unwrap_or_else(|| "mutex".into());
            let max_states = find_opt(&args, "--max-states").and_then(|s| s.parse::<usize>().ok()).unwrap_or(4096);
            let rep = avf::run_demo_model(&kind, max_states);
            out_line(&rep.to_json().stringify());
            if rep.verdict == avf::Verdict::Violated { Err("model check violated".into()) } else { Ok(()) }
        }
        "fmt-check" => require_file(&args, 2).and_then(|f| {
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let (clean, _) = dx::format_check(&src)?;
            if json_mode {
                out_line(&json::Json::obj(vec![("file", json::Json::s(&f)), ("formatted", json::Json::Bool(clean))]).stringify());
            } else {
                out_line(if clean { "OK (formatted)" } else { "NEEDS_FORMAT" });
            }
            if clean { Ok(()) } else { Err("file is not canonically formatted".into()) }
        }),
        "lint" => require_file(&args, 2).and_then(|f| {
            let (_src, prog) = read_parse(&f)?;
            let diags = dx::lint_program(&prog);
            let strict = args.iter().any(|a| a == "--strict");
            if json_mode {
                out_line(&dx::lint_to_json(&diags).stringify());
            } else {
                for d in &diags { out_line(&d.to_string()); }
                out_line(&format!("lint: {} warning(s)", diags.len()));
            }
            if strict && !diags.is_empty() { Err("lint failed under --strict".into()) } else { Ok(()) }
        }),
        "derive" => require_file(&args, 2).and_then(|f| {
            let src = fs::read_to_string(&f).map_err(|e| format!("failed to read '{}': {}", f, e))?;
            let ty = find_opt(&args, "--type").ok_or("missing --type <StructName>")?;
            let tr_raw = find_opt(&args, "--traits").unwrap_or_else(|| "Eq,Clone,Default,Show".into());
            let traits: Vec<&str> = tr_raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            let gen = dx::expand_derives(&src, &ty, &traits)?;
            if json_mode {
                out_line(&json::Json::obj(vec![("type", json::Json::s(&ty)), ("generated", json::Json::s(&gen))]).stringify());
            } else {
                out_str(&gen);
            }
            Ok(())
        }),
        "pkg-check" => require_file(&args, 2).and_then(|f| {
            let res = dx::verify_package_manifest(Path::new(&f))?;
            out_line(&res.stringify());
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) { Ok(()) } else { Err("package check failed".into()) }
        }),
        "conc-demo" => {
            let tasks = find_opt(&args, "--tasks").and_then(|s| s.parse::<usize>().ok()).unwrap_or(16);
            let workers = find_opt(&args, "--workers").and_then(|s| s.parse::<usize>().ok()).unwrap_or(4);
            out_line(&dx::run_concurrency_demo(tasks, workers).stringify());
            Ok(())
        }
        "fmt" => require_file(&args, 2).and_then(|f| cmd_fmt(&f)),
        other => Err(format!("unknown command '{}'. Run `aleph help`.", other)),
    };

    if let Err(e) = res {
        let _ = writeln!(io::stderr(), "error: {}", e);
        process::exit(1);
    }
}

fn cmd_effects(path: &str, json_mode: bool, require_pure: &[String]) -> Result<(), String> {
    let (_src, prog) = read_parse(path)?;
    let map = effects::infer_effects(&prog);
    let diags = effects::check_require_pure(&prog, require_pure);
    if json_mode {
        let dj: Vec<json::Json> = diags
            .iter()
            .map(|d| json::Json::obj(vec![("code", json::Json::s(d.code)), ("message", json::Json::s(&d.message))]))
            .collect();
        out_line(
            &json::Json::obj(vec![
                ("ok", json::Json::Bool(diags.is_empty())),
                ("effects", effects::effects_to_json(&prog)),
                ("violations", json::Json::Arr(dj)),
            ])
            .stringify(),
        );
    } else {
        for (name, eff) in &map {
            out_line(&format!("  {:<20} [{}]", name, eff.format()));
        }
        for d in &diags {
            let _ = writeln!(io::stderr(), "{}", d);
        }
    }
    if !diags.is_empty() {
        Err(format!("purity check failed: {} violation(s)", diags.len()))
    } else {
        Ok(())
    }
}

fn cmd_aie(args: &[String], json_mode: bool) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("stats");
    let cache_dir = find_opt(args, "--cache-dir")
        .map(PathBuf::from)
        .unwrap_or_else(aie::default_cache_dir);
    match sub {
        "check" => {
            let file = args.get(1).ok_or_else(|| "usage: aleph aie check <file.al> [--strict] [--cache-dir DIR] [--jobs N] [--json]".to_string())?;
            let jobs = find_opt(args, "--jobs").and_then(|s| s.parse::<usize>().ok()).unwrap_or(4);
            let strict = args.iter().any(|a| a == "--strict");
            let src = fs::read_to_string(file).map_err(|e| format!("failed to read '{}': {}", file, e))?;
            let rep = aie::incremental_check_with_policy(&src, &cache_dir, jobs, !strict)?;
            if json_mode {
                out_line(&rep.to_json().stringify());
            } else {
                out_line(&format!(
                    "AIE check: {} items | {} hit / {} miss ({:.0}%) | jobs={} | proved={} refuted={} unproved={} err={} | {:.2}ms",
                    rep.total_items, rep.hits, rep.misses, rep.hit_rate() * 100.0,
                    rep.jobs_used, rep.proved, rep.refuted, rep.unproved, rep.errors, rep.elapsed_ms
                ));
            }
            if rep.has_errors() { Err("AIE verification failed".into()) } else { Ok(()) }
        }
        "check-files" => {
            let jobs = find_opt(args, "--jobs").and_then(|s| s.parse::<usize>().ok()).unwrap_or(4);
            let mut paths = Vec::new();
            let mut i = 1usize;
            while i < args.len() {
                let a = args[i].as_str();
                if a == "--cache-dir" || a == "--jobs" {
                    i += 2;
                    continue;
                }
                if a == "--json" {
                    i += 1;
                    continue;
                }
                if a.starts_with('-') {
                    return Err(format!("unknown flag '{}' for `aleph aie check-files`", a));
                }
                paths.push(PathBuf::from(a));
                i += 1;
            }
            if paths.is_empty() {
                return Err("usage: aleph aie check-files <f1> [f2...] [--cache-dir DIR] [--jobs N] [--json]".to_string());
            }
            let res = aie::incremental_check_files(&paths, &cache_dir, jobs)?;
            out_line(&res.stringify());
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) { Ok(()) } else { Err("AIE multi-file verification failed".into()) }
        }
        "stats" => {
            out_line(&aie::cache_stats(&cache_dir).stringify());
            Ok(())
        }
        "prune" => {
            let res = if let Some(mb_raw) = find_opt(args, "--max-bytes") {
                let max_bytes = mb_raw.parse::<u64>().map_err(|e| format!("invalid --max-bytes '{}': {}", mb_raw, e))?;
                aie::cache_prune_to_max_bytes(&cache_dir, max_bytes)?
            } else {
                aie::cache_prune(&cache_dir)?
            };
            out_line(&res.stringify());
            Ok(())
        }
        other => Err(format!("unknown aie subcommand '{}' (expected check|check-files|stats|prune)", other)),
    }
}

fn print_usage() {
    out_line(
        "Aleph v0.8.0 — AI-Native Computational Language & Universal AI-Agent Plugin
Usage:
  aleph mcp     [--tools-json]           Start MCP stdio JSON-RPC 2.0 server (27 tools)
  aleph repl                             Interactive REPL (decls, let bindings, :check, :infer)
  aleph lsp                              Start stdio LSP server (diagnostics, hover, symbols, formatting, codeAction)
  aleph spec                             Print compact v0.8.0 Grammar & Capability Card
  aleph effects <file.al> [--json] [--require-pure fn1,fn2]  Static transitive effect analysis
  aleph fill    <file.al> --hole <name> --expr <expr>        Fill hole, re-verify & emit cert
  aleph json-repair <raw_or_file>        Repair malformed LLM JSON & validate RFC 8259
  aleph ir-query <file.al> <op> [arg]    Query IR1 (pure_fns, with_effect, deps, fold, match_arms)
  aleph bundle  <file.al> [-o out.json]  Emit self-verifying portable @ALEPH-BUNDLE-1
  aleph bundle-verify <bundle.json>      Independently verify @ALEPH-BUNDLE-1 artifact
  aleph check   <file.al> [--json] [--allow-unproved]  Parallel type/unit/proof verification
  aleph prove   <file.al> [--json] [--allow-unproved]  Detailed formal proof obligations
  aleph gate    <file.al> [--allow-unproved] [--require-pure a,b] [--allow-caps a,b] [--provide a,b] [--asme] [--lint-strict]
  aleph emit    <c|rust|wasm|wat|python|ts> <file.al> [-o out]  Multi-target codegen
  aleph infer   <file.al> [--json]       Infer missing postconditions & loop invariants
  aleph cert    <file.al> [-o out.json]  Emit tamper-evident @ALEPH-CERT-1 proof certificate
  aleph cert-verify <cert.json> [src.al] Independently verify @ALEPH-CERT-1 certificate
  aleph cert-v2 <file.al> [-o out.json] [--allow-unproved]  Emit canonical @ALEPH-CERT-2 certificate
  aleph cert-v2-verify <cert.json> [src.al] [--allow-unproved]  Verify @ALEPH-CERT-2 certificate
  aleph aie     <check|check-files|stats|prune> ...  Incremental item/file cache (--strict, --max-bytes N)
  aleph lint-safety <file.al>            Combined lint + ASME + AES capability JSON report
  aleph workspace-check <aleph.workspace.json>  Verify multi-member workspace manifest & cap ceilings
  aleph refine  <file.al>                One-shot prove + infer + effects + distill + pack + cert JSON
  aleph fuzz    <file.al> [--iters N] [--fn name]  Refinement-aware property fuzz testing
  aleph search  <query>                  Sandboxed project code search (ALEPH_FS_ROOT)
  aleph compat  <file> [-o out.al]       Lower Python/Unicode-math notation to core ALEPH
  aleph corpus  [--count N] [-o out.jsonl]  Generate prover-verified synthetic JSONL corpus
  aleph stdlib  <op> [args...]           Run stdlib ops (list, cbor, msgpack, ws_accept, digest, ML)
  aleph ir      <file.al> [-o out.ir]    Emit validated compact IR1 & dep/SAT analysis
  aleph math    <op> [args...]           Run Math Engine (prime, factor, gcd, ncr, fft, sha256...)
  aleph logic   <op> <formula>           Run Logic Engine (sat, taut, unsat, models, cnf)
  aleph inspect <file.al>                Sculta CAD mesh inspection (WT/FLIP/NM/B/genus/bed)
  aleph run     <file.al>                Verify and execute on the Aleph flat-arena VM
  aleph distill <file.al> [-o out]       Analyze necessity & prune unneeded code
  aleph build   <file.al> [-o dir]       Compile app/web/game/mesh(CAD)/video targets
  aleph pack    <file.al> [-o out.alc]   Encode to compact AI wire format (.alc, AST-lossless)
  aleph unpack  <file.alc> [-o out]      Decode .alc back into formatted human .al
  aleph fmt     <file.al>                Format source canonically
  aleph audit                            Audit binary size (<10 MB core target) & modules
  aleph info                             Show toolchain footprint & capabilities",
    );
}

fn cmd_info() -> Result<(), String> {
    let exe = env::current_exe().ok();
    let bytes = exe.and_then(|p| fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
    let kib = bytes as f64 / 1024.0;
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let mb_dec = bytes as f64 / 1_000_000.0;
    out_line(&format!("Aleph v{} (Math + Logic + Stdlib + Codegen + Certs + Sculta-Pipe CAD + MCP)", mcp::SERVER_VERSION));
    out_line(&format!("  Binary size   : {} bytes ({:.1} KiB / {:.3} MiB / {:.3} MB decimal) / 10.00 MB core target — zero external deps", bytes, kib, mib, mb_dec));
    out_line("  MCP server    : `aleph mcp` (stdio JSON-RPC 2.0, 27 tools, 4 resources, 2 prompts)");
    out_line(&format!("  Math Engine   : {} modules (foundational, algebra, geometry, calculus, prob_stats, discrete_adv, applied)", math::engine_domains().len()));
    out_line(&format!("  Logic Engine  : {} modules (propositional/DPLL, fol/Horn/CSP/STLC, temporal_modal LTL/Kripke, DPLL(T) bridge)", logic::engine_domains().len()));
    out_line(&format!("  Stdlib kits   : {} domains (cbor, msgpack, proto, db, spatial, persistent, cache, ml, concurrency, net, fs, pkg)", stdlib::stdlib_domains().len()));
    out_line("  Emit targets  : c (C11 checked), rust (2021 checked), wasm (binary 1.0), wat, python, ts");
    out_line(&format!("  Shared IR     : {} deterministic S-expression codec + folding + SCC/topo + SAT spec checks", ir::IR_VERSION));
    out_line("  Prover+Certs  : Parallel verification, auto contract/invariant inference, bounded quantifiers, @ALEPH-CERT-1");
    out_line("  Agent tooling : --json repair hints, typed hole(), refine, fuzz, search, compat, verified corpus");
    out_line("  Built-in kits : app/web (.html), game (.html Canvas),");
    out_line("                  mesh/CAD Sculta-Pipe (.obj/.stl/.3mf/.step/.svg/.html + WT/FLIP/NM/B/g),");
    out_line("                  video (.gif LZW/.wav PCM/.html NLE studio), flat-arena bytecode VM (checked i64 + BigInt)");
    out_line("  AI codec      : AST-lossless .al <-> .alc (@ALC1; comments dropped) + @IR1");
    Ok(())
}

fn require_file(args: &[String], idx: usize) -> Result<String, String> {
    args.get(idx).cloned().ok_or_else(|| "missing input file path".to_string())
}

fn find_opt(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn read_parse(path: &str) -> Result<(String, ast::Program), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {}", path, e))?;
    let resolved = modules::resolve_file(Path::new(path)).map_err(|d| d.to_string())?;
    Ok((src, resolved.program))
}

fn print_report(report: &types::VerificationReport, verbose: bool) {
    for d in &report.diagnostics {
        let _ = writeln!(io::stderr(), "{}", d);
    }
    if verbose {
        for p in &report.proofs {
            let tag = match p.status {
                ProofStatus::Proved => "PROVED  ",
                ProofStatus::Refuted => "REFUTED ",
                ProofStatus::Unproved => "UNPROVED",
            };
            out_line(&format!(
                "  [{}] {:<26} ({:<18}) {} — {}",
                tag, p.label, p.method, p.span, p.detail
            ));
        }
    } else {
        for p in &report.proofs {
            if p.status == ProofStatus::Refuted || p.status == ProofStatus::Unproved {
                let tag = if p.status == ProofStatus::Refuted { "REFUTED " } else { "UNPROVED" };
                let _ = writeln!(
                    io::stderr(),
                    "  [{}] {} ({}) {} — {}",
                    tag, p.label, p.method, p.span, p.detail
                );
            }
        }
    }
    out_line(&format!(
        "Verification summary: {} proved, {} refuted, {} unproved, {} diagnostics",
        report.proved_count(),
        report.refuted_count(),
        report.unproved_count(),
        report.diagnostics.len()
    ));
}

fn cmd_check(path: &str, verbose: bool, allow_unproved: bool, json_mode: bool) -> Result<(), String> {
    let (src, prog) = read_parse(path)?;
    let report = prover_ext::verify_program_parallel(&prog);
    if json_mode {
        out_line(&agent::report_to_json(&src, &report, Some(&prog)).stringify());
    } else {
        print_report(&report, verbose);
    }
    if report.has_errors() {
        Err("verification failed (errors or refuted proofs found)".into())
    } else if !allow_unproved && report.unproved_count() > 0 {
        Err(format!(
            "verification incomplete: {} unproved obligation(s) (pass --allow-unproved to exit 0)",
            report.unproved_count()
        ))
    } else {
        Ok(())
    }
}

fn write_file_ensuring_parent(path: &str, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("failed to mkdir '{}': {}", parent.display(), e))?;
        }
    }
    fs::write(path, data).map_err(|e| format!("failed to write '{}': {}", path, e))
}

fn cmd_emit(args: &[String]) -> Result<(), String> {
    let target = args.first().map(|s| s.as_str()).ok_or("usage: aleph emit <c|rust|wasm|wat|python|ts> <file.al> [-o out]")?;
    let file = args.get(1).ok_or("missing input .al file for `aleph emit`")?;
    let out_opt = find_opt(args, "-o");
    let (_, prog) = read_parse(file)?;
    let report = prover_ext::verify_program_parallel(&prog);
    if report.has_errors() {
        print_report(&report, false);
        return Err("emit aborted due to verification errors".into());
    }
    match target {
        "c" => {
            let code = codegen::emit_c(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, code.as_bytes())?;
                out_line(&format!("Emitted C11 ({} bytes) -> {}", code.len(), op));
            } else {
                out_str(&code);
            }
        }
        "rust" | "rs" => {
            let code = codegen::emit_rust(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, code.as_bytes())?;
                out_line(&format!("Emitted Rust 2021 ({} bytes) -> {}", code.len(), op));
            } else {
                out_str(&code);
            }
        }
        "python" | "py" => {
            let code = codegen::emit_python(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, code.as_bytes())?;
                out_line(&format!("Emitted Python ({} bytes) -> {}", code.len(), op));
            } else {
                out_str(&code);
            }
        }
        "ts" | "typescript" => {
            let code = codegen::emit_typescript(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, code.as_bytes())?;
                out_line(&format!("Emitted TypeScript ({} bytes) -> {}", code.len(), op));
            } else {
                out_str(&code);
            }
        }
        "wasm" => {
            let bytes = codegen::emit_wasm(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, &bytes)?;
                out_line(&format!("Emitted WebAssembly binary ({} bytes) -> {}", bytes.len(), op));
            } else {
                let stdout = io::stdout();
                let mut lock = stdout.lock();
                lock.write_all(&bytes).and_then(|_| lock.flush()).map_err(|e| e.to_string())?;
            }
        }
        "wat" => {
            let wat = codegen::emit_wat(&prog)?;
            if let Some(op) = out_opt {
                write_file_ensuring_parent(&op, wat.as_bytes())?;
                out_line(&format!("Emitted WAT ({} bytes) -> {}", wat.len(), op));
            } else {
                out_str(&wat);
            }
        }
        other => return Err(format!("unknown emit target '{}' (expected c, rust, wasm, wat, python, ts)", other)),
    }
    Ok(())
}

fn cmd_infer(path: &str, json_mode: bool) -> Result<(), String> {
    let (_, prog) = read_parse(path)?;
    let items = prover_ext::infer_contracts(&prog);
    if json_mode {
        let arr: Vec<json::Json> = items
            .iter()
            .map(|c| {
                json::Json::obj(vec![
                    ("target", json::Json::s(&c.target)),
                    ("kind", json::Json::s(c.kind)),
                    ("formula", json::Json::s(&c.formula)),
                    ("method", json::Json::s(c.method)),
                    ("line", json::Json::Num(c.span.line as f64)),
                    ("col", json::Json::Num(c.span.col as f64)),
                ])
            })
            .collect();
        out_line(&json::Json::obj(vec![("inferred", json::Json::Arr(arr))]).stringify());
    } else if items.is_empty() {
        out_line("No additional contracts or loop invariants inferred.");
    } else {
        out_line(&format!("Inferred {} verified contract(s)/invariant(s):", items.len()));
        for c in &items {
            out_line(&format!("  [{:<8}] {:<24} {} ({}, {})", c.kind, c.target, c.formula, c.method, c.span));
        }
    }
    Ok(())
}

fn cmd_cert(path: &str, out_opt: Option<&str>) -> Result<(), String> {
    let (src, prog) = read_parse(path)?;
    let report = prover_ext::verify_program_parallel(&prog);
    let cert = prover_ext::emit_proof_certificate(&src, &report).stringify();
    if let Some(op) = out_opt {
        write_file_ensuring_parent(op, cert.as_bytes())?;
        out_line(&format!("Wrote @ALEPH-CERT-1 proof certificate ({} bytes) -> {}", cert.len(), op));
    } else {
        out_line(&cert);
    }
    Ok(())
}

fn cmd_cert_verify(cert_path: &str, src_path: Option<&str>) -> Result<(), String> {
    let cert_json = fs::read_to_string(cert_path).map_err(|e| format!("failed to read '{}': {}", cert_path, e))?;
    let src_opt = match src_path {
        Some(p) => Some(fs::read_to_string(p).map_err(|e| format!("failed to read '{}': {}", p, e))?),
        None => None,
    };
    let msg = prover_ext::verify_proof_certificate(&cert_json, src_opt.as_deref())?;
    out_line(&msg);
    Ok(())
}

fn cmd_cert_v2(path: &str, out_opt: Option<&str>, allow_unproved: bool) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {}", path, e))?;
    let opts = trust::CertOptions { allow_unproved, ..Default::default() };
    let cert = trust::emit_cert_v2(&src, &opts)?.stringify();
    if let Some(op) = out_opt {
        write_file_ensuring_parent(op, cert.as_bytes())?;
        out_line(&format!("Wrote @ALEPH-CERT-2 proof certificate ({} bytes) -> {}", cert.len(), op));
    } else {
        out_line(&cert);
    }
    Ok(())
}

fn cmd_cert_v2_verify(cert_path: &str, src_path: Option<&str>, allow_unproved: bool) -> Result<(), String> {
    let cert_json = fs::read_to_string(cert_path).map_err(|e| format!("failed to read '{}': {}", cert_path, e))?;
    let src_opt = match src_path {
        Some(p) => Some(fs::read_to_string(p).map_err(|e| format!("failed to read '{}': {}", p, e))?),
        None => None,
    };
    let empty_ring = std::collections::BTreeMap::new();
    let res = if allow_unproved {
        trust::verify_cert_v2_with_policy(&cert_json, src_opt.as_deref(), &empty_ring, true)
    } else {
        trust::verify_cert_v2(&cert_json, src_opt.as_deref(), &empty_ring)
    };
    out_line(&res.to_json().stringify());
    if res.valid {
        Ok(())
    } else {
        Err(format!("@ALEPH-CERT-2 verification failed ({})", res.status.as_str()))
    }
}

fn parse_caps_opt(args: &[String], flag: &str) -> Result<Option<std::collections::BTreeSet<aes::Cap>>, String> {
    let Some(raw) = find_opt(args, flag) else { return Ok(None); };
    let mut set = std::collections::BTreeSet::new();
    for tok in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let cap = aes::Cap::parse(tok).ok_or_else(|| format!("unknown capability '{}' in {}", tok, flag))?;
        set.insert(cap);
    }
    Ok(Some(set))
}

fn cmd_gate(path: &str, args: &[String], allow_unproved: bool) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {}", path, e))?;
    let require_pure = find_opt(args, "--require-pure")
        .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>())
        .unwrap_or_default();
    let policy = gates::GatePolicy {
        allow_unproved,
        require_pure,
        allow_caps: parse_caps_opt(args, "--allow-caps")?,
        provided_caps: parse_caps_opt(args, "--provide")?,
        enforce_asme: args.iter().any(|a| a == "--asme"),
        enforce_lint_strict: args.iter().any(|a| a == "--lint-strict"),
    };
    let verdict = gates::evaluate_source(&src, &policy)?;
    out_line(&verdict.to_json().stringify());
    if verdict.ok { Ok(()) } else { Err("verification gate failed".into()) }
}

fn cmd_refine(path: &str) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {}", path, e))?;
    let res = agent::refine_pipeline(&src)?;
    out_line(&res.stringify());
    Ok(())
}

fn cmd_fuzz(args: &[String]) -> Result<(), String> {
    let file = args.first().ok_or("usage: aleph fuzz <file.al> [--iters N] [--fn name]")?;
    let iters = find_opt(args, "--iters").and_then(|s| s.parse::<usize>().ok()).unwrap_or(64);
    let fn_opt = find_opt(args, "--fn");
    let src = fs::read_to_string(file).map_err(|e| format!("failed to read '{}': {}", file, e))?;
    let res = agent::fuzz_program(&src, fn_opt.as_deref(), iters)?;
    out_line(&res.stringify());
    Ok(())
}

fn cmd_search(query: &str) -> Result<(), String> {
    let res = agent::project_search(query, 50)?;
    out_line(&res.stringify());
    Ok(())
}

fn cmd_compat(path: &str, out_opt: Option<&str>) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {}", path, e))?;
    let lowered = agent::lower_compat(&src);
    if let Some(op) = out_opt {
        write_file_ensuring_parent(op, lowered.as_bytes())?;
        out_line(&format!("Lowered compat source ({} -> {} bytes) -> {}", src.len(), lowered.len(), op));
    } else {
        out_str(&lowered);
    }
    Ok(())
}

fn cmd_corpus(args: &[String]) -> Result<(), String> {
    let count = find_opt(args, "--count").and_then(|s| s.parse::<usize>().ok()).unwrap_or(64);
    let out_opt = find_opt(args, "-o");
    let lines = agent::generate_verified_corpus(count);
    let payload = format!("{}\n", lines.join("\n"));
    if let Some(op) = out_opt {
        write_file_ensuring_parent(&op, payload.as_bytes())?;
        out_line(&format!("Generated {} prover-verified corpus records -> {}", lines.len(), op));
    } else {
        out_str(&payload);
    }
    Ok(())
}

pub(crate) fn exec_stdlib_string(args: &[String]) -> Result<String, String> {
    let op = args.first().map(|s| s.as_str()).unwrap_or("list");
    match op {
        "list" | "help" => {
            let mut lines = vec![
                "ALEPH v0.7.0 Standard Library CLI ops:".to_string(),
                "  list | cbor_hex <json> | msgpack_hex <json> | ws_accept <client_key>".to_string(),
                "  digest <text> | relu <x> | sigmoid <x> | gelu <x> | softmax <x1> <x2> ...".to_string(),
                "\nImplemented stdlib domains:".to_string(),
            ];
            for (name, desc) in stdlib::stdlib_domains() {
                lines.push(format!("  {:<12}: {}", name, desc));
            }
            Ok(lines.join("\n"))
        }
        "cbor_hex" => {
            let raw = args.get(1).ok_or("missing JSON string for cbor_hex")?;
            let j = json::parse_json(raw)?;
            let bytes = stdlib::cbor_encode(&j)?;
            Ok(stdlib::hex_encode(&bytes))
        }
        "msgpack_hex" => {
            let raw = args.get(1).ok_or("missing JSON string for msgpack_hex")?;
            let j = json::parse_json(raw)?;
            let bytes = stdlib::msgpack_encode(&j)?;
            Ok(stdlib::hex_encode(&bytes))
        }
        "ws_accept" => {
            let key = args.get(1).ok_or("missing Sec-WebSocket-Key")?;
            Ok(stdlib::ws_accept_key(key))
        }
        "digest" => {
            let text = args.get(1).map(|s| s.as_str()).unwrap_or("");
            Ok(stdlib::pkg_digest(text))
        }
        "relu" => Ok(format!("{}", stdlib::relu(parse_f64_arg(args, 1)?))),
        "sigmoid" => Ok(format!("{}", stdlib::sigmoid(parse_f64_arg(args, 1)?))),
        "gelu" => Ok(format!("{}", stdlib::gelu(parse_f64_arg(args, 1)?))),
        "softmax" => {
            let xs: Result<Vec<f64>, String> = args[1..].iter().map(|s| s.parse::<f64>().map_err(|e| e.to_string())).collect();
            let sm = stdlib::softmax(&xs?);
            Ok(sm.iter().map(|v| format!("{:.6}", v)).collect::<Vec<_>>().join(", "))
        }
        other => Err(format!("unknown stdlib op '{}'. Run `aleph stdlib list`.", other)),
    }
}

fn cmd_stdlib(args: &[String]) -> Result<(), String> {
    out_line(&exec_stdlib_string(args)?);
    Ok(())
}

fn cmd_run(path: &str) -> Result<(), String> {
    let (_, prog) = read_parse(path)?;
    let report = types::verify_program(&prog);
    print_report(&report, false);
    if report.has_errors() {
        return Err("refusing to run program with refuted proofs or unit/type errors".into());
    }
    let res = vm::run_program(&prog)?;
    for line in &res.outputs {
        out_line(line);
    }
    if !matches!(res.value, vm::Value::Void) && res.outputs.is_empty() {
        out_line(&format!("{}", res.value));
    }
    out_line(&format!("VM finished in {} instructions.", res.instructions_executed));
    Ok(())
}

fn cmd_distill(path: &str, out_path: Option<&str>) -> Result<(), String> {
    let (src, prog) = read_parse(path)?;
    let pre_report = types::verify_program(&prog);
    let distill = prune::distill_program(&prog, &src);
    let after_src = format_program(&distill.distilled);
    let post_report = types::verify_program(&distill.distilled);

    out_line(&format!("=== Aleph Semantic Necessity Report: {} ===", path));
    if distill.findings.is_empty() {
        out_line("  Every line is semantically essential (0 redundancies found).");
    } else {
        for f in &distill.findings {
            out_line(&format!("  [{:<11}] {:<5} {:<28} -> {}", f.kind.label(), f.span, f.subject, f.reason));
        }
    }
    out_line(&format!(
        "\nCompression Summary:\n  Lines : {} -> {} ({:.1}% saved)\n  Bytes : {} -> {}\n  Tokens: {} -> {} ({:.1}% saved, est. BPE)\n  Proofs: {} proved before -> {} proved after (refuted: {})",
        distill.lines_before,
        distill.lines_after,
        distill.line_savings_pct(),
        distill.bytes_before,
        distill.bytes_after,
        distill.tokens_before,
        distill.tokens_after,
        distill.token_savings_pct(),
        pre_report.proved_count(),
        post_report.proved_count(),
        post_report.refuted_count(),
    ));

    if let Some(op) = out_path {
        if let Some(parent) = Path::new(op).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("failed to mkdir '{}': {}", parent.display(), e))?;
            }
        }
        fs::write(op, &after_src).map_err(|e| format!("failed to write '{}': {}", op, e))?;
        out_line(&format!("\nWrote distilled program to {}", op));
    } else {
        out_line(&format!("\n--- Distilled Output ---\n{}", after_src));
    }
    Ok(())
}

fn cmd_inspect(path: &str) -> Result<(), String> {
    let (_, prog) = read_parse(path)?;
    let mut found = 0usize;
    for item in &prog.items {
        if let Item::Domain(d) = item {
            if d.kind == DomainKind::Mesh {
                let mesh = domains::mesh3d::build_mesh(d);
                let mr = mesh.inspect();
                out_line(&format!("Inspect [mesh] \"{}\":", mesh.name));
                out_line(&format!("  {}", mr.summary_line()));
                out_line(&format!(
                    "  BBox: ({:.2}, {:.2}, {:.2}) .. ({:.2}, {:.2}, {:.2}) {}",
                    mr.bbox_min.x, mr.bbox_min.z, mr.bbox_min.y,
                    mr.bbox_max.x, mr.bbox_max.z, mr.bbox_max.y,
                    mr.units
                ));
                if mesh.strict && (!mr.watertight || !mr.consistent_winding || !mr.bed_fit || !mr.warnings.is_empty()) {
                    return Err(format!("strict CAD check failed for '{}': {}", mesh.name, mr.summary_line()));
                }
                found += 1;
            }
        }
    }
    if found == 0 {
        out_line(&format!("No `mesh` blocks found in '{}'.", path));
    }
    Ok(())
}

fn cmd_build(path: &str, out_dir: Option<&str>) -> Result<(), String> {
    let (_, prog) = read_parse(path)?;
    let report = types::verify_program(&prog);
    print_report(&report, false);
    if report.has_errors() {
        return Err("build aborted due to verification errors".into());
    }

    let base_dir = match out_dir {
        Some(d) => PathBuf::from(d),
        None => Path::new(path).parent().unwrap_or_else(|| Path::new(".")).join("dist"),
    };
    fs::create_dir_all(&base_dir).map_err(|e| format!("mkdir '{}': {}", base_dir.display(), e))?;

    let all_fns: Vec<ast::FnDecl> = prog
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Fn(f) => Some(f.clone()),
            _ => None,
        })
        .collect();

    let mut built = 0usize;
    for item in &prog.items {
        if let Item::Domain(d) = item {
            let slug = slugify(&d.name);
            match d.kind {
                DomainKind::App | DomainKind::Web => {
                    let html = domains::web::build_web_html_with_fns(d, &report, &all_fns);
                    let out = base_dir.join(format!("{}.html", slug));
                    fs::write(&out, &html).map_err(|e| e.to_string())?;
                    out_line(&format!("Built [{}] {} ({:.1} KB)", d.kind.as_str(), out.display(), html.len() as f64 / 1024.0));
                    built += 1;
                }
                DomainKind::Game => {
                    let html = domains::game::build_game_html(d, &report);
                    let out = base_dir.join(format!("{}.html", slug));
                    fs::write(&out, &html).map_err(|e| e.to_string())?;
                    out_line(&format!("Built [game] {} ({:.1} KB)", out.display(), html.len() as f64 / 1024.0));
                    built += 1;
                }
                DomainKind::Mesh => {
                    let mesh = domains::mesh3d::build_mesh(d);
                    let mr = mesh.inspect();
                    out_line(&format!("  CAD inspect: {}", mr.summary_line()));
                    if mesh.strict && (!mr.watertight || !mr.consistent_winding || !mr.bed_fit || !mr.warnings.is_empty()) {
                        return Err(format!(
                            "strict CAD mode rejected mesh '{}' (WT={}, FLIP={}, NM={}, B={}, bed_fit={})",
                            mesh.name, mr.watertight, mr.flipped_edges, mr.non_manifold_edges, mr.boundary_edges, mr.bed_fit
                        ));
                    }
                    if mr.tris == 0 {
                        return Err(format!("mesh '{}' produced 0 triangles: {}", mesh.name, mr.summary_line()));
                    }
                    let obj = mesh.to_obj();
                    let stl = mesh.to_stl_binary();
                    let threemf = domains::cad_export::export_3mf(&mesh);
                    let step = domains::cad_export::export_step_faceted(&mesh);
                    let svg = domains::cad_export::export_blueprint_svg(&mesh, &mr);
                    let viewer = mesh.to_viewer_html(&report, &mr);
                    let p_obj = base_dir.join(format!("{}.obj", slug));
                    let p_stl = base_dir.join(format!("{}.stl", slug));
                    let p_3mf = base_dir.join(format!("{}.3mf", slug));
                    let p_step = base_dir.join(format!("{}.step", slug));
                    let p_svg = base_dir.join(format!("{}_blueprint.svg", slug));
                    let p_html = base_dir.join(format!("{}_3d.html", slug));
                    fs::write(&p_obj, &obj).map_err(|e| e.to_string())?;
                    fs::write(&p_stl, &stl).map_err(|e| e.to_string())?;
                    fs::write(&p_3mf, &threemf).map_err(|e| e.to_string())?;
                    fs::write(&p_step, &step).map_err(|e| e.to_string())?;
                    fs::write(&p_svg, &svg).map_err(|e| e.to_string())?;
                    fs::write(&p_html, &viewer).map_err(|e| e.to_string())?;
                    out_line(&format!(
                        "Built [mesh/CAD] {} (.obj {:.0}KB, .stl {:.0}KB, .3mf {:.0}KB, .step {:.0}KB, .svg {:.0}KB, viewer {:.0}KB)",
                        mesh.name,
                        obj.len() as f64 / 1024.0,
                        stl.len() as f64 / 1024.0,
                        threemf.len() as f64 / 1024.0,
                        step.len() as f64 / 1024.0,
                        svg.len() as f64 / 1024.0,
                        viewer.len() as f64 / 1024.0,
                    ));
                    built += 1;
                }
                DomainKind::Video => {
                    let spec = domains::video::parse_video(d);
                    let gif = domains::video::render_gif(&spec);
                    let wav = domains::video::render_wav(&spec);
                    let studio = domains::video::build_video_editor_html(&spec, &report);
                    let p_gif = base_dir.join(format!("{}.gif", slug));
                    let p_wav = base_dir.join(format!("{}.wav", slug));
                    let p_html = base_dir.join(format!("{}_studio.html", slug));
                    fs::write(&p_gif, &gif).map_err(|e| e.to_string())?;
                    fs::write(&p_wav, &wav).map_err(|e| e.to_string())?;
                    fs::write(&p_html, &studio).map_err(|e| e.to_string())?;
                    out_line(&format!(
                        "Built [video] {} ({:.1} KB gif), {} ({:.1} KB wav), {} ({:.1} KB studio)",
                        p_gif.display(), gif.len() as f64 / 1024.0,
                        p_wav.display(), wav.len() as f64 / 1024.0,
                        p_html.display(), studio.len() as f64 / 1024.0
                    ));
                    built += 1;
                }
            }
        }
    }

    if built == 0 {
        out_line(&format!("No domain blocks (app/web/game/mesh/video) found in '{}'. Use `aleph run` for scripts.", path));
    }
    Ok(())
}

fn cmd_pack(path: &str, out_path: Option<&str>) -> Result<(), String> {
    let (src, prog) = read_parse(path)?;
    let packed = pack_ai(&prog);
    let b_before = src.len();
    let b_after = packed.len();
    let t_before = estimate_tokens(&src);
    let t_after = estimate_tokens(&packed);
    let pct_b = 100.0 * (b_before as f64 - b_after as f64) / b_before.max(1) as f64;
    let pct_t = 100.0 * (t_before as f64 - t_after as f64) / t_before.max(1) as f64;
    out_line(&format!(
        "Packed AI wire format (.alc, AST-lossless; comments dropped): {} -> {} bytes ({:.1}% saved), ~{} -> ~{} tokens ({:.1}% saved)",
        b_before, b_after, pct_b, t_before, t_after, pct_t,
    ));
    if let Some(op) = out_path {
        if let Some(parent) = Path::new(op).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(op, &packed).map_err(|e| e.to_string())?;
        out_line(&format!("Wrote {}", op));
    } else {
        out_line(&packed);
    }
    Ok(())
}

fn cmd_unpack(path: &str, out_path: Option<&str>) -> Result<(), String> {
    let packed = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let prog = unpack_ai(&packed)?;
    let human = format_program(&prog);
    if let Some(op) = out_path {
        if let Some(parent) = Path::new(op).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(op, &human).map_err(|e| e.to_string())?;
        out_line(&format!("Wrote {}", op));
    } else {
        out_str(&human);
    }
    Ok(())
}

fn cmd_fmt(path: &str) -> Result<(), String> {
    let (_, prog) = read_parse(path)?;
    out_str(&format_program(&prog));
    Ok(())
}

fn cmd_ir(path: &str, out_path: Option<&str>) -> Result<(), String> {
    let (src, prog) = read_parse(path)?;
    let ir_prog = ir::lower_program(&prog);
    let report = ir::optimize_and_validate(&ir_prog);
    let emitted = ir::emit_compact(&report.optimized);
    let roundtrip = ir::parse_compact(&emitted)?;
    let rt_ok = roundtrip == report.optimized;

    if let Some(op) = out_path {
        if let Some(parent) = Path::new(op).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(op, &emitted).map_err(|e| e.to_string())?;
        out_line(&format!("Wrote {} ({} bytes)", op, emitted.len()));
    } else {
        out_str(&emitted);
    }
    let _ = writeln!(
        io::stderr(),
        "IR1 summary: {} items | {} folded | {} bytes ({} -> ~{} est. tok) | roundtrip={} | cycles={} | logic_warnings={}",
        report.optimized.items.len(),
        report.folded_nodes,
        emitted.len(),
        estimate_tokens(&src),
        estimate_tokens(&emitted),
        rt_ok,
        report.scc_cycles.len(),
        report.logic_warnings.len()
    );
    for w in &report.logic_warnings {
        let _ = writeln!(io::stderr(), "  [IR-LOGIC-WARN] {}", w);
    }
    for cyc in &report.scc_cycles {
        let _ = writeln!(io::stderr(), "  [IR-REC-SCC] {:?}", cyc);
    }
    if !rt_ok {
        return Err("IR1 round-trip verification failed".into());
    }
    Ok(())
}

fn parse_u64_arg(args: &[String], i: usize) -> Result<u64, String> {
    args.get(i).ok_or_else(|| format!("missing argument #{}", i))?.parse::<u64>().map_err(|e| e.to_string())
}
fn parse_i128_arg(args: &[String], i: usize) -> Result<i128, String> {
    args.get(i).ok_or_else(|| format!("missing argument #{}", i))?.parse::<i128>().map_err(|e| e.to_string())
}
fn parse_f64_arg(args: &[String], i: usize) -> Result<f64, String> {
    args.get(i).ok_or_else(|| format!("missing argument #{}", i))?.parse::<f64>().map_err(|e| e.to_string())
}

fn cmd_mcp(args: &[String]) -> Result<(), String> {
    if args.first().map(|s| s.as_str()) == Some("--tools-json") {
        out_line(&mcp::tools_list_json().stringify());
        return Ok(());
    }
    mcp::run_stdio_server()
}

pub(crate) fn exec_math_string(args: &[String]) -> Result<String, String> {
    let op = args.first().map(|s| s.as_str()).unwrap_or("help");
    let out = match op {
        "prime" => format!("{}", math::foundational::is_prime(parse_u64_arg(args, 1)?)),
        "factor" => {
            let n = parse_u64_arg(args, 1)?;
            let fs = math::foundational::factorize(n);
            let s: Vec<String> = fs
                .iter()
                .map(|(p, e)| if *e == 1 { format!("{}", p) } else { format!("{}^{}", p, e) })
                .collect();
            s.join(" * ")
        }
        "gcd" => format!("{}", math::foundational::gcd_i128(parse_i128_arg(args, 1)?, parse_i128_arg(args, 2)?)),
        "lcm" => format!("{}", math::foundational::lcm_i128(parse_i128_arg(args, 1)?, parse_i128_arg(args, 2)?).map_err(|e| e.to_string())?),
        "modpow" => {
            let base = parse_u64_arg(args, 1)?;
            let exp = parse_u64_arg(args, 2)?;
            let modulus = parse_u64_arg(args, 3)?;
            if modulus == 0 {
                return Err("modpow modulus must be non-zero".into());
            }
            format!("{}", math::foundational::mod_pow(base, exp, modulus))
        }
        "totient" => format!("{}", math::foundational::totient(parse_u64_arg(args, 1)?)),
        "fib" => format!("{}", math::foundational::fib_u128(parse_u64_arg(args, 1)? as u32).map_err(|e| e.to_string())?),
        "ncr" => format!("{}", math::discrete_adv::n_choose_r(parse_u64_arg(args, 1)?, parse_u64_arg(args, 2)?).map_err(|e| e.to_string())?),
        "npr" => format!("{}", math::discrete_adv::n_perm_r(parse_u64_arg(args, 1)?, parse_u64_arg(args, 2)?).map_err(|e| e.to_string())?),
        "catalan" => format!("{}", math::discrete_adv::catalan(parse_u64_arg(args, 1)?).map_err(|e| e.to_string())?),
        "det2" => {
            let r0 = [parse_f64_arg(args, 1)?, parse_f64_arg(args, 2)?];
            let r1 = [parse_f64_arg(args, 3)?, parse_f64_arg(args, 4)?];
            let m = math::algebra::Matrix::from_rows(&[&r0[..], &r1[..]]).map_err(|e| e.to_string())?;
            format!("{:.8}", m.det().map_err(|e| e.to_string())?)
        }
        "normal_cdf" => {
            let x = parse_f64_arg(args, 1)?;
            let mu = args.get(2).map(|s| s.parse::<f64>()).transpose().map_err(|e| e.to_string())?.unwrap_or(0.0);
            let sd = args.get(3).map(|s| s.parse::<f64>()).transpose().map_err(|e| e.to_string())?.unwrap_or(1.0);
            format!("{:.10}", math::prob_stats::normal_cdf(x, mu, sd).map_err(|e| e.to_string())?)
        }
        "entropy" => {
            let ps: Result<Vec<f64>, _> = args[1..].iter().map(|s| s.parse::<f64>().map_err(|e| e.to_string())).collect();
            format!("{:.10}", math::prob_stats::shannon_entropy_bits(&ps?).map_err(|e| e.to_string())?)
        }
        "fft" => {
            let xs: Result<Vec<math::foundational::Complex>, String> = args[1..]
                .iter()
                .map(|s| s.parse::<f64>().map(|v| math::foundational::Complex::new(v, 0.0)).map_err(|e| e.to_string()))
                .collect();
            let res = math::applied::fft(&xs?).map_err(|e| e.to_string())?;
            res.iter().enumerate().map(|(i, c)| format!("X[{}] = {}", i, c)).collect::<Vec<_>>().join("\n")
        }
        "sha256" => {
            let text = args.get(1).map(|s| s.as_str()).unwrap_or("");
            math::applied::sha256_hex(text.as_bytes())
        }
        "mandelbrot" => {
            let re = parse_f64_arg(args, 1)?;
            let im = parse_f64_arg(args, 2)?;
            let it = args.get(3).map(|s| s.parse::<u32>()).transpose().map_err(|e| e.to_string())?.unwrap_or(100);
            format!("{}", math::discrete_adv::mandelbrot_escape(re, im, it))
        }
        "list" | "help" => {
            let mut lines = vec![
                "ALEPH Math Engine CLI ops:".to_string(),
                "  prime <n> | factor <n> | gcd <a> <b> | lcm <a> <b> | modpow <b> <e> <m>".to_string(),
                "  totient <n> | fib <n> | ncr <n> <r> | npr <n> <r> | catalan <n>".to_string(),
                "  det2 <a> <b> <c> <d> | normal_cdf <x> [mu] [sigma] | entropy <p1> <p2> ...".to_string(),
                "  fft <x0> <x1> ... (power of 2) | sha256 <text> | mandelbrot <re> <im> [iter]".to_string(),
                "\nImplemented Math Engine submodules:".to_string(),
            ];
            for (name, desc) in math::engine_domains() {
                lines.push(format!("  {:<13}: {}", name, desc));
            }
            lines.join("\n")
        }
        other => return Err(format!("unknown math op '{}'. Run `aleph math help`.", other)),
    };
    Ok(out)
}

fn cmd_math(args: &[String]) -> Result<(), String> {
    out_line(&exec_math_string(args)?);
    Ok(())
}

pub(crate) fn exec_logic_string(args: &[String]) -> Result<String, String> {
    let op = args.first().map(|s| s.as_str()).unwrap_or("help");
    if op == "help" || op == "list" {
        let mut lines = vec![
            "ALEPH Logic Engine CLI ops:".to_string(),
            "  sat    <formula>   Check satisfiability via Tseitin + DPLL".to_string(),
            "  taut   <formula>   Check tautology (validity)".to_string(),
            "  unsat  <formula>   Check contradiction (unsatisfiability)".to_string(),
            "  models <formula>   Enumerate up to 16 satisfying models".to_string(),
            "  cnf    <formula>   Show Tseitin equisatisfiable CNF clause stats".to_string(),
            "\nImplemented Logic Engine submodules:".to_string(),
        ];
        for (name, desc) in logic::engine_domains() {
            lines.push(format!("  {:<15}: {}", name, desc));
        }
        return Ok(lines.join("\n"));
    }
    let formula_str = args.get(1).ok_or_else(|| "missing propositional formula".to_string())?;
    let p = logic::propositional::parse_prop(formula_str)?;
    let out = match op {
        "sat" => match logic::propositional::check_sat(&p) {
            logic::propositional::SatResult::Sat(m) => {
                let kvs: Vec<String> = m.iter().map(|(k, v)| format!("{}={}", k, v)).collect();
                format!("SAT {}", kvs.join(" "))
            }
            logic::propositional::SatResult::Unsat => "UNSAT".to_string(),
        },
        "taut" => if logic::propositional::is_tautology(&p) { "TAUTOLOGY" } else { "NOT_TAUTOLOGY" }.to_string(),
        "unsat" => if logic::propositional::is_contradiction(&p) { "CONTRADICTION" } else { "SATISFIABLE" }.to_string(),
        "models" => {
            let ms = logic::propositional::enumerate_models(&p, 16);
            let header = if ms.len() >= 16 {
                "showing first 16 model(s) (cap reached; more may exist):".to_string()
            } else {
                format!("{} model(s):", ms.len())
            };
            let mut lines = vec![header];
            for m in ms {
                let kvs: Vec<String> = m.iter().map(|(k, v)| format!("{}={}", k, v)).collect();
                lines.push(format!("  {}", kvs.join(" ")));
            }
            lines.join("\n")
        }
        "cnf" => {
            let cnf = logic::propositional::tseitin_cnf(&p);
            let mut lines = vec![format!("vars={} (orig={}) clauses={}", cnf.num_vars, cnf.original_vars, cnf.clauses.len())];
            for c in cnf.clauses.iter().take(24) {
                lines.push(format!("  {:?}", c));
            }
            lines.join("\n")
        }
        other => return Err(format!("unknown logic op '{}'. Run `aleph logic help`.", other)),
    };
    Ok(out)
}

fn cmd_logic(args: &[String]) -> Result<(), String> {
    out_line(&exec_logic_string(args)?);
    Ok(())
}

fn cmd_audit() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let bytes = fs::metadata(&exe).map_err(|e| e.to_string())?.len();
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let mb_dec = bytes as f64 / 1_000_000.0;
    let target_mb = 10.0;
    out_line(&format!("=== ALEPH v{} Core Footprint Audit ===", mcp::SERVER_VERSION));
    out_line(&format!("  Executable    : {}", exe.display()));
    out_line(&format!("  Binary size   : {} bytes ({:.2} KiB / {:.3} MiB / {:.3} MB decimal)", bytes, bytes as f64 / 1024.0, mib, mb_dec));
    out_line(&format!("  Core target   : {:.2} MB -> {} ({:.1}% of budget used)", target_mb, if mb_dec < target_mb { "PASS" } else { "OVER" }, 100.0 * mb_dec / target_mb));
    out_line("  Dependencies  : 0 external crates (pure Rust std)");
    out_line("  MCP Plugin    : `aleph mcp` (JSON-RPC 2.0 stdio, 27 tools, 4 resources, 2 prompts)");
    out_line(&format!("  Math modules  : {}", math::engine_domains().len()));
    for (n, d) in math::engine_domains() {
        out_line(&format!("    - {:<13}: {}", n, d));
    }
    out_line(&format!("  Logic modules : {}", logic::engine_domains().len()));
    for (n, d) in logic::engine_domains() {
        out_line(&format!("    - {:<15}: {}", n, d));
    }
    out_line(&format!("  Stdlib domains: {}", stdlib::stdlib_domains().len()));
    for (n, d) in stdlib::stdlib_domains() {
        out_line(&format!("    - {:<12}: {}", n, d));
    }
    out_line("  Emit targets  : c (C11 checked), rust (2021 checked), wasm (binary 1.0), wat, python, ts");
    out_line("  Proof certs   : @ALEPH-CERT-1 (SHA-256 chained, independently verifiable)");
    out_line(&format!("  Shared IR     : {} (AST -> IR1 -> fold/SCC/SAT -> S-exp round-trip)", ir::IR_VERSION));
    out_line("  Domain kits   : app/web, game, mesh/CAD (Sculta-Pipe .3mf/.step/.svg), video (.gif/.wav)");
    Ok(())
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() { "output".into() } else { trimmed }
}
