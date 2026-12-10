# Assay

**Prove the prompt before shipping the code.** A single-binary Rust workbench and native MCP App for LLM request replay, background-translated prompt diff review, and pure multi-turn tool continuation.

[![CI status](https://github.com/yiminspace/assay/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/yiminspace/assay/actions/workflows/ci.yml?query=branch%3Amain+event%3Apush)
[![Native Rust](https://img.shields.io/badge/Rust-native-2563eb)](Cargo.toml)
[![MCP App](https://img.shields.io/badge/MCP-Native%20App-3fb950)](crates/assay-server/src/mcp.rs)
[![MIT license](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[Website](https://yiminspace.github.io/assay/) · [Quickstart](#quickstart) · [Architecture](#architecture) · [MCP App Plugin](#mcp-app) · [Continuation](#continuation) · [Providers](#providers) · [简体中文](README.zh-CN.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/gui-diff-light.png">
  <img src="site/assets/gui-diff-dark.png" alt="Assay wide bilingual prompt and tool-schema diff workbench in Voyage GitHub theme">
</picture>

## Highlights

- **Single Binary, Shared Kernel**: CLI (`assay`), local HTTP/SSE workbench (`assay gui`), and native stdio MCP App server (`assay mcp`) compile into one binary sharing the same Rust core and SQLite WAL database.
- **Native MCP App (Zero iframe Proxy)**: Embeds directly into MCP Apps hosts such as Antigravity side panels with conversation-scoped experiment tabs, automatic theme syncing, and multi-hunk inline review comments accumulated into chat context via `updateModelContext`.
- **Non-Blocking Cached Translation**: Creating a candidate returns immediately; a detached background worker translates only changed hunks and caches them by content hash in SQLite.
- **Pure Multi-Turn Tool Continuation**: Replay tool-calling turns safely without executing business side effects, supporting both OpenAI Responses and Chat Completions with `parent_run_id` chains and explicit assertions.
- **Decoupled Provider Contracts**: Zero hardcoded vendor domains or plaintext secrets. Connect any external log system, dynamic inference target resolver, or translation LLM via `~/.config/assay/config.toml` ([examples/config.example.toml](examples/config.example.toml)).

<a id="architecture"></a>

## Architecture

Assay follows a **Shared Kernel + Single Binary + Three Surfaces** design. The React 19 (`@yiminlab/voyage` GitHub theme) frontend builds into two bundles embedded directly at Rust compile time:

```text
                ┌──────────────────┐
                │   apps/assay     │  Single binary (CLI / HTTP+SSE / MCP stdio / translate-worker)
                └────────┬─────────┘
                         │
        ┌────────────────┼────────────────┐
        ▼                ▼                ▼
  assay-replay    assay-translate    assay-server
 (Replay/Continue) (Async Hunk Cache) (HTTP/SSE + MCP)
        │                │            ▲         ▲
        └────────┬───────┘            │         │ Compile-time embedded
                 ▼                    │         │
            assay-store          web/dist   web/dist-mcp
          (SQLite WAL DB)        (Web SPA)  (Single-File MCP App)
                 │
                 ▼
            assay-core
   (Models, Diff, Assertions, Config)
```

| Layer | Path | Responsibility |
| --- | --- | --- |
| Domain core | [crates/assay-core](crates/assay-core/src/lib.rs) | Experiment/candidate/scenario/run/review models, prompt & multi-line tool-schema diffing (`parent_id` chains), assertion evaluation, and `config.toml` schema. |
| Persistence | [crates/assay-store](crates/assay-store/src/lib.rs) | SQLite WAL storage for experiments, conversation pinning, runs, inline reviews, and content-hash translation cache. |
| Replay engine | [crates/assay-replay](crates/assay-replay/src/lib.rs) | OpenAI Responses & Chat Completions replay, protocol-aware tool continuation splicing, and external source/target command execution. |
| Translation | [crates/assay-translate](crates/assay-translate/src/lib.rs) | Non-blocking background worker translating changed hunks with validation and hash-based caching. |
| Servers | [crates/assay-server](crates/assay-server/src/lib.rs) | Loopback Axum HTTP + SSE server (`include_dir!`) and stdio JSON-RPC 2.0 MCP App server (`include_str!`). |
| Frontend | [web/src/lib/transport.ts](web/src/lib/transport.ts) | Unified `AssayTransport` switching at build time between `HttpTransport` (SPA) and `McpAppTransport` (`@modelcontextprotocol/ext-apps`). |

<a id="mcp-app"></a>

## Native MCP App Plugin & Agent Skill Loop

Assay keeps heavy write/replay operations in the CLI and exposes a minimal surface to MCP hosts so model tool context stays clean:

1. **Plugin Registration**: An Antigravity / MCP Apps plugin registers `assay mcp` via stdio (`mcp_config.json`):
   ```json
   {
     "mcpServers": {
       "assay": {
         "command": "assay",
         "args": ["mcp"]
       }
     }
   }
   ```
2. **Protocol Split ([crates/assay-server/src/mcp.rs](crates/assay-server/src/mcp.rs))**:
   - **UI Resource**: Serves `ui://assay/app.html` (`mimeType: "text/html;profile=mcp-app"`) from the self-contained single-file bundle (`web/dist-mcp/index.html`) with zero external network dependencies.
   - **1 Model-Facing Tool**: `open_assay(experiment_id, conversation_id, tab)` pins the experiment to the current conversation, strips bulky raw request/response blobs from initial `structuredContent`, and declares `com.google.antigravity/ui` entrypoints (`aux_pane` and `global`).
   - **7 App-Only Tools (`_meta.ui.visibility: ["app"]`)**: `assay_get_state`, `assay_get_experiment`, `assay_get_run`, `assay_retry_translation`, `assay_save_review`, `assay_delete_review`, and `assay_unpin_experiment` allow the side-panel UI to read/write local SQLite directly without polluting model context.
3. **Closed Review Loop with the Agent Skill ([skills/assay/SKILL.md](skills/assay/SKILL.md))**:
   - **Step 1**: Agent runs `assay import` / `assay candidate create` / `assay run` in the terminal (returning immediately while translations warm up in the background).
   - **Step 2**: Agent calls `open_assay(experiment_id, conversation_id)` to pin the experiment to the active chat and open the side panel.
   - **Step 3**: You inspect CJK-highlighted bilingual diffs and click `+` in the left gutter to leave inline review comments across multiple hunks.
   - **Step 4**: Comments accumulate via `app.updateModelContext(...)` into the active chat context with exact experiment/candidate/hunk quotes, ready for the agent's next revision.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/mcp-panel-light.png">
  <img src="site/assets/mcp-panel-dark.png" width="390" alt="Assay narrow-viewport MCP App side panel showing unified CJK-highlighted diff and inline review">
</picture>

<a id="continuation"></a>

## Pure Multi-Turn Tool Continuation

Assay **never executes real business tools** during replay—recorded `tool_call` outputs are evidence only. To test how a prompt behaves on subsequent turns after tool results arrive, use `assay continue`:

```bash
assay continue <exp_id> <parent_run_id> \
  --tool-results results.json \
  [--context-patch patch.json] \
  --rationale "tool_result: total=$680.00, delivered=12d ago" \
  --assert-tool-called request_manager_approval \
  --assert-tool-not-called issue_refund
```

Under the hood, `build_continuation_request` ([crates/assay-replay/src/lib.rs](crates/assay-replay/src/lib.rs)) loads the parent run's `request_json` and `response_json` and splices the next turn according to the protocol:

- **Responses API**: Appends `parent_response.output` items plus each supplied result normalized as `{"type": "function_call_output", "call_id": "...", "output": "..."}` onto `request.input`.
- **Chat Completions API**: Appends `parent_response.choices[0].message` plus each result as `{"role": "tool", "tool_call_id": "...", "content": "..."}` onto `request.messages`.
- **Optional `--context-patch`**: Merges top-level overrides (such as `temperature`, `tool_choice`, or dynamic state) into the continuation request body.
- **Arbitrary-Depth Chaining**: Every continuation is saved as a full `RunRecord` linked via `parent_run_id`, allowing `Turn 1 → Turn 2 → Turn 3` chains visualized in the Runs matrix and clickable turn timeline.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/gui-runs-light.png">
  <img src="site/assets/gui-runs-dark.png" alt="Assay Runs view with scenario-by-candidate pass-rate matrix and 3-turn clickable continuation timeline">
</picture>

<a id="providers"></a>

## Decoupled Provider Configuration

Assay connects to external log systems, inference gateways, and translation LLMs exclusively through user-local `~/.config/assay/config.toml` (see [examples/config.example.toml](examples/config.example.toml)). Credentials are only referenced via `api_key_env` or `credential_command`—never stored in plaintext.

```toml
[sources.custom-logs]
url_patterns = ["https://logs.example.com/*"]
fetch_command = ["my-log-cli", "get", "{ref}", "--profile", "{profile}", "--format", "json"]
link_command = ["my-log-cli", "link", "--profile", "{profile}", "--log-id", "{log_id}"]
session_link_command = ["my-log-cli", "link", "--profile", "{profile}", "--session", "{session_id}"]
session_header = "x-trace-session-id"
default_replay_session_id = "00000000-0000-4000-8000-000000000000"

[targets.dynamic-dev]
# Prints JSON: {"base_url": "...", "api_key": "...", "headers": {...}}
resolve_command = ["/usr/local/bin/my-env-helper", "resolve", "--env", "dev", "--json"]
observe_source = "custom-logs"
observe_profile = "dev"
timeout_seconds = 120
```

When linked together:
1. `assay import <log-url-or-id>` matches `url_patterns` (or the default source), invokes `fetch_command`, and normalizes the emitted JSON into SQLite.
2. `assay run <exp_id> --target dynamic-dev` invokes `resolve_command` for fresh endpoint/credentials, automatically injects `session_header` from `observe_source` so replay traffic stays grouped separately, and calls `link_command` / `session_link_command` to store a clickable `observer_url` on every run.

<a id="quickstart"></a>

## Quickstart

Install the native single binary on macOS or Linux (`arm64` / `x86_64`) without needing Rust or Node.js:

```sh
curl -fsSL https://yiminspace.github.io/assay/install.sh | sh
```

The installer places `assay` in `~/.local/bin` and enables background / explicit `assay update` upgrades from GitHub Releases. See [docs/install.md](docs/install.md) for pinned versions, checksums, and release automation.

To build and install from source instead:

```bash
make install-web && make build
make check
make install
```

### Core Commands

```bash
# Quick single-shot replay from a local JSON file or configured external source
assay replay request.json --target openai --body-set temperature=0 --dry-run

# Import a baseline request into a conversation-scoped experiment
assay import request.json --title "Refine refund guard" --conversation-id <id>

# Create a chained candidate revision (triggers non-blocking background translation)
assay candidate create <exp_id> --parent <v1_id> --label v2 \
  --instructions-file prompt.txt --rationale "Require lookup before refund"

# Run candidate evaluation & multi-turn tool continuation
assay run <exp_id> --candidate v2 --target openai
assay continue <exp_id> <run_id> --tool-results results.json --context-patch patch.json

# Launch local browser GUI or stdio MCP App server
assay gui
assay mcp
```

### Interactive Showcase Demo & Development

```bash
# Launch assay gui preloaded with a rich synthetic showcase dataset (3 experiments, 3-turn chain)
python3 scripts/site_screenshots.py --serve

# Run Playwright browser, visual geometry, and MCP App bridge verification
make test-browser

# Hot-override MCP App HTML without recompiling Rust during UI iteration
ASSAY_MCP_APP_HTML="$PWD/web/dist-mcp/index.html" assay mcp
```

## Agent Skills

Generic bilingual agent instructions live at [skills/assay/SKILL.md](skills/assay/SKILL.md) and [skills/assay/SKILL.zh-CN.md](skills/assay/SKILL.zh-CN.md).

## License

[MIT](LICENSE)
