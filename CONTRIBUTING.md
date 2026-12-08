# Contributing to Assay

Thank you for your interest in contributing to Assay.

## Development Setup

- Rust toolchain (`1.89+`, `rustfmt`, `clippy`)
- Node.js (`22+`) and npm
- Python (`3.11+`) with `pytest` and `playwright` for browser verification

## Workflow

1. Install frontend dependencies: `make install-web`
2. Build web bundles and Rust binary: `make build`
3. Run all verification gates: `make check`
4. Run browser and MCP bridge checks when touching UI: `make test-browser`

## Commit & Pull Request Conventions

- Use Conventional Commits (`feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`).
- Never commit real credentials, local databases, private URLs, or proprietary prompt data.
- Add an entry under `## [Unreleased]` in `CHANGELOG.md` for user-visible changes.
