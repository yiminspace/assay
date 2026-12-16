import { describe, expect, it } from "vitest";
import type { ExperimentDetail, ExperimentSummary, RunRecord } from "../types";
import {
  buildCandidateTabItems,
  collectConversationVersionNumbers,
  computeMissingVersionsForDiffs,
  isAdhocReplayDetail,
  isNoChangeDiff,
  parseCandidateVersion,
  summarizeRunBadge,
} from "../lib/allDiffs";

function makeRun(status: string): RunRecord {
  return {
    id: `run_${status}`,
    experiment_id: "exp_1",
    candidate_id: "cand_1",
    candidate_label: "v1",
    target_name: "dev",
    model: "gpt",
    status,
    latency_ms: 100,
    summary: { text: "", tool_calls: [], usage: {} },
    assertions: [],
    created_at: "2026-12-11T00:00:00Z",
  };
}

function makeDetail(diffLabels: string[]): ExperimentDetail {
  return {
    experiment: {
      id: "exp_1",
      title: "Test",
      labels: {},
      baseline: { api_kind: "responses", model: "gpt" },
      created_at: "2026-12-11T00:00:00Z",
      updated_at: "2026-12-11T00:00:00Z",
    },
    candidates: [],
    diffs: diffLabels.map((label, i) => ({
      candidate_id: `cand_${i}`,
      label,
      rationale: "",
      added_lines: 1,
      removed_lines: 0,
      total_lines: 1,
      pending_translations: 0,
      failed_translations: 0,
      hunks: [],
      other_changes: [],
    })),
    runs: [],
    reviews: [],
  };
}

describe("AllDiffsView helpers", () => {
  it("distinguishes ad-hoc replay experiments from formal candidate experiments", () => {
    expect(isAdhocReplayDetail(makeDetail(["replay"]))).toBe(true);
    const explicitReplay = makeDetail(["custom-label"]);
    explicitReplay.diffs[0].kind = "replay";
    expect(isAdhocReplayDetail(explicitReplay)).toBe(true);
    expect(isAdhocReplayDetail(makeDetail(["v1 · prompt fix"]))).toBe(false);
    expect(isAdhocReplayDetail(makeDetail(["replay", "v2"]))).toBe(false);
    expect(isAdhocReplayDetail(makeDetail([]))).toBe(false);
  });

  it("summarizes run badges with pass/fail/neutral tones", () => {
    expect(summarizeRunBadge([])).toEqual({ label: "暂无运行", tone: "neutral" });
    expect(summarizeRunBadge([makeRun("passed"), makeRun("passed")])).toEqual({
      label: "2/2 通过",
      tone: "pass",
    });
    expect(summarizeRunBadge([makeRun("passed"), makeRun("failed")])).toEqual({
      label: "1/2 通过",
      tone: "fail",
    });
    expect(summarizeRunBadge([makeRun("failed"), makeRun("error")])).toEqual({
      label: "2 失败",
      tone: "fail",
    });
    expect(summarizeRunBadge([makeRun("completed")])).toEqual({
      label: "1 运行",
      tone: "neutral",
    });
  });

  it("identifies zero-diff formal candidates as no-change while excluding replays and edited candidates", () => {
    const base = makeDetail(["v2 · revert"]).diffs[0];
    expect(isNoChangeDiff({ ...base, added_lines: 0, removed_lines: 0 })).toBe(true);
    expect(isNoChangeDiff({ ...base, added_lines: 1, removed_lines: 0 })).toBe(false);
    expect(
      isNoChangeDiff({ ...base, added_lines: 0, removed_lines: 0, other_changes: ["temperature = 0"] }),
    ).toBe(false);
    expect(
      isNoChangeDiff({ ...base, kind: "replay", added_lines: 0, removed_lines: 0 }),
    ).toBe(false);
    expect(
      isNoChangeDiff({ ...base, label: "replay", added_lines: 0, removed_lines: 0 }),
    ).toBe(false);
    // Incremental zero-diff child candidate inheriting a parent still carries parent changes
    expect(
      isNoChangeDiff({ ...base, parent_id: "cand_v1", added_lines: 0, removed_lines: 0 }),
    ).toBe(false);
    expect(
      isNoChangeDiff({ ...base, base_label: "v1 · initial", added_lines: 0, removed_lines: 0 }),
    ).toBe(false);
  });

  it("parses vN candidate version prefixes and synthesizes missing sibling version tabs", () => {
    expect(parseCandidateVersion("v1")).toBe(1);
    expect(parseCandidateVersion("v2 · 正向表述")).toBe(2);
    expect(parseCandidateVersion("V3-fix")).toBe(3);
    expect(parseCandidateVersion("v2修改")).toBe(2);
    expect(parseCandidateVersion("v2a")).toBeNull();
    expect(parseCandidateVersion("v0")).toBeNull();
    expect(parseCandidateVersion("replay")).toBeNull();

    const makeSummary = (id: string, labels: string[], discarded = false): ExperimentSummary => ({
      id,
      title: id,
      labels: {},
      candidate_count: labels.length,
      run_count: 0,
      adoption_status: discarded ? "discarded" : "active",
      candidates: labels.map((label, i) => ({
        id: `${id}_c${i}`,
        label,
        kind: label === "replay" ? "replay" : "change",
        run_count: 0,
        passed_count: 0,
        failed_count: 0,
      })),
      created_at: "2026-12-16T00:00:00Z",
      updated_at: "2026-12-16T00:00:00Z",
    });

    const exps = [
      makeSummary("exp_a", ["v1 · a", "v2 · a refined"]),
      makeSummary("exp_b", ["v1 · b"]),
      makeSummary("exp_c", ["v1 · old", "v3 · discarded"], true),
    ];
    const convVersions = collectConversationVersionNumbers(exps);
    expect(convVersions).toEqual([1, 2]);

    const expBDiffs = makeDetail(["v1 · b"]).diffs;
    const missingB = computeMissingVersionsForDiffs(expBDiffs, convVersions);
    expect(missingB).toEqual(["v2"]);

    const tabItems = buildCandidateTabItems(expBDiffs, missingB);
    expect(tabItems.map((t) => (t.kind === "candidate" ? t.diff.label : `missing:${t.version}`))).toEqual([
      "v1 · b",
      "missing:v2",
    ]);

    // Missing earlier version interleaves in numeric order
    const expV2Only = makeDetail(["v2 · new"]).diffs;
    const tabItemsV2 = buildCandidateTabItems(expV2Only, ["v1"]);
    expect(tabItemsV2.map((t) => (t.kind === "candidate" ? t.diff.label : `missing:${t.version}`))).toEqual([
      "missing:v1",
      "v2 · new",
    ]);

    // Non-vN experiments do not get synthetic version tabs
    expect(computeMissingVersionsForDiffs(makeDetail(["custom-a"]).diffs, convVersions)).toEqual([]);
  });
});
