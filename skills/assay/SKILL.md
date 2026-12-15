---
name: assay
description: Replay LLM requests (Responses or Chat Completions), compare prompt candidates with cached translated diffs, run multi-turn tool continuations, and bind experiments to the native MCP App review panel.
---

# Assay

Use the installed `assay` CLI for all request replay, prompt diff, candidate evaluation, and review workflows. Run `assay --help` or `assay <subcommand> --help` to inspect exact flags.

## Core Workflow

1. **Quick Replay**: Replay a local request JSON or configured external source reference:
   ```bash
   assay replay <ref_or_file> [--source <name>] [--profile <profile>] [--target <target>] \
     [--header KEY=VAL] [--metadata KEY=VAL] [--body-set PATH=VAL] [--body-del PATH] \
     [--input-text "..."] [--conversation-id <conv_id>]
   ```
   Use `--dry-run` to inspect the constructed request body before spending tokens.

2. **Structured Prompt Experiments**:
   ```bash
   assay import <ref_or_file> --title "<short title>" [--conversation-id <conv_id>]
   assay candidate create <exp_id> --label v1 --instructions-file prompt.txt \
     [--target-file <path>] [--pr-url <github_pr_url>] [--hunk-file <KEY=PATH>] \
     --rationale "<concise rationale>"
   assay scenario create <exp_id> --label s1 --assert-tool-called <tool_name>
   assay run <exp_id> --candidate baseline --target <target>
   assay run <exp_id> --candidate v1 --target <target>
   ```
   Candidate creation returns immediately while changed hunks translate asynchronously in the background. When a single candidate spans multiple source files, pass `--pr-url` and repeatable `--hunk-file` mappings to enable GitHub-style per-file grouping and clickable `#diff-<sha256>` file anchors in the Diff UI.

3. **Tool Continuation**:
   ```bash
   assay continue <exp_id> <parent_run_id> --tool-results results.json [--context-patch patch.json] --rationale "<source of tool result>"
   ```
   Returned tool calls are recorded evidence and are never executed automatically.

4. **Bind to Side Panel (MCP App)**:
   When the `assay` MCP server is available, call `open_assay(experiment_id=<exp_id>, conversation_id=<current_conversation_id>)` after creating or updating an experiment so it opens directly in the user's side panel scoped to the current conversation.

## Guardrails

- Never fabricate tool results or claim real side effects from replayed tool calls.
- Never print or persist secret credential values; configure `api_key_env` or `credential_command` in `~/.config/assay/config.toml`.
- Keep candidate rationales concise (1–2 sentences) explaining the problem, expected change, and impact.
