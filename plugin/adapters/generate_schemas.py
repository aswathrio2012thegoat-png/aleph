#!/usr/bin/env python3
"""Generate provider-specific tool schemas straight from `aleph mcp --tools-json`."""

from __future__ import annotations

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from aleph_plugin import AlephClient  # noqa: E402

SCHEMA_DIR = HERE.parent / "schemas"


def main() -> int:
    SCHEMA_DIR.mkdir(parents=True, exist_ok=True)
    client = AlephClient()
    outputs = {
        "mcp_tools.json": client.list_tools(),
        "openai_tools.json": client.openai_tools(),
        "anthropic_tools.json": client.anthropic_tools(),
        "gemini_tools.json": client.gemini_tools(),
        "openapi.json": client.openapi_spec(),
    }
    for fname, data in outputs.items():
        path = SCHEMA_DIR / fname
        path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote {path} ({path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
