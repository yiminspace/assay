# Install and upgrade Assay

Supported release artifacts: macOS 11+ Apple Silicon (`arm64`).
Intel macOS and Linux users can build from source via `make install-web && make install`; on Windows, build manually (`cd web && npm install && npm run build:all && cd .. && cargo build --release -p assay-cli`) or use WSL.

## Native binary (no Rust or Node toolchain)

Install or upgrade to the latest stable release with one command:

```sh
curl -fsSL https://yiminspace.github.io/assay/install.sh | sh
```

The website serves the repository's canonical installer. It detects the OS and
architecture, downloads the latest stable native archive, and verifies SHA-256.
It installs the `assay` entry point at `~/.local/bin/assay` with versioned
executables in the adjoining `.assay/releases` directory.

For a specific version or custom directory:

```sh
curl -fsSL https://yiminspace.github.io/assay/install.sh | sh -s -- --version 0.1.0 --dir "$HOME/.local/bin"
```

To inspect the script before running, download it from the matching Git tag:

```sh
curl -fsSL https://raw.githubusercontent.com/yiminspace/assay/v0.1.0/install.sh -o install-assay.sh
sh install-assay.sh --version 0.1.0
"$HOME/.local/bin/assay" --version
```

Use `--dir` to choose another directory and add it to `PATH`.
Release archives and `SHA256SUMS` are available on
[GitHub Releases](https://github.com/yiminspace/assay/releases).

## Update

```sh
assay update
```

The installer-managed executable checks for a newer stable release within the
same major version in the background, at most once per hour. Assay verifies and
stages the download, then activates it at the next launch. Run `assay update` to
download and activate the new version immediately.

- Set `ASSAY_AUTO_UPDATE=0` or `ASSAY_UPDATE_CHECK=0` to opt out of background
  checks and automatic activation (explicit `assay update` remains available).
- If you previously installed a plain binary (for example via `make install`),
  rerunning `install.sh` backs it up into `.assay/previous-assay-*` and switches
  to the managed layout.
- Source checkouts can continue using `make install` / `assay self-update`.

## Native release automation

Successful push CI on the current `main` commit evaluates the commits since the
latest stable GitHub release. Within the current major version, `feat:` selects
a minor update and `fix:` or `perf:` selects a patch update. The highest
applicable bump wins. Maintenance commits by themselves leave the release
version alone, and breaking changes stop automatic release so major upgrades can
be coordinated manually.

The workflow prepares version metadata on a temporary release branch and
validates the candidate macOS Apple Silicon (`arm64`) archive, including the
installer, standalone CLI, stdio MCP App server, and embedded browser GUI. It
then tags and publishes that exact archive and checksums. Manual releases can
also be triggered via `git tag` push or `workflow_dispatch` with an explicit
version tag.
