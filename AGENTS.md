# Assay Agent Rules

Production runtime is a Rust workspace (`crates/*`, `apps/assay`). The React 19 / TypeScript frontend in `web/` builds both the standalone SPA (`web/dist/`) and the self-contained single-file MCP App (`web/dist-mcp/index.html`), embedded into the native binary at compile time.

## Verification Gates

- Run `make check` before finishing (ESLint `--max-warnings=0`, frontend design-token/storage/MCP-bundle invariants, Vitest unit tests, `tsc -b`, dual web builds, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --all-targets`, and `tests/test_repo_invariants.py`).
- Run `make test-browser` whenever changing GUI, narrow-viewport layout, or MCP App bridge behavior.

## Architecture & Open-Source Boundaries

- **Strict decoupling**: Never hardcode private company domains, internal service names, ticket prefixes, or machine-local paths anywhere in this repository. All external log fetchers, inference target resolvers, and translation endpoints must be configured via external commands or standard HTTP settings in user-local `config.toml`.
- **Credential safety**: Configuration only references environment variable names (`api_key_env`) or executable credential commands (`credential_command`). Never persist plaintext secrets in SQLite, JSON, or logs.
- **Shared kernel**: CLI, HTTP/SSE server, and stdio MCP server must share `assay-core`, `assay-store`, `assay-replay`, and `assay-translate`.
- **Non-blocking background translation**: Candidate creation and replay commands must persist immediately and trigger translation asynchronously without blocking the caller; translations are cached in SQLite by hunk content hash.
- **Narrow-viewport first**: Side-panel widths (`< 640px`) must render a single-row compact header, unified prompt & tool-schema block diff with CJK character-level highlighting and default-expanded original text, left-gutter `+` inline review comments wired to MCP App `updateModelContext`, and a compact scrollable Runs dock (Matrix above Batches) paired with live output without horizontal overflow.
- **Changelog hygiene**: Record user-visible changes under `## [Unreleased]` in `CHANGELOG.md`.
