import type {
  DiffHunk,
  ExperimentDetail,
  ExperimentSummary,
  HostCapabilities,
} from "../types";
import {
  collectConversationVersionNumbers,
  computeMissingVersionsForDiffs,
  isAdhocReplayDetail,
  isNoChangeDiff,
  summarizeRunBadge,
} from "../lib/allDiffs";
import type { OriginalCollapseState } from "../lib/originalCollapse";
import { DiffView } from "./DiffView";
import { IconChevronDown, IconExternal } from "./Icons";

interface AllDiffsViewProps {
  experiments: ExperimentSummary[];
  detailsByExpId: Record<string, ExperimentDetail>;
  loadingExpIds: Set<string>;
  selectedCandByExp: Record<string, string>;
  onSelectCandForExp: (experimentId: string, candidateId: string | null) => void;
  secondaryExpanded: boolean;
  onToggleSecondaryExpanded: () => void;
  queuedReviewIds: Set<string>;
  capabilities: HostCapabilities;
  isWide: boolean;
  bilingualWide: boolean;
  translationConfigured: boolean;
  originalCollapse: OriginalCollapseState;
  onToggleHunkOriginal: (key: string) => void;
  onToggleBilingualWide: () => void;
  onRetryTranslation: (experimentId: string) => void;
  onOpenLink: (url: string) => void;
  onJumpToExperimentRuns: (experimentId: string) => void;
  onJumpToExperimentDiff: (experimentId: string) => void;
  onAdoptCandidate: (experimentId: string, candidateId: string) => void;
  onDiscardExperiment: (experimentId: string) => void;
  onRestoreExperiment: (experimentId: string) => void;
  onSubmitComment: (
    experimentId: string,
    params: {
      candidateId: string;
      hunk: DiffHunk;
      side: "before" | "after";
      lang: "zh" | "en";
      selectedQuote?: string;
      body: string;
      mode: "context" | "copy";
    },
  ) => Promise<void>;
  onDeleteComment: (experimentId: string, reviewId: string) => Promise<void>;
}

export function AllDiffsView({
  experiments,
  detailsByExpId,
  loadingExpIds,
  selectedCandByExp,
  onSelectCandForExp,
  secondaryExpanded,
  onToggleSecondaryExpanded,
  queuedReviewIds,
  capabilities,
  isWide,
  bilingualWide,
  translationConfigured,
  originalCollapse,
  onToggleHunkOriginal,
  onToggleBilingualWide,
  onRetryTranslation,
  onOpenLink,
  onJumpToExperimentRuns,
  onJumpToExperimentDiff,
  onAdoptCandidate,
  onDiscardExperiment,
  onRestoreExperiment,
  onSubmitComment,
  onDeleteComment,
}: AllDiffsViewProps) {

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
  const isAnyLoading = loadingExpIds.size > 0;
  const showSecondary = primaryItems.length === 0 || secondaryExpanded;
  const conversationVersions = collectConversationVersionNumbers(experiments, detailsByExpId);

  const renderSection = (
    summary: ExperimentSummary,
    detail: ExperimentDetail,
    isSecondary: boolean,
  ) => {
    const discarded = isDiscarded(summary, detail);
    const replayOnly = isAdhocReplayDetail(detail);
    const missingVersions =
      discarded || replayOnly
        ? []
        : computeMissingVersionsForDiffs(detail.diffs, conversationVersions);
    const runBadge = summarizeRunBadge(detail.runs);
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

    return (
      <section
        key={summary.id}
        id={`agg-exp-${summary.id}`}
        className={`as-agg-section ${isSecondary ? "is-replay" : ""}`}
        data-testid={`agg-exp-${summary.id}`}
      >
        <header className="as-agg-head">
          <button
            type="button"
            className="as-agg-title-btn"
            data-testid={`agg-title-${summary.id}`}
            onClick={() => onJumpToExperimentDiff(summary.id)}
            title={`聚焦查看「${summary.title}」`}
          >
            <span className="as-agg-title">{summary.title}</span>
            {discarded && <span className="as-agg-replay-tag is-discarded">已放弃</span>}
            {!discarded && replayOnly && <span className="as-agg-replay-tag">临时回放</span>}
          </button>
          <div className="as-agg-head-actions">
            <button
              type="button"
              className={`as-agg-runs-btn is-${runBadge.tone}`}
              data-testid={`agg-runs-jump-${summary.id}`}
              onClick={() => onJumpToExperimentRuns(summary.id)}
              title={`查看「${summary.title}」的运行结果`}
            >
              <span>{runBadge.label}</span>
              <span className="as-agg-runs-arrow" aria-hidden="true">
                →
              </span>
            </button>
            {!discarded && !replayOnly && (
              <button
                type="button"
                className="as-tree-action-btn"
                data-testid={`agg-discard-${summary.id}`}
                title="标为已放弃（保留历史，移出待落码清单）"
                onClick={() => onDiscardExperiment(summary.id)}
              >
                放弃
              </button>
            )}
            {discarded && (
              <button
                type="button"
                className="as-tree-action-btn is-restore"
                data-testid={`agg-restore-${summary.id}`}
                title="恢复到待落码清单"
                onClick={() => onRestoreExperiment(summary.id)}
              >
                恢复
              </button>
            )}
          </div>
        </header>

        <DiffView
          experimentId={summary.id}
          diffs={detail.diffs}
          selectedCandidateId={selectedCand}
          adoptedCandidateId={discarded ? null : adoptedId}
          missingVersions={missingVersions}
          onSelectCandidate={(candId) => onSelectCandForExp(summary.id, candId)}
          onAdoptCandidate={(candId) => {
            onSelectCandForExp(summary.id, null);
            onAdoptCandidate(summary.id, candId);
          }}
          reviews={detail.reviews}
          queuedReviewIds={queuedReviewIds}
          capabilities={capabilities}
          isWide={isWide}
          bilingualWide={bilingualWide}
          translationConfigured={translationConfigured}
          originalCollapse={originalCollapse}
          onToggleHunkOriginal={onToggleHunkOriginal}
          onToggleBilingualWide={onToggleBilingualWide}
          onRetryTranslation={() => onRetryTranslation(summary.id)}
          onOpenLink={onOpenLink}
          onSubmitComment={(params) => onSubmitComment(summary.id, params)}
          onDeleteComment={(reviewId) => onDeleteComment(summary.id, reviewId)}
        />
      </section>
    );
  };

  if (loadedWithDiffs.length === 0) {
    if (isAnyLoading) {
      return <div className="as-empty">加载本对话改动中…</div>;
    }
    return (
      <div className="as-empty" data-testid="diff-empty">
        当前对话还没有 Prompt 候选改动。使用 <code>assay candidate create</code> 创建候选后，这里会自动汇总展示中文 Diff。
      </div>
    );
  }

  const secondaryLabel = secondaryItems.some(({ summary, detail }) => isDiscarded(summary, detail))
    ? `已放弃 / 临时回放 (${secondaryItems.length})`
    : `临时回放 (${secondaryItems.length})`;

  return (
    <div className="as-agg-list" data-testid="all-diffs-view">
      {primaryItems.length > 1 && (
        <div className="as-file-jump-bar" data-testid="agg-file-jump-bar">
          <span className="as-file-jump-label">文件 ({primaryItems.length})</span>
          {primaryItems.map(({ summary, detail }) => {
            const adoptedId = detail.adopted_candidate_id ?? summary.adopted_candidate_id ?? null;
            const overrideCand = selectedCandByExp[summary.id];
            const active =
              (overrideCand && detail.diffs.find((d) => d.candidate_id === overrideCand)) ||
              (adoptedId && detail.diffs.find((d) => d.candidate_id === adoptedId)) ||
              detail.diffs[detail.diffs.length - 1];
            const rawPath = active?.target_file ?? null;
            const label = rawPath ? rawPath.split("/").pop() || rawPath : summary.title;
            const fileUrl = active?.target_file_url ?? null;
            const activeNoChange = active ? isNoChangeDiff(active) : false;
            const missing = computeMissingVersionsForDiffs(detail.diffs, conversationVersions);
            const latestMissing = missing.length > 0 ? missing[missing.length - 1] : null;
            return (
              <div key={summary.id} className="as-file-jump-item">
                <button
                  type="button"
                  className={`as-file-jump-pill ${activeNoChange ? "is-no-change" : ""}`}
                  title={rawPath ?? summary.title}
                  onClick={() =>
                    document
                      .getElementById(`agg-exp-${summary.id}`)
                      ?.scrollIntoView({ behavior: "smooth", block: "start" })
                  }
                >
                  <span className="as-file-jump-name">{label}</span>
                  {active &&
                    (activeNoChange ? (
                      <span className="as-delta-none">无改动</span>
                    ) : (
                      <span className="as-delta">
                        <span className="as-delta-add">+{active.added_lines}</span>
                        <span className="as-delta-del">-{active.removed_lines}</span>
                      </span>
                    ))}
                  {!activeNoChange && latestMissing && (
                    <span className="as-delta-none">无 {latestMissing}</span>
                  )}
                </button>
                {fileUrl && (
                  <button
                    type="button"
                    className="as-file-jump-ext"
                    title={fileUrl}
                    aria-label={`在外部打开 ${label}`}
                    onClick={() => onOpenLink(fileUrl)}
                  >
                    <IconExternal />
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
      {primaryItems.map(({ summary, detail }) => renderSection(summary, detail, false))}

      {secondaryItems.length > 0 && (
        <div className="as-agg-replay-group" data-testid="agg-replays-group">
          {primaryItems.length > 0 && (
            <button
              type="button"
              className={`as-agg-replay-toggle ${showSecondary ? "is-open" : ""}`}
              data-testid="agg-replays-toggle"
              aria-expanded={showSecondary}
              onClick={onToggleSecondaryExpanded}
            >
              <IconChevronDown />
              <span>{secondaryLabel}</span>
            </button>
          )}
          {showSecondary && (
            <div className="as-agg-replay-items">
              {secondaryItems.map(({ summary, detail }) => renderSection(summary, detail, true))}
            </div>
          )}
        </div>
      )}

      {isAnyLoading && <div className="as-agg-loading">正在加载其余实验改动…</div>}
    </div>
  );
}
