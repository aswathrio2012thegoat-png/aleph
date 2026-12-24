# Contributing to ALEPH

Thank you for contributing to ALEPH! Every change should keep the core **zero-dependency**, **deterministic**, and **`< 10.00 MB`** in release builds.

## Engineering Principles
1. **Zero external Rust crates:** Keep `[dependencies]` empty in `Cargo.toml`.
2. **No fake implementations:** Every advertised math, logic, IR, CAD, or plugin capability must execute real code and have unit tests.
3. **Preserve compatibility:** All existing examples (`examples/*.al`) and Sculta-Pipe CAD exports must continue passing.
4. **Stay under 10 MB:** Run `aleph audit` after building `--release` and report binary size changes in PRs.
5. **Reproducible benchmarks:** Include script output and hardware context for performance claims.

## Local Workflow
```bash
cargo test
cargo build --release
./target/release/aleph audit
python3 plugin/adapters/generate_schemas.py
```

If you modify MCP tool definitions in `src/mcp.rs`, re-run `python3 plugin/adapters/generate_schemas.py` so `plugin/schemas/` stays synchronized.
