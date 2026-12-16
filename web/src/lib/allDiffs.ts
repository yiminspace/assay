import type { CandidateDiffView, ExperimentDetail, ExperimentSummary, RunRecord } from "../types";

export interface RunBadgeInfo {
  label: string;
  tone: "pass" | "fail" | "neutral";
}

export type CandidateTabItem =
  | { kind: "candidate"; diff: CandidateDiffView; index: number }
  | { kind: "missing"; version: string; versionNum: number };

export function parseCandidateVersion(label: string): number | null {
  const m = label.trim().match(/^v(\d+)(?=$|[^0-9a-z])/i);
  if (!m) return null;
  const n = Number(m[1]);
  return Number.isSafeInteger(n) && n > 0 ? n : null;
}

export function isNoChangeDiff(diff: CandidateDiffView): boolean {
  return (
    diff.kind !== "replay" &&
    diff.label !== "replay" &&
    !diff.parent_id &&
    !diff.base_label &&
    diff.hunks.length === 0 &&
    diff.other_changes.length === 0 &&
    diff.added_lines === 0 &&
    diff.removed_lines === 0
  );
}

export function isAdhocReplayDetail(detail: ExperimentDetail): boolean {
  return (
    detail.diffs.length > 0 &&
    detail.diffs.every((d) => d.kind === "replay" || d.label === "replay")
  );
}

export function collectConversationVersionNumbers(
  experiments: readonly ExperimentSummary[],
  detailsByExpId?: Record<string, ExperimentDetail>,
): number[] {
  const versions = new Set<number>();
  let versionedExpCount = 0;

  for (const exp of experiments) {
    const detail = detailsByExpId?.[exp.id];
    const discarded = (detail?.adoption_status ?? exp.adoption_status) === "discarded";
    if (discarded) continue;

    const labels: string[] = [];
    if (detail) {
      if (isAdhocReplayDetail(detail)) continue;
      for (const d of detail.diffs) {
        if (d.kind !== "replay" && d.label !== "replay") {
          labels.push(d.label);
        }
      }
    } else {
      const nodes = exp.candidates ?? [];
      if (nodes.length > 0 && nodes.every((n) => n.kind === "replay" || n.label === "replay")) {
        continue;
      }
      for (const n of nodes) {
        if (n.kind !== "replay" && n.label !== "replay") {
          labels.push(n.label);
        }
      }
    }

    let expHasVersion = false;
    for (const lbl of labels) {
      const v = parseCandidateVersion(lbl);
      if (v !== null) {
        versions.add(v);
        expHasVersion = true;
      }
    }
    if (expHasVersion) {
      versionedExpCount += 1;
    }
  }

  if (versionedExpCount < 2 || versions.size < 2) {
    return [];
  }
  return Array.from(versions).sort((a, b) => a - b);
}

export function computeMissingVersionsForDiffs(
  diffs: readonly CandidateDiffView[],
  conversationVersions: readonly number[],
): string[] {
  if (conversationVersions.length < 2) return [];
  const ownVersions = new Set<number>();
  for (const d of diffs) {
    if (d.kind === "replay" || d.label === "replay") continue;
    const v = parseCandidateVersion(d.label);
    if (v !== null) ownVersions.add(v);
  }
  if (ownVersions.size === 0) return [];
  const missing: string[] = [];
  for (const v of conversationVersions) {
    if (!ownVersions.has(v)) {
      missing.push(`v${v}`);
    }
  }
  return missing;
}

export function buildCandidateTabItems(
  diffs: readonly CandidateDiffView[],
  missingVersions: readonly string[],
): CandidateTabItem[] {
  const realItems = diffs.map((diff, index) => ({
    kind: "candidate" as const,
    diff,
    index,
    versionNum:
      diff.kind === "replay" || diff.label === "replay" ? null : parseCandidateVersion(diff.label),
  }));

  const missingParsed = missingVersions
    .map((version) => ({
      version,
      versionNum: parseCandidateVersion(version) ?? Number.MAX_SAFE_INTEGER,
    }))
    .sort((a, b) => a.versionNum - b.versionNum);

  if (missingParsed.length === 0) {
    return realItems.map(({ diff, index }) => ({ kind: "candidate", diff, index }));
  }

  const out: CandidateTabItem[] = [];
  let mi = 0;
  for (const item of realItems) {
    while (
      mi < missingParsed.length &&
      item.versionNum !== null &&
      missingParsed[mi].versionNum < item.versionNum
    ) {
      out.push({
        kind: "missing",
        version: missingParsed[mi].version,
        versionNum: missingParsed[mi].versionNum,
      });
      mi += 1;
    }
    out.push({ kind: "candidate", diff: item.diff, index: item.index });
  }
  while (mi < missingParsed.length) {
    out.push({
      kind: "missing",
      version: missingParsed[mi].version,
      versionNum: missingParsed[mi].versionNum,
    });
    mi += 1;
  }
  return out;
}

export function summarizeRunBadge(runs: RunRecord[]): RunBadgeInfo {
  if (runs.length === 0) {
    return { label: "暂无运行", tone: "neutral" };
  }
  const passed = runs.filter((r) => r.status === "passed").length;
  const failed = runs.filter((r) => r.status === "failed" || r.status === "error").length;
  if (failed > 0) {
    return {
      label: passed > 0 ? `${passed}/${runs.length} 通过` : `${failed} 失败`,
      tone: "fail",
    };
  }
  if (passed > 0) {
    return { label: `${passed}/${runs.length} 通过`, tone: "pass" };
  }
  return { label: `${runs.length} 运行`, tone: "neutral" };
}
