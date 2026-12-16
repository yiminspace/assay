import { describe, expect, it } from "vitest";
import type { ExperimentDetail, RunRecord } from "../types";
import { isAdhocReplayDetail, isNoChangeDiff, summarizeRunBadge } from "../lib/allDiffs";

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
});
