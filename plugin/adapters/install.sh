#!/usr/bin/env bash
# Universal installer for the ALEPH v0.6.0 AI-Agent Plugin.
# Builds `aleph` (if needed), installs it to ~/.local/bin/aleph, and prints
# exact copy-paste MCP snippets (or installs the Agent Skill into ~/.agents/skills/aleph).
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN_DST="${HOME}/.local/bin/aleph"
SKILL_DST="${HOME}/.agents/skills/aleph"

if [[ ! -x "${REPO_DIR}/target/release/aleph" ]]; then
  echo "Building ALEPH release binary (~1.23 MB, zero external deps)..."
  (cd "${REPO_DIR}" && cargo build --release)
fi

mkdir -p "$(dirname "${BIN_DST}")"
cp "${REPO_DIR}/target/release/aleph" "${BIN_DST}"
chmod +x "${BIN_DST}"
echo "Installed binary -> ${BIN_DST} ($(du -h "${BIN_DST}" | cut -f1))"

mkdir -p "${SKILL_DST}"
cp "${REPO_DIR}/plugin/skill/SKILL.md" "${SKILL_DST}/SKILL.md"
echo "Installed Agent Skill -> ${SKILL_DST}/SKILL.md"

cat <<EOF

MCP config snippet (Claude Desktop / Cursor / Windsurf / Cline / Zed / VS Code):
{
  "mcpServers": {
    "aleph": {
      "command": "${BIN_DST}",
      "args": ["mcp"]
    }
  }
}

Test MCP server:
  printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | ${BIN_DST} mcp

Optional HTTP/OpenAPI 3.1 server for GPT Actions / LangChain / CrewAI:
  python3 "${REPO_DIR}/plugin/adapters/aleph_plugin.py" serve --port 8765
EOF
