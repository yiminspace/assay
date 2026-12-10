#!/usr/bin/env python3
"""Check Assay's bilingual presentation links, anchors, and image assets offline."""
from __future__ import annotations

from functools import lru_cache
from html.parser import HTMLParser
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urljoin, urlsplit

PAGES = "https://yiminspace.github.io/assay/"
ENTRIES = ("README.md", "README.zh-CN.md", "site/index.html", "site/zh.html")


class Markup(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.links: list[str] = []
        self.anchors: set[str] = set()

    def handle_starttag(self, tag: str, attributes: list[tuple[str, str | None]]) -> None:
        attrs = dict(attributes)
        if attrs.get("id"):
            self.anchors.add(attrs["id"] or "")
        if tag == "a" and attrs.get("name"):
            self.anchors.add(attrs["name"] or "")
        for name in ("href", "src", "data-dark", "data-light"):
            if attrs.get(name):
                self.links.append(attrs[name] or "")
        if attrs.get("srcset") and not (attrs["srcset"] or "").startswith("data:"):
            self.links.extend(
                item.split()[0]
                for item in (attrs["srcset"] or "").split(",")
                if item.strip()
            )
        if tag == "meta" and (attrs.get("property") or attrs.get("name")) in (
            "og:image",
            "twitter:image",
            "og:url",
        ):
            if attrs.get("content"):
                self.links.append(attrs["content"] or "")


def document(path: Path) -> Markup:
    text = path.read_text(encoding="utf-8")
    result = Markup()
    if path.suffix == ".md":
        prose: list[str] = []
        fence = ""
        for line in text.splitlines():
            marker = re.match(r"^ {0,3}(`{3,}|~{3,})", line)
            if marker and not fence:
                fence = marker[1]
            elif fence:
                if line.strip().startswith(fence) and not line.strip().strip(fence[0]):
                    fence = ""
            else:
                if heading := re.match(r"^#{1,6}\s+(.+?)\s*#*\s*$", line):
                    slug = re.sub(r"[^\w -]", "", heading[1].lower()).replace(" ", "-")
                    result.anchors.add(slug)
                prose.append(re.sub(r"(`+).*?\1", "", line))
        text = "\n".join(prose)
        for link in re.finditer(r"\]\(\s*(?:<([^>\n]+)>|([^\s)]+))", text):
            result.links.append(link[1] or link[2])
    result.feed(text)
    result.close()
    return result


def local_target(root: Path, source: Path, link: str) -> tuple[Path, str] | None:
    site = root / "site"
    if source.is_relative_to(site):
        link = urljoin(PAGES + source.relative_to(site).as_posix(), link)
    url = urlsplit(link)
    path = unquote(url.path)
    if url.hostname == "yiminspace.github.io":
        if path == "/assay" or path.startswith("/assay/"):
            relative = path.removeprefix("/assay").lstrip("/")
            target = (site / relative).resolve()
            if not target.is_relative_to(site.resolve()):
                return target, unquote(url.fragment)
            if target.is_dir():
                target /= "index.html"
        elif source.is_relative_to(site):
            # Root-relative or escaped ../ links inside site/ break under /assay/ Pages subpath.
            return (root / "__invalid_site_path__").resolve(), unquote(url.fragment)
        else:
            return None
    elif url.hostname == "github.com":
        if match := re.fullmatch(r"/yiminspace/assay/(?:blob|tree)/main/(.+)", path):
            target = root / match[1]
        elif match := re.fullmatch(r"/yiminspace/assay/actions/workflows/([^/]+)(?:/badge\.svg)?", path):
            target = root / ".github/workflows" / match[1]
        else:
            return None
    elif url.scheme or url.netloc:
        return None
    elif path:
        target = root / path.lstrip("/") if path.startswith("/") else source.parent / path
    else:
        target = source
    return target.resolve(), unquote(url.fragment)


def check(root: Path) -> list[str]:
    root = root.resolve()
    problems: list[str] = []
    read = lru_cache(maxsize=None)(document)
    for entry in ENTRIES:
        source = root / entry
        if not source.is_file():
            problems.append(f"{entry}: missing document")
            continue
        for link in sorted(set(read(source).links)):
            destination = local_target(root, source, link)
            if destination is None:
                continue
            target, fragment = destination
            if not target.is_relative_to(root) or not target.exists():
                problems.append(f"{entry}: missing target for {link}")
            elif fragment and target.suffix in (".html", ".md") and target.is_file():
                if fragment not in read(target).anchors:
                    problems.append(f"{entry}: missing anchor for {link}")
    return problems


if __name__ == "__main__":
    errors = check(Path(__file__).resolve().parents[1])
    if errors:
        print("\n".join(errors), file=sys.stderr)
        sys.exit(1)
    print("Assay presentation links and assets checked.")
