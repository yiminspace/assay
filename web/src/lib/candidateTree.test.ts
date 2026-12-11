import { describe, expect, it } from "vitest";
import type { CandidateTreeNode, ExperimentSummary } from "../types";
import {
  flattenCandidateTree,
  formatNodeRunStat,
  isSummaryPromotable,
  partitionExperimentsForTree,
} from "./candidateTree";

function makeNode(
  id: string,
  label: string,
  overrides: Partial<CandidateTreeNode> = {},
): CandidateTreeNode {
  return {
    id,
    label,
    kind: "change",
    run_count: 0,
    passed_count: 0,
    failed_count: 0,
    ...overrides,
  };
}

function makeExp(
  id: string,
  candidates: CandidateTreeNode[],
  overrides: Partial<ExperimentSummary> = {},
): ExperimentSummary {
  return {
    id,
    title: `Exp ${id}`,
    labels: {},
    candidate_count: candidates.length,
    run_count: 0,
    adoption_status: "active",
    candidates,
    created_at: "2026-12-11T00:00:00Z",
    updated_at: "2026-12-11T00:00:00Z",
    ...overrides,
  };
}

describe("candidateTree helpers", () => {
  it("builds a branched DFS tree with parent_id indentation and adopted flag", () => {
    const nodes = [
      makeNode("c1", "v1 · initial"),
      makeNode("c2", "v2 · refined", { parent_id: "c1" }),
      makeNode("c3", "alt · fallback"),
    ];
    const flat = flattenCandidateTree(nodes, "c2");
    expect(flat.map((r) => [r.node.id, r.depth, r.prefix, r.isAdopted])).toEqual([
      ["c1", 0, "├─", false],
      ["c2", 1, "│ └─", true],
      ["c3", 0, "└─", false],
    ]);
  });

  it("partitions active promotable experiments from discarded and replay-only experiments", () => {
    const e1 = makeExp("e1", [makeNode("c1", "v1")], { adopted_candidate_id: "c1" });
    const e2 = makeExp("e2", [makeNode("c2", "v1")], { adoption_status: "discarded" });
    const e3 = makeExp("e3", [makeNode("c3", "replay", { kind: "replay" })]);
    const e4 = makeExp("e4", []);

    const { active, secondary, promotableCount } = partitionExperimentsForTree([e1, e2, e3, e4]);
    expect(active.map((e) => e.id)).toEqual(["e1", "e4"]);
    expect(secondary.map((e) => e.id)).toEqual(["e2", "e3"]);
    expect(promotableCount).toBe(1);
    expect(isSummaryPromotable(e1)).toBe(true);
    expect(isSummaryPromotable(e2)).toBe(false);
    expect(isSummaryPromotable(e3)).toBe(false);
    expect(isSummaryPromotable(e4)).toBe(false);
  });

  it("formats compact run stats per candidate node", () => {
    expect(formatNodeRunStat(makeNode("c1", "v1"))).toBe("");
    expect(formatNodeRunStat(makeNode("c1", "v1", { run_count: 3, passed_count: 2, failed_count: 1 }))).toBe("2/3");
    expect(formatNodeRunStat(makeNode("c1", "v1", { run_count: 2 }))).toBe("2 运行");
  });
});
