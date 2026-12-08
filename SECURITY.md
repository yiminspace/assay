# Security Policy

## Credential & Data Handling

- Assay never requires storing plaintext API keys in `config.toml`; configure `api_key_env` or `credential_command` instead.
- All local HTTP and preview listeners bind strictly to loopback (`127.0.0.1`).
- MCP App bundles are self-contained with zero external script/style/connect CSP exceptions.

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories or by opening a minimal report without exposing credentials or proprietary payloads.
