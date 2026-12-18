import type { InlineSegment } from "../types";

const TOKEN_RE = /`[^`\n]+`|[A-Za-z0-9_./:-]+|[\t ]+|\n|./gu;
const HORIZONTAL_WS_RE = /^[\t ]+$/;
const PUNCT_ONLY_RE = /^[\p{P}\p{S}]+$/u;
const MAX_LCS_CELLS = 260_000;
const RUN_OPEN_PENALTY = 6;

function tokenizeForInlineDiff(text: string): string[] {
  return text.match(TOKEN_RE) ?? [];
}

function tokenizeClauses(text: string): string[] {
  return text.match(/[^，。；：！？,\n]+[，。；：！？,\n]*|\n/gu) ?? [text];
}

/**
 * Assign semantic match weights so real words, inline code, and CJK characters
 * strongly outweigh isolated horizontal whitespace or punctuation tokens, while
 * keeping whitespace positive (`1`) so contiguous matched runs keep surrounding spaces.
 */
function tokenWeight(token: string): number {
  if (HORIZONTAL_WS_RE.test(token)) return 1;
  if (token === "\n") return 4;
  if (PUNCT_ONLY_RE.test(token)) return 3;
  return Math.min(Math.max(Array.from(token).length, 1), 256) * 8;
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
 * so CJK and English split-view inline highlights read as coherent phrases.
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
      !cur.text.includes("\n") &&
      (Array.from(cur.text).length <= 1 || HORIZONTAL_WS_RE.test(cur.text))
    ) {
      out.push({ kind: editKind, text: cur.text });
    } else {
      out.push(cur);
    }
  }
  return mergeSegments(out);
}

/**
 * Normalize contiguous edit runs (`delete` before `insert`) and coalesce pure horizontal
 * whitespace equal islands sandwiched inside replacement regions so rewritten phrases
 * render as one clean delete+insert block instead of word-by-word interleaved zebra stripes.
 */
function cleanupMergedEdits(segs: InlineSegment[]): InlineSegment[] {
  type StreamBlock =
    | { kind: "equal"; text: string }
    | { kind: "edit"; del: string; ins: string };

  const blocks: StreamBlock[] = [];
  for (const seg of segs) {
    if (!seg.text) continue;
    if (seg.kind === "equal") {
      const last = blocks[blocks.length - 1];
      if (last && last.kind === "equal") {
        last.text += seg.text;
      } else {
        blocks.push({ kind: "equal", text: seg.text });
      }
      continue;
    }
    const last = blocks[blocks.length - 1];
    if (last && last.kind === "edit") {
      if (seg.kind === "delete") last.del += seg.text;
      else last.ins += seg.text;
    } else {
      blocks.push(
        seg.kind === "delete"
          ? { kind: "edit", del: seg.text, ins: "" }
          : { kind: "edit", del: "", ins: seg.text },
      );
    }
  }

  const stack: StreamBlock[] = [];
  for (const block of blocks) {
    stack.push(block);
    while (stack.length >= 3) {
      const right = stack[stack.length - 1];
      const mid = stack[stack.length - 2];
      const left = stack[stack.length - 3];
      if (
        left.kind === "edit" &&
        mid.kind === "equal" &&
        right.kind === "edit" &&
        HORIZONTAL_WS_RE.test(mid.text) &&
        (left.del.length > 0 || right.del.length > 0) &&
        (left.ins.length > 0 || right.ins.length > 0)
      ) {
        stack.length -= 3;
        stack.push({
          kind: "edit",
          del: `${left.del}${mid.text}${right.del}`,
          ins: `${left.ins}${mid.text}${right.ins}`,
        });
      } else {
        break;
      }
    }
  }

  const out: InlineSegment[] = [];
  for (const block of stack) {
    if (block.kind === "equal") {
      out.push({ kind: "equal", text: block.text });
    } else {
      if (block.del) out.push({ kind: "delete", text: block.del });
      if (block.ins) out.push({ kind: "insert", text: block.ins });
    }
  }
  return mergeSegments(out);
}

function weightedLcsTokens(a: string[], b: string[]): InlineSegment[] {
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
  } else if (midA.length * midB.length > MAX_LCS_CELLS) {
    // Fallback to coarser clause-level diff for extremely large paragraphs
    const ca = tokenizeClauses(midA.join(""));
    const cb = tokenizeClauses(midB.join(""));
    if (ca.length * cb.length > MAX_LCS_CELLS) {
      out.push({ kind: "delete", text: midA.join("") });
      out.push({ kind: "insert", text: midB.join("") });
    } else {
      out.push(...weightedLcsTokens(ca, cb));
    }
  } else {
    const n = midA.length;
    const m = midB.length;
    const stride = m + 1;
    const open = new Uint32Array((n + 1) * stride);
    const cont = new Uint32Array((n + 1) * stride);
    const weightsA = midA.map(tokenWeight);

    for (let i = n - 1; i >= 0; i--) {
      const row = i * stride;
      const nextRow = (i + 1) * stride;
      const w = weightsA[i];
      for (let j = m - 1; j >= 0; j--) {
        const down = open[nextRow + j];
        const right = open[row + j + 1];
        const skip = down >= right ? down : right;
        if (midA[i] === midB[j]) {
          const matchCont = w + cont[nextRow + j + 1];
          cont[row + j] = matchCont >= skip ? matchCont : skip;
          const matchOpen = matchCont > RUN_OPEN_PENALTY ? matchCont - RUN_OPEN_PENALTY : 0;
          open[row + j] = matchOpen >= skip ? matchOpen : skip;
        } else {
          open[row + j] = skip;
          cont[row + j] = skip;
        }
      }
    }

    let i = 0;
    let j = 0;
    let inRun = false;
    while (i < n && j < m) {
      const skipDown = open[(i + 1) * stride + j];
      const skipRight = open[i * stride + (j + 1)];
      const skip = skipDown >= skipRight ? skipDown : skipRight;

      if (midA[i] === midB[j]) {
        const matchCont = weightsA[i] + cont[(i + 1) * stride + (j + 1)];
        if (inRun) {
          if (matchCont >= skip) {
            out.push({ kind: "equal", text: midA[i] });
            i++;
            j++;
            continue;
          }
          inRun = false;
        } else if (matchCont > RUN_OPEN_PENALTY && matchCont - RUN_OPEN_PENALTY >= skip) {
          out.push({ kind: "equal", text: midA[i] });
          i++;
          j++;
          inRun = true;
          continue;
        }
      } else {
        inRun = false;
      }

      if (skipDown >= skipRight) {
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
  const raw = weightedLcsTokens(
    tokenizeForInlineDiff(beforeText),
    tokenizeForInlineDiff(afterText),
  );
  const before: InlineSegment[] = [];
  const after: InlineSegment[] = [];
  for (const seg of raw) {
    if (seg.kind === "equal") {
      before.push(seg);
      after.push(seg);
    } else if (seg.kind === "delete") {
      before.push(seg);
    } else {
      after.push(seg);
    }
  }
  return {
    beforeSegments: smoothIslands(before, "delete"),
    afterSegments: smoothIslands(after, "insert"),
  };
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
  return cleanupMergedEdits(
    weightedLcsTokens(tokenizeForInlineDiff(beforeText), tokenizeForInlineDiff(afterText)),
  );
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
