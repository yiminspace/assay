import type { CandidateDiffView, ExperimentDetail, ExperimentSummary } from "../types";
import { isAdhocReplayDetail } from "./allDiffs";

export interface OriginalCollapseState {
  defaultCollapsed: boolean;
  overrides: Record<string, boolean>;
}

export const INITIAL_ORIGINAL_COLLAPSE_STATE: OriginalCollapseState = {
  defaultCollapsed: false,
  overrides: {},
};

export function originalCollapseKey(
  experimentId: string,
  candidateId: string,
  hunkId: string,
): string {
  return `${experimentId}:${candidateId}:${hunkId}`;
}

export function isOriginalCollapsed(state: OriginalCollapseState, key: string): boolean {
  return state.overrides[key] ?? state.defaultCollapsed;
}

export function toggleSingleOriginal(
  state: OriginalCollapseState,
  key: string,
): OriginalCollapseState {
  const nextCollapsed = !isOriginalCollapsed(state, key);
  const nextOverrides = { ...state.overrides };
  if (nextCollapsed === state.defaultCollapsed) {
    delete nextOverrides[key];
  } else {
    nextOverrides[key] = nextCollapsed;
  }
  return {
    defaultCollapsed: state.defaultCollapsed,
    overrides: nextOverrides,
  };
}

export function areAllOriginalsCollapsed(
  state: OriginalCollapseState,
  visibleKeys: readonly string[],
): boolean {
  return visibleKeys.length > 0 && visibleKeys.every((key) => isOriginalCollapsed(state, key));
}

export function toggleAllOriginals(
  state: OriginalCollapseState,
  visibleKeys: readonly string[],
): OriginalCollapseState {
  const collapseAll = !areAllOriginalsCollapsed(state, visibleKeys);
  return {
    defaultCollapsed: collapseAll,
    overrides: {},
  };
}

export function resolveActiveDiff(
  diffs: readonly CandidateDiffView[],
  selectedCandidateId: string | null | undefined,
): CandidateDiffView | null {
  if (diffs.length === 0) return null;
  if (selectedCandidateId) {
    const found = diffs.find((d) => d.candidate_id === selectedCandidateId);
    if (found) return found;
  }
  return diffs[diffs.length - 1];
}

export function collectDiffTranslatedHunkKeys(
  experimentId: string,
  diffs: readonly CandidateDiffView[],
  selectedCandidateId: string | null | undefined,
): string[] {
  const activeDiff = resolveActiveDiff(diffs, selectedCandidateId);
  if (!activeDiff) return [];
  const sourceHunks = activeDiff.baseline_diff?.hunks ?? activeDiff.hunks;
  const keys: string[] = [];
  for (const hunk of sourceHunks) {
    if (hunk.translation_status === "ready" && !hunk.is_metadata_noise) {
      keys.push(originalCollapseKey(experimentId, activeDiff.candidate_id, hunk.hunk_id));
    }
  }
  return keys;
}

export function collectAggregatedTranslatedHunkKeys(
  experiments: readonly ExperimentSummary[],
  detailsByExpId: Readonly<Record<string, ExperimentDetail>>,
  selectedCandByExp: Readonly<Record<string, string>>,
  secondaryExpanded: boolean,
): string[] {
  const loadedWithDiffs: Array<{ summary: ExperimentSummary; detail: ExperimentDetail }> = [];
  for (const summary of experiments) {
    const detail = detailsByExpId[summary.id];
    if (detail && detail.diffs.length > 0) {
      loadedWithDiffs.push({ summary, detail });
    }
  }

  const isDiscarded = (summary: ExperimentSummary, detail: ExperimentDetail) =>
    (detail.adoption_status ?? summary.adoption_status) === "discarded";

  const primaryItems = loadedWithDiffs.filter(
    ({ summary, detail }) => !isDiscarded(summary, detail) && !isAdhocReplayDetail(detail),
  );
  const secondaryItems = loadedWithDiffs.filter(
    ({ summary, detail }) => isDiscarded(summary, detail) || isAdhocReplayDetail(detail),
  );
  const showSecondary = primaryItems.length === 0 || secondaryExpanded;
  const visibleItems = showSecondary ? [...primaryItems, ...secondaryItems] : primaryItems;

  const keys: string[] = [];
  for (const { summary, detail } of visibleItems) {
    const adoptedId = detail.adopted_candidate_id ?? summary.adopted_candidate_id ?? null;
    const defaultCand =
      (adoptedId && detail.diffs.some((d) => d.candidate_id === adoptedId)
        ? adoptedId
        : detail.diffs[detail.diffs.length - 1]?.candidate_id) ?? null;
    const overrideCand = selectedCandByExp[summary.id];
    const selectedCand =
      overrideCand && detail.diffs.some((d) => d.candidate_id === overrideCand)
        ? overrideCand
        : defaultCand;
    keys.push(...collectDiffTranslatedHunkKeys(summary.id, detail.diffs, selectedCand));
  }
  return keys;
}
