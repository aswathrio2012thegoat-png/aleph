#!/usr/bin/env python3
"""
Universal Python Adapter & Zero-Dependency HTTP/OpenAPI Bridge for ALEPH v0.6.0.

Works with:
  - OpenAI / OpenRouter / Groq / Together / vLLM / Ollama function calling
  - Anthropic Claude Messages API tool_use
  - Google Gemini functionDeclarations
  - LangChain / CrewAI / AutoGen / custom Python agent loops
  - Any HTTP/REST agent or OpenAPI 3.1 client (`python3 aleph_plugin.py serve --port 8765`)

Requires only Python 3.9+ stdlib and the `aleph` binary (~1.23 MB decimal / 1.17 MiB, zero external deps).
"""

from __future__ import annotations

import argparse
import http.server
import json
import os
import pathlib
import shutil
import subprocess
import sys
from typing import Any

HERE = pathlib.Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent


def find_aleph_bin() -> str:
    env_bin = os.environ.get("ALEPH_BIN")
    if env_bin and pathlib.Path(env_bin).exists():
        return env_bin
    local = REPO_ROOT / "target" / "release" / "aleph"
    if local.exists():
        return str(local)
    on_path = shutil.which("aleph")
    if on_path:
        return on_path
    raise FileNotFoundError(
        "Could not locate `aleph` binary. Build with `cargo build --release` or set ALEPH_BIN."
    )


class AlephClient:
    """Thread-safe stateless JSON-RPC bridge calling `aleph mcp`."""

    def __init__(self, aleph_bin: str | None = None) -> None:
        self.aleph_bin = aleph_bin or find_aleph_bin()

    def rpc(self, method: str, params: dict[str, Any] | None = None, req_id: int = 1) -> dict[str, Any]:
        req: dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            req["params"] = params
        proc = subprocess.run(
            [self.aleph_bin, "mcp"],
            input=json.dumps(req) + "\n",
            capture_output=True,
            text=True,
            timeout=60,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"aleph mcp exited {proc.returncode}: {proc.stderr.strip()}")
        line = proc.stdout.strip().splitlines()
        if not line:
            raise RuntimeError(f"empty response from aleph mcp: {proc.stderr.strip()}")
        return json.loads(line[-1])

    def list_tools(self) -> list[dict[str, Any]]:
        proc = subprocess.run(
            [self.aleph_bin, "mcp", "--tools-json"],
            capture_output=True,
            text=True,
            timeout=15,
        )
        if proc.returncode != 0:
            raise RuntimeError(proc.stderr.strip())
        return json.loads(proc.stdout)

    def call_tool(self, name: str, arguments: dict[str, Any] | None = None) -> tuple[str, bool]:
        resp = self.rpc("tools/call", {"name": name, "arguments": arguments or {}})
        if "error" in resp:
            return str(resp["error"].get("message", resp["error"])), True
        res = resp.get("result", {})
        content = res.get("content", [])
        text = "\n".join(c.get("text", "") for c in content if c.get("type") == "text")
        return text, bool(res.get("isError", False))

    def openai_tools(self) -> list[dict[str, Any]]:
        return [
            {
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["inputSchema"],
                },
            }
            for t in self.list_tools()
        ]

    def anthropic_tools(self) -> list[dict[str, Any]]:
        return [
            {
                "name": t["name"],
                "description": t["description"],
                "input_schema": t["inputSchema"],
            }
            for t in self.list_tools()
        ]

    def gemini_tools(self) -> list[dict[str, Any]]:
        decls = []
        for t in self.list_tools():
            schema = _to_gemini_schema(t["inputSchema"])
            decls.append(
                {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": schema,
                }
            )
        return [{"functionDeclarations": decls}]

    def openapi_spec(self, server_url: str = "http://127.0.0.1:8765") -> dict[str, Any]:
        paths: dict[str, Any] = {
            "/health": {
                "get": {
                    "operationId": "health",
                    "summary": "Server health check",
                    "responses": {"200": {"description": "OK"}},
                }
            },
            "/tools": {
                "get": {
                    "operationId": "listTools",
                    "summary": "List available ALEPH MCP tools",
                    "responses": {"200": {"description": "Tool list"}},
                }
            },
        }
        for t in self.list_tools():
            paths[f"/tools/{t['name']}"] = {
                "post": {
                    "operationId": t["name"],
                    "summary": t["description"][:120],
                    "description": t["description"],
                    "requestBody": {
                        "required": True,
                        "content": {"application/json": {"schema": t["inputSchema"]}},
                    },
                    "responses": {
                        "200": {
                            "description": "Tool execution result",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "properties": {
                                            "ok": {"type": "boolean"},
                                            "output": {"type": "string"},
                                        },
                                    }
                                }
                            },
                        }
                    },
                }
            }
        return {
            "openapi": "3.1.0",
            "info": {
                "title": "ALEPH Universal AI-Agent Plugin API",
                "version": "0.6.0",
                "description": "REST/OpenAPI wrapper over ALEPH's pure-Rust MCP server (Math, Logic/SAT, sound formal proofs, IR1, @ALC1, Sculta-Pipe CAD, app/game/video builder).",
            },
            "servers": [{"url": server_url}],
            "paths": paths,
        }


def _to_gemini_schema(schema: dict[str, Any]) -> dict[str, Any]:
    out: dict[str, Any] = {}
    if "type" in schema:
        out["type"] = schema["type"].upper()
    if "description" in schema:
        out["description"] = schema["description"]
    if "properties" in schema:
        out["properties"] = {k: _to_gemini_schema(v) for k, v in schema["properties"].items()}
    if "items" in schema:
        out["items"] = _to_gemini_schema(schema["items"])
    if "required" in schema and schema["required"]:
        out["required"] = list(schema["required"])
    return out


def serve_http(
    client: AlephClient,
    host: str,
    port: int,
    token: str | None = None,
    allow_unauthenticated: bool = False,
) -> None:
    import hmac
    import secrets

    tool_names = {t["name"] for t in client.list_tools()}
    openapi = client.openapi_spec(f"http://{host}:{port}")
    max_body_bytes = 2 * 1024 * 1024
    auth_token = None if allow_unauthenticated else (token or os.environ.get("ALEPH_HTTP_TOKEN") or secrets.token_urlsafe(32))

    allowed_hosts = {
        f"127.0.0.1:{port}",
        f"localhost:{port}",
        f"[::1]:{port}",
        f"{host}:{port}",
    }
    allowed_origins = {
        f"http://127.0.0.1:{port}",
        f"http://localhost:{port}",
        f"http://[::1]:{port}",
        f"http://{host}:{port}",
    }

    class Handler(http.server.BaseHTTPRequestHandler):
        def _send_json(self, code: int, obj: Any) -> None:
            body = json.dumps(obj, indent=2).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("X-Content-Type-Options", "nosniff")
            self.end_headers()
            self.wfile.write(body)

        def _check_host_and_origin(self) -> bool:
            req_host = (self.headers.get("Host") or "").strip().lower()
            if req_host not in allowed_hosts:
                self._send_json(403, {"ok": False, "error": f"forbidden Host header: {req_host!r}"})
                return False
            origin = self.headers.get("Origin")
            if origin is not None and origin.strip().lower() not in allowed_origins:
                self._send_json(403, {"ok": False, "error": f"forbidden cross-origin request from {origin!r}"})
                return False
            return True

        def _check_auth(self) -> bool:
            if auth_token is None:
                return True
            header = self.headers.get("Authorization") or ""
            if not header.startswith("Bearer "):
                self._send_json(401, {"ok": False, "error": "missing Bearer token"})
                return False
            supplied = header[len("Bearer ") :].strip()
            if not hmac.compare_digest(supplied, auth_token):
                self._send_json(401, {"ok": False, "error": "invalid Bearer token"})
                return False
            return True

        def do_GET(self) -> None:  # noqa: N802
            if not self._check_host_and_origin():
                return
            if self.path == "/health":
                self._send_json(200, {"ok": True, "server": "aleph", "version": "0.6.0", "auth_required": auth_token is not None})
            elif self.path == "/tools":
                if not self._check_auth():
                    return
                self._send_json(200, {"tools": client.list_tools()})
            elif self.path == "/openapi.json":
                if not self._check_auth():
                    return
                self._send_json(200, openapi)
            else:
                self._send_json(404, {"ok": False, "error": f"not found: {self.path}"})

        def do_POST(self) -> None:  # noqa: N802
            if not self._check_host_and_origin():
                return
            if not self._check_auth():
                return
            ctype = (self.headers.get("Content-Type") or "").split(";", 1)[0].strip().lower()
            if ctype != "application/json":
                self._send_json(415, {"ok": False, "error": "Content-Type must be application/json"})
                return
            if not self.path.startswith("/tools/"):
                self._send_json(404, {"ok": False, "error": "use POST /tools/<tool_name>"})
                return
            name = self.path[len("/tools/") :]
            if name not in tool_names:
                self._send_json(404, {"ok": False, "error": f"unknown tool '{name}'"})
                return
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                self._send_json(400, {"ok": False, "error": "invalid Content-Length"})
                return
            if length < 0 or length > max_body_bytes:
                self._send_json(413, {"ok": False, "error": f"request body exceeds {max_body_bytes} bytes"})
                return
            raw = self.rfile.read(length) if length > 0 else b"{}"
            try:
                args = json.loads(raw.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as e:
                self._send_json(400, {"ok": False, "error": f"invalid JSON: {e}"})
                return
            if not isinstance(args, dict):
                self._send_json(400, {"ok": False, "error": "JSON body must be an object"})
                return
            output, is_err = client.call_tool(name, args)
            self._send_json(200 if not is_err else 422, {"ok": not is_err, "output": output})

        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[aleph-http] {fmt % args}\n")

    server = http.server.ThreadingHTTPServer((host, port), Handler)
    sys.stderr.write(f"ALEPH HTTP/OpenAPI server listening on http://{host}:{port} (OpenAPI: /openapi.json)\n")
    if auth_token is not None:
        sys.stderr.write(f"ALEPH HTTP Bearer token: {auth_token}\n")
    else:
        sys.stderr.write("WARNING: running HTTP server with --allow-unauthenticated (Host/Origin/Content-Type checks still active)\n")
    sys.stderr.flush()
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


def main() -> int:
    ap = argparse.ArgumentParser(description="ALEPH v0.6.0 Universal AI-Agent Plugin Adapter")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_call = sub.add_parser("call", help="Invoke an ALEPH MCP tool once")
    p_call.add_argument("tool", help="Tool name (e.g. aleph_math, aleph_logic, aleph_run)")
    p_call.add_argument("json_args", nargs="?", default="{}", help="JSON arguments object")

    p_serve = sub.add_parser("serve", help="Run zero-dep local HTTP/OpenAPI 3.1 server")
    p_serve.add_argument("--host", default="127.0.0.1", help="Bind host (default: 127.0.0.1)")
    p_serve.add_argument("--port", type=int, default=8765, help="Bind port (default: 8765)")
    p_serve.add_argument("--token", default=None, help="Bearer token (default: ALEPH_HTTP_TOKEN or random CSPRNG)")
    p_serve.add_argument("--allow-unauthenticated", action="store_true", help="Disable Bearer token auth (unsafe on shared hosts)")

    args = ap.parse_args()
    client = AlephClient()

    if args.cmd == "call":
        text, is_err = client.call_tool(args.tool, json.loads(args.json_args))
        print(text)
        return 1 if is_err else 0
    if args.cmd == "serve":
        serve_http(client, args.host, args.port, token=args.token, allow_unauthenticated=args.allow_unauthenticated)
        return 0
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
