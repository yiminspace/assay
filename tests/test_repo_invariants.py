"""Open-source hygiene, decoupling, cross-layer parity, and repo invariants for Assay."""
from __future__ import annotations

import os
import pathlib
import re
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

# Generic open-source secret and machine-local leak patterns.
# Optional extra patterns can be supplied locally via ASSAY_EXTRA_FORBIDDEN_REGEX (newline-separated).
FORBIDDEN_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("machine-local home path", re.compile(r"(?:/Users/[A-Za-z0-9._-]+|C:\\Users\\[A-Za-z0-9._-]+)")),
    ("plaintext OpenAI/GitHub token", re.compile(r"\b(?:sk-[A-Za-z0-9]{24,}|ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})\b")),
    ("plaintext cloud/chat token", re.compile(r"\b(?:AKIA[0-9A-Z]{16}|xox[baprs]-[0-9A-Za-z-]{16,})\b")),
    ("plaintext JWT", re.compile(r"\beyJ[A-Za-z0-9_-]{12,}\.eyJ[A-Za-z0-9_-]{12,}\.[A-Za-z0-9_-]{12,}\b")),
    ("private key block", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
]

REQUIRED_FILES = (
    "LICENSE",
    "AGENTS.md",
    "Cargo.toml",
    "Makefile",
    "README.md",
    "README.zh-CN.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "CODE_OF_CONDUCT.md",
    "CHANGELOG.md",
    "examples/config.example.toml",
    "skills/assay/SKILL.md",
    "skills/assay/SKILL.zh-CN.md",
    ".github/workflows/ci.yml",
    ".github/workflows/pr-title.yml",
)

MD_LINK_RE = re.compile(r"\[[^\]]+\]\(([^)]+)\)")


def _tracked_files() -> list[str]:
    out = subprocess.check_output(["git", "ls-files"], cwd=ROOT, text=True)
    return [line for line in out.splitlines() if line]


def _effective_patterns() -> list[tuple[str, re.Pattern[str]]]:
    patterns = list(FORBIDDEN_PATTERNS)
    extra = os.environ.get("ASSAY_EXTRA_FORBIDDEN_REGEX", "").strip()
    for idx, line in enumerate(extra.splitlines(), start=1):
        line = line.strip()
        if line:
            patterns.append((f"extra pattern #{idx}", re.compile(line, re.I)))
    return patterns


class RepoInvariantsTest(unittest.TestCase):
    def test_required_open_source_files_exist(self) -> None:
        for rel in REQUIRED_FILES:
            self.assertTrue((ROOT / rel).is_file(), f"missing required file: {rel}")

    def test_changelog_has_unreleased_section(self) -> None:
        text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        self.assertIn("## [Unreleased]", text)

    def test_pr_title_workflow_enforces_conventional_commits(self) -> None:
        wf = (ROOT / ".github/workflows/pr-title.yml").read_text(encoding="utf-8")
        self.assertIn("amannn/action-semantic-pull-request", wf)
        for commit_type in ("feat", "fix", "refactor", "docs", "test", "chore"):
            self.assertRegex(wf, rf"(?m)^\s+{commit_type}\s*$")

    def test_no_credentials_private_info_or_state_artifacts_tracked(self) -> None:
        violations: list[str] = []
        patterns = _effective_patterns()
        for rel in _tracked_files():
            if rel == "tests/test_repo_invariants.py":
                continue
            path = ROOT / rel
            if not path.is_file():
                continue
            name = path.name
            in_fixtures = rel.startswith(("examples/", "tests/"))
            if name in {"config.toml", ".env"} and not in_fixtures:
                violations.append(f"tracked secret/config file outside examples/tests: {rel}")
            if path.suffix in {".sqlite", ".sqlite3", ".db"} and not in_fixtures:
                violations.append(f"tracked database artifact: {rel}")
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            for label, pattern in patterns:
                m = pattern.search(text)
                if m:
                    violations.append(f"{rel}: forbidden {label} matched '{m.group(0)[:40]}'")
        self.assertEqual(violations, [], "\n".join(violations))

    def test_all_tracked_markdown_local_links_resolve(self) -> None:
        problems: list[str] = []
        for rel in _tracked_files():
            if not rel.endswith(".md") or rel == "CHANGELOG.md":
                continue
            src = ROOT / rel
            if not src.is_file():
                continue
            text = src.read_text(encoding="utf-8")
            for raw_link in MD_LINK_RE.findall(text):
                link = raw_link.strip().split()[0]
                if (
                    not link
                    or link.startswith(("#", "http://", "https://", "mailto:"))
                ):
                    continue
                target_part = link.split("#", 1)[0]
                if not target_part:
                    continue
                resolved = (src.parent / target_part).resolve()
                if not resolved.exists():
                    problems.append(f"{rel}: broken local link '{link}'")
        self.assertEqual(problems, [], "\n".join(problems))

    def test_frontend_invariants_script_passes(self) -> None:
        res = subprocess.run(
            ["node", str(ROOT / "web/scripts/check-invariants.mjs")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)

    def test_frontend_api_and_mcp_routes_exist_in_rust_server(self) -> None:
        server_dir = ROOT / "crates/assay-server/src"
        if not server_dir.is_dir():
            self.skipTest("assay-server not implemented yet")
        backend_text = "\n".join(
            p.read_text(encoding="utf-8").split("#[cfg(test)]")[0]
            for p in sorted(server_dir.rglob("*.rs"))
        )
        web_src = ROOT / "web/src"
        if not web_src.is_dir():
            return

        api_re = re.compile(r'["\'`](/api/[a-zA-Z0-9_-]+)')
        backend_prefixes = set(api_re.findall(backend_text))
        frontend_prefixes: set[str] = set()

        mcp_call_re = re.compile(r'callServerTool\s*\(\s*\{\s*name:\s*["\'`]([a-zA-Z0-9_-]+)["\'`]')
        frontend_mcp_tools: set[str] = set()

        for p in web_src.rglob("*"):
            if p.suffix in {".ts", ".tsx"} and ".test." not in p.name:
                text = p.read_text(encoding="utf-8")
                frontend_prefixes.update(api_re.findall(text))
                frontend_mcp_tools.update(mcp_call_re.findall(text))

        missing_api = sorted(frontend_prefixes - backend_prefixes)
        self.assertEqual(missing_api, [], f"Frontend calls missing backend API prefixes: {missing_api}")

        missing_mcp = sorted(t for t in frontend_mcp_tools if f'"{t}"' not in backend_text)
        self.assertEqual(missing_mcp, [], f"Frontend calls unregistered MCP app tools: {missing_mcp}")

    def test_mcp_singlefile_bundle_limits_when_built(self) -> None:
        mcp_html = ROOT / "web/dist-mcp/index.html"
        if not mcp_html.is_file():
            self.skipTest("web/dist-mcp/index.html not built yet")
        size = mcp_html.stat().st_size
        self.assertGreater(size, 500, "MCP App HTML unexpectedly empty")
        self.assertLess(size, 10 * 1024 * 1024, "MCP App HTML exceeds 10 MiB host limit")
        content = mcp_html.read_text(encoding="utf-8")
        self.assertNotRegex(content, r'<script[^>]+src=["\']https?://', "External script forbidden in MCP App")
        self.assertNotRegex(content, r'<link[^>]+href=["\']https?://', "External stylesheet forbidden in MCP App")

    def test_presentation_links_and_assets_resolve(self) -> None:
        res = subprocess.run(
            ["python3", str(ROOT / "scripts/check_presentation.py")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)


if __name__ == "__main__":
    unittest.main()
