import type { CandidateDiffView, ExperimentDetail, RunRecord } from "../types";

export interface RunBadgeInfo {
  label: string;
  tone: "pass" | "fail" | "neutral";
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
