.PHONY: check build build-mcp-ui install-mcp-ui test test-browser install-web install

# Canonical verification gate across frontend, Rust workspace, and open-source/repo invariants.
check:
	cd web && npm run lint && npm run test:unit && npx tsc -b && npm run build:all
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace --all-targets
	python3 -m unittest discover -s tests -p test_repo_invariants.py

# Build embedded SPA + single-file MCP App assets and native Rust CLI/workbench binary.
build:
	cd web && npm run build:all
	cargo build -p assay-cli

# Native Rust workspace test suite.
test:
	cargo test --workspace --all-targets

# Playwright browser, narrow/wide visual geometry, and MCP App bridge verification.
test-browser:
	cd web && npm run build:all
	cargo build -p assay-cli
	python3 -m pytest tests/test_gui_browser.py tests/test_gui_visual.py tests/test_mcp_app_bridge.py -q

# Build only the single-file MCP App frontend bundle.
build-mcp-ui:
	cd web && npx tsc -b && npm run build:mcp

# Atomically install the MCP App HTML for hot-reload without restarting the MCP plugin.
install-mcp-ui: build-mcp-ui
	mkdir -p ~/.local/share/assay
	tmp="$$HOME/.local/share/assay/mcp-app.html.new.$$$$" && cp web/dist-mcp/index.html "$$tmp" && mv "$$tmp" "$$HOME/.local/share/assay/mcp-app.html"

install-web:
	cd web && npm install

# Build release binary with embedded frontend, atomically install to ~/.local/bin/assay, and install git post-merge hook.
install:
	cd web && npm run build:all
	cargo build --release -p assay-cli
	./target/release/assay self-update --source "$(CURDIR)" --skip-build --force
	./target/release/assay self-update --source "$(CURDIR)" --install-hook
