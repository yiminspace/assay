import type { InlineSegment } from "../types";

const TOKEN_RE = /`[^`\n]+`|[A-Za-z0-9_./:-]+|[\t ]+|\n|./gu;

function tokenizeForInlineDiff(text: string): string[] {
  return text.match(TOKEN_RE) ?? [];
}

function tokenizeClauses(text: string): string[] {
  return text.match(/[^，。；：！？,\n]+[，。；：！？,\n]*|\n/gu) ?? [text];
}

function mergeSegments(segs: InlineSegment[]): InlineSegment[] {
  const out: InlineSegment[] = [];
  for (const seg of segs) {
    if (!seg.text) continue;
    const last = out[out.length - 1];
    if (last && last.kind === seg.kind) {
      last.text += seg.text;
    } else {
      out.push({ kind: seg.kind, text: seg.text });
    }
  }
  return out;
}

/**
 * Smooth out single-character punctuation/whitespace/connector "confetti" equal
 * islands sandwiched between two edits of the same polarity (e.g. `delete + "的" + delete`),
 * so CJK inline highlights read as coherent phrases.
 */
function smoothIslands(segs: InlineSegment[], editKind: "delete" | "insert"): InlineSegment[] {
  const merged = mergeSegments(segs);
  if (merged.length < 3) return merged;
  const out: InlineSegment[] = [];
  for (let i = 0; i < merged.length; i++) {
    const cur = merged[i];
    const prev = out[out.length - 1];
    const next = merged[i + 1];
    if (
      cur.kind === "equal" &&
      prev?.kind === editKind &&
      next?.kind === editKind &&
      Array.from(cur.text).length <= 1 &&
      !cur.text.includes("\n")
    ) {
      out.push({ kind: editKind, text: cur.text });
    } else {
      out.push(cur);
    }
  }
  return mergeSegments(out);
}

function lcsDiffTokens(
  a: string[],
  b: string[],
): { before: InlineSegment[]; after: InlineSegment[] } {
  let prefix = 0;
  while (prefix < a.length && prefix < b.length && a[prefix] === b[prefix]) {
    prefix++;
  }
  let suffix = 0;
  while (
    suffix < a.length - prefix &&
    suffix < b.length - prefix &&
    a[a.length - 1 - suffix] === b[b.length - 1 - suffix]
  ) {
    suffix++;
  }

  const before: InlineSegment[] = [];
  const after: InlineSegment[] = [];

  if (prefix > 0) {
    const eq = a.slice(0, prefix).join("");
    before.push({ kind: "equal", text: eq });
    after.push({ kind: "equal", text: eq });
  }

  const midA = a.slice(prefix, a.length - suffix);
  const midB = b.slice(prefix, b.length - suffix);

  if (midA.length === 0) {
    if (midB.length > 0) {
      after.push({ kind: "insert", text: midB.join("") });
    }
  } else if (midB.length === 0) {
    before.push({ kind: "delete", text: midA.join("") });
  } else if (midA.length * midB.length > 260_000) {
    // Fallback to coarser clause-level diff for extremely large paragraphs
    const ca = tokenizeClauses(midA.join(""));
    const cb = tokenizeClauses(midB.join(""));
    if (ca.length * cb.length > 260_000) {
      before.push({ kind: "delete", text: midA.join("") });
      after.push({ kind: "insert", text: midB.join("") });
    } else {
      const sub = lcsDiffTokens(ca, cb);
      before.push(...sub.before);
      after.push(...sub.after);
    }
  } else {
    const n = midA.length;
    const m = midB.length;
    const stride = m + 1;
    const dp = new Uint32Array((n + 1) * stride);

    for (let i = n - 1; i >= 0; i--) {
      const row = i * stride;
      const nextRow = (i + 1) * stride;
      for (let j = m - 1; j >= 0; j--) {
        if (midA[i] === midB[j]) {
          dp[row + j] = dp[nextRow + j + 1] + 1;
        } else {
          const down = dp[nextRow + j];
          const right = dp[row + j + 1];
          dp[row + j] = down >= right ? down : right;
        }
      }
    }

    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (midA[i] === midB[j]) {
        before.push({ kind: "equal", text: midA[i] });
        after.push({ kind: "equal", text: midB[j] });
        i++;
        j++;
      } else if (dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)]) {
        before.push({ kind: "delete", text: midA[i] });
        i++;
      } else {
        after.push({ kind: "insert", text: midB[j] });
        j++;
      }
    }
    while (i < n) {
      before.push({ kind: "delete", text: midA[i] });
      i++;
    }
    while (j < m) {
      after.push({ kind: "insert", text: midB[j] });
      j++;
    }
  }

  if (suffix > 0) {
    const eq = a.slice(a.length - suffix).join("");
    before.push({ kind: "equal", text: eq });
    after.push({ kind: "equal", text: eq });
  }

  return {
    before: smoothIslands(before, "delete"),
    after: smoothIslands(after, "insert"),
  };
}

/**
 * Compute character-level (for CJK) and word-level (for ASCII / inline code)
 * inline diff segments for paired before/after text.
 */
export function computeInlineDiff(
  beforeText: string,
  afterText: string,
): { beforeSegments: InlineSegment[]; afterSegments: InlineSegment[] } {
  if (!beforeText && !afterText) {
    return { beforeSegments: [], afterSegments: [] };
  }
  if (!beforeText) {
    return { beforeSegments: [], afterSegments: [{ kind: "insert", text: afterText }] };
  }
  if (!afterText) {
    return { beforeSegments: [{ kind: "delete", text: beforeText }], afterSegments: [] };
  }
  if (beforeText === afterText) {
    return {
      beforeSegments: [{ kind: "equal", text: beforeText }],
      afterSegments: [{ kind: "equal", text: afterText }],
    };
  }
  const a = tokenizeForInlineDiff(beforeText);
  const b = tokenizeForInlineDiff(afterText);
  const { before, after } = lcsDiffTokens(a, b);
  return { beforeSegments: before, afterSegments: after };
}

function lcsMergedTokens(a: string[], b: string[]): InlineSegment[] {
  let prefix = 0;
  while (prefix < a.length && prefix < b.length && a[prefix] === b[prefix]) {
    prefix++;
  }
  let suffix = 0;
  while (
    suffix < a.length - prefix &&
    suffix < b.length - prefix &&
    a[a.length - 1 - suffix] === b[b.length - 1 - suffix]
  ) {
    suffix++;
  }

  const out: InlineSegment[] = [];
  if (prefix > 0) {
    out.push({ kind: "equal", text: a.slice(0, prefix).join("") });
  }

  const midA = a.slice(prefix, a.length - suffix);
  const midB = b.slice(prefix, b.length - suffix);

  if (midA.length === 0) {
    if (midB.length > 0) out.push({ kind: "insert", text: midB.join("") });
  } else if (midB.length === 0) {
    out.push({ kind: "delete", text: midA.join("") });
  } else if (midA.length * midB.length > 260_000) {
    const ca = tokenizeClauses(midA.join(""));
    const cb = tokenizeClauses(midB.join(""));
    if (ca.length * cb.length > 260_000) {
      out.push({ kind: "delete", text: midA.join("") });
      out.push({ kind: "insert", text: midB.join("") });
    } else {
      out.push(...lcsMergedTokens(ca, cb));
    }
  } else {
    const n = midA.length;
    const m = midB.length;
    const stride = m + 1;
    const dp = new Uint32Array((n + 1) * stride);

    for (let i = n - 1; i >= 0; i--) {
      const row = i * stride;
      const nextRow = (i + 1) * stride;
      for (let j = m - 1; j >= 0; j--) {
        if (midA[i] === midB[j]) {
          dp[row + j] = dp[nextRow + j + 1] + 1;
        } else {
          const down = dp[nextRow + j];
          const right = dp[row + j + 1];
          dp[row + j] = down >= right ? down : right;
        }
      }
    }

    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (midA[i] === midB[j]) {
        out.push({ kind: "equal", text: midA[i] });
        i++;
        j++;
      } else if (dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)]) {
        out.push({ kind: "delete", text: midA[i] });
        i++;
      } else {
        out.push({ kind: "insert", text: midB[j] });
        j++;
      }
    }
    while (i < n) {
      out.push({ kind: "delete", text: midA[i] });
      i++;
    }
    while (j < m) {
      out.push({ kind: "insert", text: midB[j] });
      j++;
    }
  }

  if (suffix > 0) {
    out.push({ kind: "equal", text: a.slice(a.length - suffix).join("") });
  }

  return mergeSegments(out);
}

/**
 * Compute a single merged inline diff stream (`equal` / `delete` / `insert`) so paired
 * paragraph edits render inside one card with inline strikethrough deletions and green insertions.
 */
export function computeMergedInlineDiff(beforeText: string, afterText: string): InlineSegment[] {
  if (!beforeText && !afterText) return [];
  if (!beforeText) return [{ kind: "insert", text: afterText }];
  if (!afterText) return [{ kind: "delete", text: beforeText }];
  if (beforeText === afterText) return [{ kind: "equal", text: afterText }];
  return lcsMergedTokens(tokenizeForInlineDiff(beforeText), tokenizeForInlineDiff(afterText));
}

function sliceTailClean(text: string, maxChars: number): string {
  const chars = Array.from(text);
  if (chars.length <= maxChars) return text;
  const tail = chars.slice(chars.length - maxChars).join("");
  // Prefer starting after a sentence boundary or space inside the first half of the window
  const sentIdx = tail.search(/[。！？.!?\n]\s*/);
  if (sentIdx >= 0 && sentIdx < Math.floor(tail.length * 0.55)) {
    const after = tail.slice(sentIdx + 1).replace(/^\s+/, "");
    if (after.length >= 12) return after;
  }
  const spaceIdx = tail.indexOf(" ");
  if (spaceIdx > 0 && spaceIdx < Math.min(20, Math.floor(tail.length * 0.35))) {
    return tail.slice(spaceIdx + 1);
  }
  return tail;
}

function sliceHeadClean(text: string, maxChars: number): string {
  const chars = Array.from(text);
  if (chars.length <= maxChars) return text;
  const head = chars.slice(0, maxChars).join("");
  const lastSpace = head.lastIndexOf(" ");
  if (lastSpace > Math.floor(head.length * 0.65)) {
    return head.slice(0, lastSpace);
  }
  return head;
}

/**
 * Trim long untouched `equal` runs in a merged inline diff so reviewers immediately see
 * the changed clause with crisp surrounding context instead of scrolling past untouched sentences.
 */
export function trimMergedDiffContext(
  segments: InlineSegment[],
  isCjk: boolean,
): { segments: InlineSegment[]; trimmed: boolean } {
  const hasEdits = segments.some((s) => s.kind !== "equal");
  if (!hasEdits) return { segments, trimmed: false };

  const edgeKeep = isCjk ? 42 : 85;
  const edgeThreshold = edgeKeep + (isCjk ? 24 : 45);
  const midKeep = isCjk ? 36 : 70;
  const midThreshold = midKeep * 2 + (isCjk ? 40 : 80);
  const ellipsis = isCjk ? "……" : "...";

  let trimmed = false;
  const out: InlineSegment[] = [];

  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    if (seg.kind !== "equal") {
      out.push(seg);
      continue;
    }
    const len = Array.from(seg.text).length;
    const isFirst = i === 0;
    const isLast = i === segments.length - 1;

    if (isFirst && len > edgeThreshold) {
      trimmed = true;
      out.push({ kind: "equal", text: `${ellipsis}${sliceTailClean(seg.text, edgeKeep)}` });
    } else if (isLast && len > edgeThreshold) {
      trimmed = true;
      out.push({ kind: "equal", text: `${sliceHeadClean(seg.text, edgeKeep)}${ellipsis}` });
    } else if (!isFirst && !isLast && len > midThreshold) {
      trimmed = true;
      const head = sliceHeadClean(seg.text, midKeep);
      const tail = sliceTailClean(seg.text, midKeep);
      out.push({ kind: "equal", text: `${head} ${ellipsis} ${tail}` });
    } else {
      out.push(seg);
    }
  }

  return { segments: out, trimmed };
}
