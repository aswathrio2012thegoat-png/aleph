# MCP Server & Universal Agent Plugin (`docs/MCP_PLUGIN.md`)

`aleph mcp` implements the **Model Context Protocol (MCP)** over stdio using newline-delimited JSON-RPC 2.0 (supporting protocol versions `2024-11-05` and `2025-03-26`) with **zero external dependencies**.

## Exposed Capabilities (`v0.7.0`)
- **19 Tools** (`tools/list`, `tools/call`):
  - **Verification & Refinement:** `aleph_check` (optional `json: true`), `aleph_prove` (optional `json: true`), `aleph_infer`, `aleph_cert` (emit/verify `@ALEPH-CERT-1`), `aleph_refine`, `aleph_fuzz`.
  - **Codegen & Execution:** `aleph_emit` (`c`, `rust`, binary `wasm`, `wat`, `python`, `ts`), `aleph_run`, `aleph_distill`, `aleph_ir`, `aleph_pack`, `aleph_unpack`.
  - **Engines, Stdlib & Project:** `aleph_math`, `aleph_logic`, `aleph_stdlib`, `aleph_search` (sandboxed to `ALEPH_FS_ROOT`), `aleph_cad_inspect`, `aleph_build` (sandboxed to `ALEPH_BUILD_ROOT`, `overwrite: false` by default), `aleph_audit`.
- **3 Resources** (`resources/list`, `resources/read`): `aleph://spec/language`, `aleph://spec/ir1`, `aleph://audit`.
- **2 Prompts** (`prompts/list`, `prompts/get`): `aleph_write_verified`, `aleph_cad_design`.
- **Hardening:** `catch_unwind` crash isolation, JSON-RPC 2.0 batch & notification-with-id compliance, `MAX_JSON_DEPTH = 256`, `MAX_PARSE_DEPTH = 64`, overflow number rejection.

## Example JSON-RPC Session
```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"aleph_emit","arguments":{"target":"wasm","code":"fn sq(x: int[0..100]) -> int { x * x }"}}}' \
  | ./target/release/aleph mcp
```

## Non-MCP Agents (OpenAI, Anthropic, Gemini, HTTP/OpenAPI)
- Use pre-generated 19-tool schemas in [../plugin/schemas/](../plugin/schemas/) (`openai_tools.json`, `anthropic_tools.json`, `gemini_tools.json`, `openapi.json`).
- Start the zero-dependency REST/OpenAPI 3.1 server (prints a CSPRNG Bearer token to `stderr`, validates `Host`, `Origin`, and `Content-Type: application/json`):
  ```bash
  python3 plugin/adapters/aleph_plugin.py serve --port 8765
  ```
- Inspect live schema at `http://127.0.0.1:8765/openapi.json` (with `Authorization: Bearer <token>`) and call tools via `POST /tools/<tool_name>`. Pass `--token` / `ALEPH_HTTP_TOKEN` to pin a token, or `--allow-unauthenticated` only on trusted isolated hosts.
