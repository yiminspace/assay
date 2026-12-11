import type { CandidateTreeNode, ExperimentSummary } from "../types";

export interface FlatTreeNode {
  node: CandidateTreeNode;
  depth: number;
  prefix: string;
  isAdopted: boolean;
}

export function isSummaryReplayOnly(exp: ExperimentSummary): boolean {
  const nodes = exp.candidates ?? [];
  return nodes.length > 0 && nodes.every((n) => n.kind === "replay" || n.label === "replay");
}

export function isSummaryDiscarded(exp: ExperimentSummary): boolean {
  return exp.adoption_status === "discarded";
}

export function isSummaryPromotable(exp: ExperimentSummary): boolean {
  if (isSummaryDiscarded(exp) || isSummaryReplayOnly(exp)) {
    return false;
  }
  const nodes = exp.candidates;
  if (nodes) {
    return nodes.some((n) => n.kind !== "replay" && n.label !== "replay");
  }
  return exp.candidate_count > 0;
}

export function partitionExperimentsForTree(experiments: ExperimentSummary[]): {
  active: ExperimentSummary[];
  secondary: ExperimentSummary[];
  promotableCount: number;
} {
  const active: ExperimentSummary[] = [];
  const secondary: ExperimentSummary[] = [];
  let promotableCount = 0;

  for (const exp of experiments) {
    if (isSummaryDiscarded(exp) || isSummaryReplayOnly(exp)) {
      secondary.push(exp);
    } else {
      active.push(exp);
      if (isSummaryPromotable(exp)) {
        promotableCount += 1;
      }
    }
  }
  return { active, secondary, promotableCount };
}

export function flattenCandidateTree(
  nodes: CandidateTreeNode[],
  adoptedCandidateId?: string | null,
): FlatTreeNode[] {
  if (nodes.length === 0) return [];

  const byId = new Map<string, CandidateTreeNode>();
  for (const n of nodes) {
    byId.set(n.id, n);
  }

  const childrenMap = new Map<string, CandidateTreeNode[]>();
  const roots: CandidateTreeNode[] = [];
  for (const n of nodes) {
    if (n.parent_id && n.parent_id !== n.id && byId.has(n.parent_id)) {
      const list = childrenMap.get(n.parent_id) ?? [];
      list.push(n);
      childrenMap.set(n.parent_id, list);
    } else {
      roots.push(n);
    }
  }

  const visited = new Set<string>();
  const out: FlatTreeNode[] = [];

  const visit = (node: CandidateTreeNode, depth: number, guides: boolean[], isLast: boolean) => {
    if (visited.has(node.id)) return;
    visited.add(node.id);

    const lead = guides.map((cont) => (cont ? "│ " : "  ")).join("");
    const branch = isLast ? "└─" : "├─";
    out.push({
      node,
      depth,
      prefix: `${lead}${branch}`,
      isAdopted: Boolean(adoptedCandidateId && node.id === adoptedCandidateId),
    });

    const kids = childrenMap.get(node.id) ?? [];
    kids.forEach((child, idx) => {
      visit(child, depth + 1, [...guides, !isLast], idx === kids.length - 1);
    });
  };

  roots.forEach((root, idx) => {
    visit(root, 0, [], idx === roots.length - 1);
  });

  // Safety fallback for cycles where no root was reached
  for (const n of nodes) {
    if (!visited.has(n.id)) {
      visit(n, 0, [], true);
    }
  }

  return out;
}

export function formatNodeRunStat(node: CandidateTreeNode): string {
  if (node.run_count === 0) return "";
  if (node.passed_count > 0 || node.failed_count > 0) {
    return `${node.passed_count}/${node.run_count}`;
  }
  return `${node.run_count} 运行`;
}
