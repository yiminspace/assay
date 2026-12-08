import type { ToolCallSummary } from "../types";

export interface TextPart {
  kind: "text" | "link";
  text: string;
  href?: string;
}

const MD_LINK_RE = /\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g;

export function parseMarkdownLinks(input: string): TextPart[] {
  const parts: TextPart[] = [];
  let lastIndex = 0;
  MD_LINK_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = MD_LINK_RE.exec(input)) !== null) {
    if (match.index > lastIndex) {
      parts.push({ kind: "text", text: input.slice(lastIndex, match.index) });
    }
    parts.push({ kind: "link", text: match[1], href: match[2] });
    lastIndex = match.index + match[0].length;
  }
  if (lastIndex < input.length) {
    parts.push({ kind: "text", text: input.slice(lastIndex) });
  }
  return parts;
}

export function shortExperimentLabel(title: string, id: string): string {
  const cleaned = title.trim();
  if (!cleaned) return id.slice(0, 12);
  if (cleaned.length <= 24) return cleaned;
  return `${cleaned.slice(0, 23)}…`;
}

export function formatLatency(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatToolCall(call: ToolCallSummary): string {
  let argsText = "";
  if (call.arguments !== null && call.arguments !== undefined) {
    try {
      argsText =
        typeof call.arguments === "string" ? call.arguments : JSON.stringify(call.arguments);
    } catch {
      argsText = String(call.arguments);
    }
  }
  if (argsText.length > 140) {
    argsText = `${argsText.slice(0, 139)}…`;
  }
  return `${call.name}(${argsText})`;
}

export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Sandboxed iframes may deny async clipboard API; fall through to execCommand fallback
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    ta.style.pointerEvents = "none";
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}
