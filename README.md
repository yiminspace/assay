# Assay

[中文说明](README.zh-CN.md)

**Assay** is a fast, single-binary Rust workbench and native MCP App for LLM request replay, prompt diff review (with non-blocking background translation), and run evaluation.

## Highlights

- **Single Binary, Shared Kernel**: CLI (`assay`), local HTTP/SSE workbench (`assay gui`), and native stdio MCP App server (`assay mcp`) share the same Rust core and SQLite WAL database.
- **Native MCP App (Zero iframe Proxy)**: Embeds directly in MCP Apps hosts (such as Antigravity side panels) with conversation-scoped experiment tabs, host theme syncing, and multi-hunk inline review comments accumulated into chat context via `updateModelContext`.
- **Narrow-Screen First Review UI**: Built with React 19 and `@yiminlab/voyage`. Under `640px`, renders a single-row header, CJK character-level unified diffs (with prompt & tool-schema hunks, per-hunk notes, and default-expanded original text), left-gutter `+` inline comments, and a compact scrollable Runs dock (Matrix above Batches) paired with live output auto-scrolled to the current replay turn.
- **Non-Blocking Pre-Translation**: Translates only changed hunks asynchronously in the background and caches translations by content hash in SQLite so reviews open instantly without stalling agent workflows.
- **Decoupled Provider Contracts**: Zero hardcoded vendor domains or private credentials. Connect any log system, inference target resolver, or translation LLM through `~/.config/assay/config.toml` (see [examples/config.example.toml](examples/config.example.toml)).

## Quick Start

```bash
# 1. Install frontend dependencies & build the native binary
make install-web
make build

# 2. Run all verification gates
make check

# 3. Install to ~/.local/bin/assay
make install
```

## Core Commands

```bash
# Quick single-shot replay from a local JSON file or configured external source
assay replay request.json --target openai --body-set temperature=0 --dry-run

# Import a baseline request into a structured experiment
assay import request.json --title "Refine tool-choice prompt" --conversation-id <id>

# Create a candidate prompt revision (triggers non-blocking background translation)
assay candidate create <exp_id> --label v1 --instructions-file prompt.txt --rationale "Clarify fallback rule"

# Run candidate evaluation & multi-turn tool continuation
assay run <exp_id> --candidate v1 --target openai
assay continue <exp_id> <run_id> --tool-results results.json --context-patch patch.json

# Launch local browser GUI or stdio MCP App server
assay gui
assay mcp
```

## Agent Skills

Generic bilingual skill instructions are included at [skills/assay/SKILL.md](skills/assay/SKILL.md) and [skills/assay/SKILL.zh-CN.md](skills/assay/SKILL.zh-CN.md).

## License

[MIT](LICENSE)
