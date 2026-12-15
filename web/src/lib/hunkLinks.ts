import type { DiffHunk } from "../types";
import { parseMarkdownLinks } from "./format";

export interface ParsedLink {
  text: string;
  href: string;
  lineStart?: number;
  lineEnd?: number;
}

const PROMPT_FILE_EXT_RE = /\.(md|markdown|txt|j2|jinja2?|mustache)$/i;
const FILE_BASENAME_RE = /^[^/]+\.[A-Za-z0-9]{1,10}$/;

function normalizeHrefPath(href: string): string {
  return (href.split(/[?#]/, 1)[0] ?? "").replace(/\/+$/, "");
}

function basenameFromHref(href: string): string | null {
  const path = normalizeHrefPath(href);
  const seg = path.split("/").pop() ?? "";
  return FILE_BASENAME_RE.test(seg) ? seg : null;
}

function dedupeLinks(links: ParsedLink[]): ParsedLink[] {
  const seen = new Set<string>();
  const out: ParsedLink[] = [];
  for (const link of links) {
    if (seen.has(link.href)) continue;
    seen.add(link.href);
    out.push(link);
  }
  return out;
}

function formatHunkLink(link: ParsedLink, sectionLabel?: string | null): ParsedLink {
  const label = sectionLabel?.trim();
  if (label && link.text.trim().toLowerCase() === label.toLowerCase()) {
    const basename = basenameFromHref(link.href);
    if (basename) {
      return { ...link, text: basename };
    }
  }
  return link;
}

function matchesTargetFile(href: string, targetFile?: string | null): boolean {
  const norm = targetFile?.trim().toLowerCase().replace(/^\/+/, "").replace(/\/+$/, "");
  if (!norm) return false;
  const hrefPath = normalizeHrefPath(href).toLowerCase();
  return hrefPath === norm || hrefPath.endsWith(`/${norm}`);
}

function isPromptLikeLink(link: ParsedLink, targetFile?: string | null): boolean {
  if (matchesTargetFile(link.href, targetFile)) {
    return true;
  }
  const hrefPath = normalizeHrefPath(link.href).toLowerCase();
  const hay = `${link.text} ${link.href}`.toLowerCase();
  return (
    hay.includes("prompt") ||
    PROMPT_FILE_EXT_RE.test(hrefPath) ||
    link.text.includes("规则") ||
    link.text.includes("提示词")
  );
}

function isLikelyToolOrSchemaLink(link: ParsedLink): boolean {
  const hay = `${link.text} ${link.href}`.toLowerCase();
  return hay.includes("schema") || hay.includes("tool") || link.text.includes("工具");
}

export function extractMarkdownLinks(text: string): ParsedLink[] {
  const out: ParsedLink[] = [];
  for (const part of parseMarkdownLinks(text)) {
    if (part.kind === "link" && part.href) {
      const m = /#L(\d+)(?:C\d+)?(?:-L?(\d+)(?:C\d+)?)?/i.exec(part.href);
      out.push({
        text: part.text,
        href: part.href,
        lineStart: m ? Number(m[1]) : undefined,
        lineEnd: m ? Number(m[2] ?? m[1]) : undefined,
      });
    }
  }
  return out;
}

export function resolveHunkLinks(
  hunk: Pick<
    DiffHunk,
    "before_start" | "before_count" | "after_start" | "section_label" | "note" | "file_path" | "file_url"
  >,
  rationaleLinks: ParsedLink[],
  totalPromptHunks: number,
  targetFile?: string | null,
): ParsedLink[] {
  const directFileLink: ParsedLink | null = hunk.file_url
    ? {
        text:
          (hunk.file_path && hunk.file_path.split("/").pop()) ||
          basenameFromHref(hunk.file_url) ||
          hunk.file_path ||
          "查看文件",
        href: hunk.file_url,
      }
    : null;

  const mergeWithDirect = (links: ParsedLink[]): ParsedLink[] => {
    if (!directFileLink) return dedupeLinks(links).slice(0, 2);
    return dedupeLinks([directFileLink, ...links]).slice(0, 2);
  };

  // Prefer explicit links embedded in this hunk's own note so candidate-level
  // context links do not override per-hunk source references.
  const noteLinks = hunk.note ? extractMarkdownLinks(hunk.note) : [];
  if (noteLinks.length > 0) {
    return mergeWithDirect(
      dedupeLinks(noteLinks)
        .slice(0, 2)
        .map((link) => formatHunkLink(link, hunk.section_label)),
    );
  }

  if (directFileLink && rationaleLinks.length === 0) {
    return [directFileLink];
  }

  if (rationaleLinks.length === 0) return [];
  const isToolHunk = hunk.before_start === 0 && hunk.after_start === 0;
  const labelLower = (hunk.section_label ?? "").toLowerCase();

  if (isToolHunk) {
    const toolToken = labelLower
      .replace(/^工具\s*·\s*/, "")
      .split(/[.（(\s]/)[0]
      ?.trim();
    const strong = rationaleLinks.filter((l) => {
      const hay = `${l.text} ${l.href}`.toLowerCase();
      if (hay.includes("schema")) return true;
      return Boolean(toolToken && toolToken.length >= 3 && hay.includes(toolToken));
    });
    if (strong.length > 0) {
      return mergeWithDirect(strong);
    }
    const generic = rationaleLinks.filter((l) => isLikelyToolOrSchemaLink(l));
    return mergeWithDirect(generic);
  }

  // Prompt hunk: first match explicit #L<n> line anchors within ±3 lines,
  // avoiding unrelated tool/schema files unless they match targetFile/prompt signals.
  const hStart = hunk.before_start > 0 ? hunk.before_start : hunk.after_start;
  const hEnd =
    hunk.before_start > 0 ? hunk.before_start + Math.max(1, hunk.before_count) - 1 : hStart;
  const lineMatched =
    hStart > 0
      ? rationaleLinks.filter((l) => {
          if (l.lineStart === undefined) return false;
          const ls = l.lineStart;
          const le = l.lineEnd ?? ls;
          if (!(le >= hStart - 3 && ls <= hEnd + 3)) return false;
          return isPromptLikeLink(l, targetFile) || !isLikelyToolOrSchemaLink(l);
        })
      : [];
  if (lineMatched.length > 0) {
    const targetMatched = lineMatched.filter((l) => matchesTargetFile(l.href, targetFile));
    const chosen = targetMatched.length > 0 ? targetMatched : lineMatched;
    return mergeWithDirect(chosen.map((link) => formatHunkLink(link, hunk.section_label)));
  }

  // If there is only one prompt hunk, attach only prompt/target-file links from rationale.
  if (totalPromptHunks === 1) {
    const promptLinks = rationaleLinks.filter((l) => isPromptLikeLink(l, targetFile));
    if (promptLinks.length > 0) {
      const targetMatched = promptLinks.filter((l) => matchesTargetFile(l.href, targetFile));
      const chosen = targetMatched.length > 0 ? targetMatched : promptLinks;
      return mergeWithDirect(chosen.map((link) => formatHunkLink(link, hunk.section_label)));
    }
  }

  return directFileLink ? [directFileLink] : [];
}
