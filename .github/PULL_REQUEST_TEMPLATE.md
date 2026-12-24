## Summary
<!-- Briefly describe what changed and why. -->

## Checklist
- [ ] Zero external Rust crates added (`Cargo.toml` `[dependencies]` stays empty)
- [ ] `cargo test` passes
- [ ] `cargo build --release && ./target/release/aleph audit` stays `< 10.00 MB`
- [ ] Binary size before -> after: `___ KB -> ___ KB`
- [ ] Updated `plugin/schemas/` via `python3 plugin/adapters/generate_schemas.py` if MCP tools changed
- [ ] No API keys or secrets committed
