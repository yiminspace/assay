# Changelog

All notable changes to Assay will be documented in this file.

## [Unreleased]

### Added
- Initial Rust workspace (`assay-core`, `assay-store`, `assay-replay`, `assay-translate`, `assay-server`, `apps/assay`) with SQLite WAL persistence.
- Decoupled provider configuration (`config.toml`) for external log sources, target resolvers, and translation LLMs.
- Unified OpenAI Responses & Chat Completions replay, multi-candidate experiments, tool-call continuations, and explicit assertion checks.
- Non-blocking background hunk translation with SQLite content-hash caching and strict validation.
- React 19 + `@yiminlab/voyage` frontend built as both standalone SPA (`web/dist/`) and zero-iframe self-contained MCP App (`web/dist-mcp/index.html`).
- Narrow-viewport review mode with prompt & tool-schema CJK character-level unified diff (default-expanded original, per-hunk notes/links), left-gutter `+` inline review comments via MCP App `updateModelContext`, and a unified Runs view (wide left rail / narrow compact scrollable Matrix-above-Batches dock with copyable log links and multi-turn continuation drill-down).
- Full verification gates: ESLint, design-token/storage/MCP-bundle invariants, Vitest, Rust fmt/clippy/test, open-source anti-leak invariants, and Playwright visual + MCP bridge regression tests.
- Voyage `github` theme across SPA, MCP App, and bilingual Landing Page (`site/index.html`, `site/zh.html`), paired with the Diff Hunk brand mark (`favicon.svg` + wide topbar icon) and GitHub Pages deployment workflow.
- Wide desktop Runs view upgrade: scenario-by-candidate pass-rate matrix table and clickable recursive multi-turn continuation timeline (`Turn 1 → Turn 2 → Turn 3...`).
- Rich synthetic showcase dataset & automated Playwright screenshot/social-card generator (`scripts/site_screenshots.py`, supporting `--serve`) plus offline README/site link verification (`scripts/check_presentation.py`).
- Comprehensive bilingual `README.md` / `README.zh-CN.md` architecture, native MCP App plugin loop, multi-turn continuation, and decoupled provider contract documentation.
- Native macOS Apple Silicon (`arm64`) release automation (`.github/workflows/release.yml`), one-line `install.sh` published via GitHub Pages, offline archive verification scripts, and managed GitHub Releases self-updater (`assay update` with background check and next-launch activation).
- Conversation-level aggregated Diff view (`全部改动`) grouping all experiments in the current conversation onto a single page, separating ad-hoc `replay` runs into a collapsible section, and adding clickable per-experiment run summary pills (`→`) to jump directly to that experiment's Runs view.
- Explicit separation between promotable code changes (`candidate create --target-file <path>`, `kind="change"`) and temporary test/scenario overrides (`assay replay` marked `kind="replay"`, plus `scenario create --body-set`, `--body-del`, and `--instructions-replace OLD=>NEW` applied only at run time without polluting candidate diffs).
- Candidate Tree navigation in the top switcher dropdown and desktop sidebar built from `parent_id`, with persisted per-experiment adoption status (`待落码` / `已放弃`), one-click adopt/discard/restore actions in UI, HTTP (`/api/experiments/{id}/adoption`), MCP (`assay_set_adoption`), and CLI (`assay candidate adopt|discard|restore`).
- Topbar one-click `收起全部原文` / `展开全部原文` toggle in Diff views (both single-experiment and aggregated `全部改动`), coordinating with per-hunk `收起原文` / `展开原文` controls across narrow and wide layouts.
- GitHub-style per-file diff grouping and clickable PR/file anchor links: `candidate create --pr-url <URL>` and repeatable `--hunk-file <KEY=PATH>` resolve deterministic GitHub PR file diff anchors (`.../pull/<num>/changes#diff-<sha256>`) on both `target_file` and individual hunks, automatically rendering collapsible per-file group headers and compact file quick-jump navigation bars in single-candidate multi-file diffs and aggregated `全部改动` views.
- First-class translated diff hunks for textual message and tool-output `body_set` edits (`input.<idx>.*` in Responses API and `messages.<idx>.*` in Chat Completions), automatically resolving tool names from matching `function_call` / `tool_calls` entries and avoiding duplicate hunks for Chat system messages.
- First-class `--no-change` reverted/unchanged candidates (`assay candidate create --no-change`, auto-inheriting prior `target_file`/`pr_url`) and always-visible candidate tab strips in Diff views, displaying clear `无改动` / `无需落码` badges and baseline-unchanged state cards while keeping earlier revisions inspectable via tabs.
- Conversation-aligned missing version placeholder tabs (`v2 空`) in Diff and aggregated `全部改动` views when sibling experiments in the same conversation advance to newer `vN` revisions, allowing reviewers to click the missing version tab to inspect its empty state.
- Disk-first MCP App HTML hot-reload (`ASSAY_MCP_APP_HTML` → `<data_dir>/mcp-app.html` when newer than the running binary → embedded fallback), `Makefile` `build-mcp-ui` / `install-mcp-ui` atomic install targets, and synchronized `mcp-app.html` install/cleanup in `assay self-update` (including `--rollback`).
- Native `/v1/decisions` protocol support (`ApiKind::Decisions`) across `assay-core`, `assay-replay`, and `RunsView`: imports decision logs/requests, diffs question instructions, replays non-streaming decision calls, extracts structured choice/probability/confidence summaries, and renders inline probability bars alongside full `Request / Response JSON`.
- Default net-vs-baseline diff (`baseline_diff`) with one-click toggle to incremental `基于 <parent>` diff on chained candidates, default single-card merged word-level inline diff with automatic untouched-context trimming (`……` + expand) and one-click `合并词级 | 上下分块` toggle, automatic folding of Pydantic/JSON Schema metadata noise hunks (`title`, boolean `additionalProperties`, wrapper `$ref`), GitHub-style `已查看` (Viewed) checkboxes with review progress bar and auto-collapse, unified overview top controls, multi-experiment Runs quick-switcher bar, and refined Assay 2.0 card/pill theme polish.

### Fixed
- Support `parent_id` candidate chains for both incremental diffing (`build_candidate_diff_view_against`) and replay patch inheritance (`resolve_candidate_base_request`), showing a `基于 <parent>` badge in the diff header so harness setup candidates can be separated from pure code diffs.
- Line-diff multi-line tool schema fields (such as long tool `description` values) into focused hunks instead of dumping the entire field into one oversized hunk.
- Retry identical `before`/`after` hunk translations with two independent LLM requests and propagate retry errors instead of caching identical broken translations as `ready`.
- Synchronize standalone browser URL query parameters (`?experiment=<id>&tab=runs&candidate=<id>`) with active experiment/tab/candidate selection (defaulting to the latest candidate) and support `popstate` browser navigation.
- Normalize trailing newlines in prompt and tool line-diffs to prevent spurious last-line delete/insert pairs on appended sections, and prefer new `# Heading` titles inside added hunks.
- Suppress word-level `<mark>` highlights on pure addition/deletion diff blocks and clamp oversized hunks (>14 lines or >1400 chars) with an inline expand/collapse toggle.
- Split long single-line or multi-sentence hunks along English sentence-diff boundaries before translation so shared prose is translated once and reused identically on both sides, eliminating cross-side drift and hallucinated clauses.
- Remove shared-process `last_conversation_id` fallback in `McpServer::tool_get_state` so concurrent IDE conversations sharing one `assay mcp` process never hijack another conversation's side panel.
- Default MCP App `open_assay` updates and experiment switches to the current `adopted_candidate_id` (`待落码`) instead of staying pinned on an older previously viewed candidate.
- Prefer per-hunk note links over candidate-level `rationale` links in Diff hunk headers (and tighten prompt-hunk fallback matching so unrelated tool/code links are not attached to prompt hunks).
- Tokenize punctuation separately from words (while keeping backtick code spans atomic and smoothing single-char islands) in `compute_inline_segments` so pure clause insertions after a word (e.g. `executor` → `executor, ...`) no longer highlight the unchanged word as deleted.
- Submit inline Diff review comments on `Enter` (ignoring IME composition) and insert newlines on `Shift+Enter`, preserving multi-line breaks in rendered comment items.
- Use token-weighted LCS and whitespace-island cleanup for inline diffs (both frontend merged/split views and Rust `compute_inline_segments`) so unchanged English phrases are never broken up by equal-weight matches against isolated spaces.
- Fix UTF-8 char-boundary panic in `assay-translate` sentence splitting when a multi-byte character (such as `“` or non-ASCII whitespace) precedes a period, persist translated batches progressively in hunk order, and drain concurrently queued pending hunks before releasing the per-experiment translation lock.
