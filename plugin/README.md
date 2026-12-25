# ALEPH Universal AI-Agent Plugin (`v0.7.0`)

One `1.456 MB` (`1.388 MiB`) zero-dependency binary gives **every** major AI agent framework native access to sound parallel formal verification, `@ALEPH-CERT-1` proof certificates, 12 stdlib domains, 6 production codegen targets (`c`, `rust`, binary `wasm`, `wat`, `python`, `ts`), pure-Rust Math & Logic/SAT engines, Universal `IR1`, AST-lossless `@ALC1` compression, semantic necessity pruning, agent refinement/fuzz/search tools (**19 MCP tools**), and watertight Sculta-Pipe 3D CAD.

## Quick Install
```bash
bash plugin/adapters/install.sh
```
Installs `aleph` to `~/.local/bin/aleph` and the portable Agent Skill to `~/.agents/skills/aleph/SKILL.md`.

## Integration Matrix

| Agent / Framework | How to Connect | Ready-to-Use File |
|---|---|---|
| **Claude Desktop** | MCP stdio | [mcp/claude_desktop_config.json](mcp/claude_desktop_config.json) |
| **Claude Code** | Root plugin manifest / MCP | [../.claude-plugin/plugin.json](../.claude-plugin/plugin.json), [../.mcp.json](../.mcp.json) |
| **Cursor** | MCP stdio | [mcp/cursor_mcp.json](mcp/cursor_mcp.json) |
| **VS Code Copilot** | MCP stdio | [mcp/vscode_mcp.json](mcp/vscode_mcp.json) |
| **Windsurf / Cline / Zed / Continue** | MCP stdio (`command: "aleph", args: ["mcp"]`) | [mcp/claude_desktop_config.json](mcp/claude_desktop_config.json) |
| **Antigravity / Codex / Agent Skills** | Portable `SKILL.md` | [skill/SKILL.md](skill/SKILL.md) |
| **OpenAI / OpenRouter / Groq / vLLM / Ollama** | Function calling tools JSON | [schemas/openai_tools.json](schemas/openai_tools.json) |
| **Anthropic Messages API** | `tools` JSON | [schemas/anthropic_tools.json](schemas/anthropic_tools.json) |
| **Google Gemini API** | `functionDeclarations` JSON | [schemas/gemini_tools.json](schemas/gemini_tools.json) |
| **GPT Actions / LangChain / CrewAI / n8n / HTTP** | OpenAPI 3.1 REST bridge | [schemas/openapi.json](schemas/openapi.json) + `python3 plugin/adapters/aleph_plugin.py serve --port 8765` |
| **Python Scripts / Custom Agents** | Zero-dep stdlib adapter | [adapters/aleph_plugin.py](adapters/aleph_plugin.py) |

## One-Line Python Usage
```python
from plugin.adapters.aleph_plugin import AlephClient
aleph = AlephClient()
print(aleph.call_tool("aleph_math", {"op": "factor", "args": ["360"]}))
print(aleph.call_tool("aleph_logic", {"op": "sat", "formula": "(a | b) & !a"}))
```

## Keeping Schemas Synchronized
All provider schemas in `plugin/schemas/` are generated directly from the `aleph` binary:
```bash
python3 plugin/adapters/generate_schemas.py
```
