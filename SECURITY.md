# Security Policy

## Reporting a Vulnerability
Please report security issues privately via GitHub Security Advisories (do **not** open public issues with exploit details or credentials).

## Scope & Security Notes
- **API Keys:** Never commit OpenRouter or other API keys. `bench/ai_feedback_loop.py` reads `OPENROUTER_API_KEY` solely from environment variables.
- **Educational Crypto:** `src/math/applied.rs` includes textbook `u64` RSA and Diffie-Hellman helpers strictly for mathematical education. They are **not** constant-time and must **not** be used for production security.
- **VM & Sandboxing:** The ALEPH bytecode VM enforces a configurable step budget (`ALEPH_MAX_STEPS`, default `10,000,000`), a `16 MB` string concatenation cap, and a `100,000`-element list cap. `aleph_build` sandboxes `out_dir` inside `ALEPH_BUILD_ROOT` (default: cwd), rejects `..` traversal and symlink escapes, and refuses to overwrite existing files unless `overwrite: true` is passed.
- **MCP Server Resilience:** `aleph mcp` compiles without `panic = "abort"`, wraps tool dispatch in `catch_unwind`, enforces parser/JSON nesting depth caps (`64`/`256`), and handles invalid JSON-RPC batches and overflow numbers cleanly.
- **HTTP Bridge:** `plugin/adapters/aleph_plugin.py serve` binds to `127.0.0.1` by default and enforces `Host` allowlisting (DNS rebinding mitigation), same-origin `Origin` checks, `Content-Type: application/json`, a `2 MB` body cap, and Bearer token authentication (random CSPRNG token printed to stderr unless `--token`/`ALEPH_HTTP_TOKEN` or `--allow-unauthenticated` is supplied).
- **HTML Emitters:** `web`, `game`, `mesh3d`, and `video` HTML emitters escape JS literals (`<`, `>`, quotes, newlines, line separators), validate CSS colors against a strict hex/named allowlist, restrict `slider` `bind` to declared state identifiers, and restrict `btn` `on_click` to declared actions.
