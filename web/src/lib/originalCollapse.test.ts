import { describe, expect, it } from "vitest";
import type { DiffHunk, ExperimentDetail, ExperimentSummary, TranslationStatus } from "../types";
import {
  INITIAL_ORIGINAL_COLLAPSE_STATE,
  areAllOriginalsCollapsed,
  collectAggregatedTranslatedHunkKeys,
  collectDiffTranslatedHunkKeys,
  isOriginalCollapsed,
  originalCollapseKey,
  toggleAllOriginals,
  toggleSingleOriginal,
} from "./originalCollapse";

function makeHunk(hunkId: string, status: TranslationStatus): DiffHunk {
  return {
    hunk_id: hunkId,
    content_hash: `hash_${hunkId}`,
    index: 0,
    before_start: 1,
    before_count: 1,
    after_start: 1,
    after_count: 1,
    collapsed_before_lines: 0,
    before: "before",
    after: "after",
    before_segments: [],
    after_segments: [],
    translation_status: status,
    before_zh: "修改前",
    after_zh: "修改后",
  };
}

function makeSummary(id: string, adoptionStatus?: "active" | "discarded"): ExperimentSummary {
  return {
    id,
    title: `Exp ${id}`,
    labels: {},
    candidate_count: 1,
    run_count: 0,
    adoption_status: adoptionStatus,
    created_at: "2026-12-15T00:00:00Z",
    updated_at: "2026-12-15T00:00:00Z",
  };
}

function makeDetail(
  expId: string,
  candId: string,
  hunks: DiffHunk[],
  opts?: { kind?: "change" | "replay"; adoptionStatus?: "active" | "discarded" },
): ExperimentDetail {
  return {
    experiment: {
      id: expId,
      title: `Exp ${expId}`,
      labels: {},
      baseline: { api_kind: "responses", model: "gpt" },
      created_at: "2026-12-15T00:00:00Z",
      updated_at: "2026-12-15T00:00:00Z",
    },
    adoption_status: opts?.adoptionStatus,
    candidates: [],
    diffs: [
      {
        candidate_id: candId,
        label: opts?.kind === "replay" ? "replay" : "v1",
        kind: opts?.kind,
        rationale: "",
        added_lines: 1,
        removed_lines: 1,
        total_lines: 2,
        pending_translations: 0,
        failed_translations: 0,
        hunks,
        other_changes: [],
      },
    ],
    runs: [],
    reviews: [],
  };
}

describe("originalCollapse helpers", () => {
  it("keeps originals expanded by default and toggles all in one click", () => {
    const keys = [
      originalCollapseKey("exp_1", "cand_1", "hunk_1"),
      originalCollapseKey("exp_1", "cand_1", "hunk_2"),
      originalCollapseKey("exp_2", "cand_2", "hunk_1"),
    ];

    expect(areAllOriginalsCollapsed(INITIAL_ORIGINAL_COLLAPSE_STATE, keys)).toBe(false);
    expect(isOriginalCollapsed(INITIAL_ORIGINAL_COLLAPSE_STATE, keys[0])).toBe(false);

    // Collapse all
    const collapsed = toggleAllOriginals(INITIAL_ORIGINAL_COLLAPSE_STATE, keys);
    expect(collapsed.defaultCollapsed).toBe(true);
    expect(areAllOriginalsCollapsed(collapsed, keys)).toBe(true);
    // Even newly loaded hunks default to collapsed
    expect(isOriginalCollapsed(collapsed, originalCollapseKey("exp_3", "cand_3", "hunk_9"))).toBe(
      true,
    );

    // Expand all again
    const expanded = toggleAllOriginals(collapsed, keys);
    expect(expanded.defaultCollapsed).toBe(false);
    expect(areAllOriginalsCollapsed(expanded, keys)).toBe(false);
  });

  it("reconciles single-hunk overrides with toggleAllOriginals", () => {
    const k1 = originalCollapseKey("exp_1", "cand_1", "hunk_1");
    const k2 = originalCollapseKey("exp_1", "cand_1", "hunk_2");
    const keys = [k1, k2];

    // Collapse all, then selectively expand k1
    const allCollapsed = toggleAllOriginals(INITIAL_ORIGINAL_COLLAPSE_STATE, keys);
    const k1Expanded = toggleSingleOriginal(allCollapsed, k1);
    expect(isOriginalCollapsed(k1Expanded, k1)).toBe(false);
    expect(isOriginalCollapsed(k1Expanded, k2)).toBe(true);
    expect(areAllOriginalsCollapsed(k1Expanded, keys)).toBe(false);

    // Clicking global toggle while mixed collapses everything again and clears overrides
    const reCollapsed = toggleAllOriginals(k1Expanded, keys);
    expect(reCollapsed).toEqual({ defaultCollapsed: true, overrides: {} });
    expect(areAllOriginalsCollapsed(reCollapsed, keys)).toBe(true);

    // Toggling k1 back to match default removes the redundant override entry
    const k1CollapsedAgain = toggleSingleOriginal(k1Expanded, k1);
    expect(k1CollapsedAgain.overrides).toEqual({});
  });

  it("collects only ready translated hunks from single and aggregated views", () => {
    const d1 = makeDetail("exp_1", "cand_1", [
      makeHunk("h1", "ready"),
      makeHunk("h2", "pending"),
      makeHunk("h3", "failed"),
    ]);
    const d2 = makeDetail("exp_2", "cand_2", [makeHunk("h1", "ready")], {
      adoptionStatus: "discarded",
    });

    expect(collectDiffTranslatedHunkKeys("exp_1", d1.diffs, "cand_1")).toEqual([
      "exp_1:cand_1:h1",
    ]);

    const summaries = [makeSummary("exp_1"), makeSummary("exp_2", "discarded")];
    const byId = { exp_1: d1, exp_2: d2 };

    // Secondary group collapsed -> only primary translated hunks
    expect(collectAggregatedTranslatedHunkKeys(summaries, byId, {}, false)).toEqual([
      "exp_1:cand_1:h1",
    ]);
    // Secondary group expanded -> includes discarded experiment translated hunks too
    expect(collectAggregatedTranslatedHunkKeys(summaries, byId, {}, true)).toEqual([
      "exp_1:cand_1:h1",
      "exp_2:cand_2:h1",
    ]);
  });
});
