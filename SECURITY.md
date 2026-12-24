# Security Policy

## Reporting a Vulnerability
Please report security issues privately via GitHub Security Advisories (do **not** open public issues with exploit details or credentials).

## Scope & Security Notes
- **API Keys:** Never commit OpenRouter or other API keys. `bench/ai_feedback_loop.py` reads `OPENROUTER_API_KEY` solely from environment variables.
- **Educational Crypto:** `src/math/applied.rs` includes textbook `u64` RSA and Diffie-Hellman helpers strictly for mathematical education. They are **not** constant-time and must **not** be used for production security.
- **VM & Sandboxing:** The ALEPH bytecode VM enforces a step budget (2,000,000 instructions), and `aleph_build` writes files strictly to the caller-specified `out_dir`. Review untrusted `out_dir` paths when exposing `aleph mcp` or the HTTP bridge to remote agents.
- **HTTP Bridge:** `plugin/adapters/aleph_plugin.py serve` binds to `127.0.0.1` by default without authentication; do not expose it directly to the public internet without authentication and sandboxing.
