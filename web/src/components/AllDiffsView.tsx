import { useState } from "react";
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
  parseCandidateVersion,
  summarizeRunBadge,
} from "../lib/allDiffs";
import type { OriginalCollapseState } from "../lib/originalCollapse";
import { experimentViewedKey, type ViewedMap } from "../lib/viewedState";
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
  viewedMap: ViewedMap;
  onToggleViewed: (key: string) => void;
  onSetManyViewed: (keys: string[], viewed: boolean) => void;
  diffLayoutMode: "merged" | "split";
  onChangeDiffLayoutMode: (mode: "merged" | "split") => void;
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
  viewedMap,
  onToggleViewed,
  onSetManyViewed,
  diffLayoutMode,
  onChangeDiffLayoutMode,
  onSubmitComment,
  onDeleteComment,
}: AllDiffsViewProps) {
  const [collapsedSections, setCollapsedSections] = useState<Record<string, boolean>>({});
  const [expandedCardVersions, setExpandedCardVersions] = useState<Record<string, boolean>>({});
  const [globalDiffBaseMode, setGlobalDiffBaseMode] = useState<"baseline" | "parent">("baseline");
  const [globalVersionFilter, setGlobalVersionFilter] = useState<"adopted" | number>("adopted");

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

  const resolveExperimentDisplay = (summary: ExperimentSummary, detail: ExperimentDetail) => {
    const discarded = isDiscarded(summary, detail);
    const replayOnly = isAdhocReplayDetail(detail);
    const adoptedId = detail.adopted_candidate_id ?? summary.adopted_candidate_id ?? null;
    const defaultCand =
      (adoptedId && detail.diffs.some((d) => d.candidate_id === adoptedId)
        ? adoptedId
        : detail.diffs[detail.diffs.length - 1]?.candidate_id) ?? null;
    const overrideCand = selectedCandByExp[summary.id];
    const versionMatchedCand =
      globalVersionFilter === "adopted"
        ? null
        : [...detail.diffs]
            .reverse()
            .find(
              (d) =>
                d.kind !== "replay" &&
                d.label !== "replay" &&
                parseCandidateVersion(d.label) === globalVersionFilter,
            )?.candidate_id ?? null;
    const forcedMissingVersion =
      !discarded &&
      !replayOnly &&
      globalVersionFilter !== "adopted" &&
      versionMatchedCand === null
        ? `v${globalVersionFilter}`
        : null;
    const selectedCand =
      globalVersionFilter !== "adopted"
        ? (versionMatchedCand ?? defaultCand)
        : overrideCand && detail.diffs.some((d) => d.candidate_id === overrideCand)
          ? overrideCand
          : defaultCand;
    const activeDiff =
      (selectedCand && detail.diffs.find((d) => d.candidate_id === selectedCand)) ||
      detail.diffs[detail.diffs.length - 1] ||
      null;
    const vKey = forcedMissingVersion
      ? experimentViewedKey(summary.id, `missing:${forcedMissingVersion}`)
      : experimentViewedKey(summary.id, selectedCand);
    const isViewed = Boolean(viewedMap[vKey]);
    const useBaseline = globalDiffBaseMode === "baseline" && Boolean(activeDiff?.baseline_diff);
    const displayAdd = useBaseline
      ? (activeDiff?.baseline_diff?.added_lines ?? 0)
      : (activeDiff?.added_lines ?? 0);
    const displayDel = useBaseline
      ? (activeDiff?.baseline_diff?.removed_lines ?? 0)
      : (activeDiff?.removed_lines ?? 0);
    return {
      discarded,
      replayOnly,
      adoptedId,
      selectedCand,
      activeDiff,
      forcedMissingVersion,
      vKey,
      isViewed,
      displayAdd,
      displayDel,
    };
  };

  const renderSection = (
    summary: ExperimentSummary,
    detail: ExperimentDetail,
    isSecondary: boolean,
  ) => {
    const {
      discarded,
      replayOnly,
      adoptedId,
      selectedCand,
      forcedMissingVersion,
      vKey,
      isViewed,
    } = resolveExperimentDisplay(summary, detail);
    const missingVersions =
      discarded || replayOnly
        ? []
        : computeMissingVersionsForDiffs(detail.diffs, conversationVersions);
    const runBadge = summarizeRunBadge(detail.runs);
    const isCollapsed =
      collapsedSections[vKey] !== undefined
        ? Boolean(collapsedSections[vKey])
        : isViewed;
    const apiKind = detail.experiment.baseline.api_kind;
    const modelBadge =
      apiKind === "decisions"
        ? `${detail.experiment.baseline.model} · /v1/decisions`
        : detail.experiment.baseline.model;
    const showCardVersionStrip = Boolean(expandedCardVersions[summary.id]);
    const canToggleCardVersions = detail.diffs.length > 1;

    return (
      <section
        key={summary.id}
        id={`agg-exp-${summary.id}`}
        className={`as-agg-section ${isSecondary ? "is-replay" : ""} ${isViewed ? "is-viewed" : ""} ${isCollapsed ? "is-collapsed" : ""}`}
        data-testid={`agg-exp-${summary.id}`}
      >
        <header className="as-agg-head">
          <button
            type="button"
            className={`as-agg-collapse-btn ${!isCollapsed ? "is-open" : ""}`}
            aria-expanded={!isCollapsed}
            aria-label={isCollapsed ? "展开实验" : "折叠实验"}
            onClick={() =>
              setCollapsedSections((prev) => ({
                ...prev,
                [vKey]: !isCollapsed,
              }))
            }
          >
            <IconChevronDown />
          </button>
          <button
            type="button"
            className="as-agg-title-btn"
            data-testid={`agg-title-${summary.id}`}
            onClick={() => onJumpToExperimentDiff(summary.id)}
            title={`聚焦查看「${summary.title}」`}
          >
            <span className="as-agg-title">{summary.title}</span>
            <span
              className={`as-agg-model-tag ${apiKind === "decisions" ? "is-decisions" : ""}`}
            >
              {modelBadge}
            </span>
            {discarded && <span className="as-agg-replay-tag is-discarded">已放弃</span>}
            {!discarded && replayOnly && <span className="as-agg-replay-tag">临时回放</span>}
          </button>
          <div className="as-agg-head-actions">
            {canToggleCardVersions && (
              <button
                type="button"
                className={`as-tree-action-btn ${showCardVersionStrip ? "is-active" : ""}`}
                data-testid={`agg-versions-toggle-${summary.id}`}
                title="展开/收起此实验的历史版本标签"
                onClick={() =>
                  setExpandedCardVersions((prev) => ({
                    ...prev,
                    [summary.id]: !showCardVersionStrip,
                  }))
                }
              >
                版本 ({detail.diffs.length})
              </button>
            )}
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
              <label
                className={`as-viewed-pill ${isViewed ? "is-checked" : ""}`}
                data-testid={`agg-viewed-${summary.id}`}
                title={isViewed ? "取消已查看标记" : "标记为已查看并折叠"}
              >
                <input
                  type="checkbox"
                  checked={isViewed}
                  onChange={() => {
                    const next = !isViewed;
                    onToggleViewed(vKey);
                    setCollapsedSections((prev) => ({
                      ...prev,
                      [vKey]: next,
                    }));
                  }}
                />
                <span>已查看</span>
              </label>
            )}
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

        {!isCollapsed && (
          <DiffView
            experimentId={summary.id}
            diffs={detail.diffs}
            selectedCandidateId={selectedCand}
            adoptedCandidateId={discarded ? null : adoptedId}
            missingVersions={missingVersions}
            hideCandidateTabs={!showCardVersionStrip}
            compactAggregated
            diffBaseModeOverride={globalDiffBaseMode}
            diffLayoutMode={diffLayoutMode}
            forcedMissingVersion={forcedMissingVersion}
            onSelectCandidate={(candId) => {
              setGlobalVersionFilter("adopted");
              onSelectCandForExp(summary.id, candId);
            }}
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
            viewedMap={viewedMap}
            onToggleViewed={onToggleViewed}
            onSubmitComment={(params) => onSubmitComment(summary.id, params)}
            onDeleteComment={(reviewId) => onDeleteComment(summary.id, reviewId)}
          />
        )}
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

  const primaryViewedKeys = primaryItems.map(({ summary, detail }) => {
    const { vKey } = resolveExperimentDisplay(summary, detail);
    return {
      expId: summary.id,
      key: vKey,
    };
  });
  const viewedCount = primaryViewedKeys.filter((it) => Boolean(viewedMap[it.key])).length;
  const allPrimaryViewed = primaryViewedKeys.length > 0 && viewedCount === primaryViewedKeys.length;
  const progressPct =
    primaryViewedKeys.length > 0 ? Math.round((viewedCount / primaryViewedKeys.length) * 100) : 0;
  const hasAnyBaselineDiff = primaryItems.some(({ detail }) =>
    detail.diffs.some((d) => Boolean(d.baseline_diff)),
  );
  const hasAnyPairedHunk = primaryItems.some(({ detail }) =>
    detail.diffs.some((d) => {
      const hs = d.baseline_diff?.hunks ?? d.hunks;
      return hs.some((h) => !h.is_metadata_noise && h.before.length > 0 && h.after.length > 0);
    }),
  );
  const showUnifiedControls =
    hasAnyBaselineDiff || conversationVersions.length > 1 || hasAnyPairedHunk;

  return (
    <div className="as-agg-list" data-testid="all-diffs-view">
      {primaryItems.length > 0 && (
        <div className="as-agg-toolbar-card" data-testid="agg-review-progress">
          <div className="as-review-progress-row">
            <div className="as-review-progress-left">
              <span className={`as-review-progress-label ${allPrimaryViewed ? "is-done" : ""}`}>
                {allPrimaryViewed
                  ? `审阅完成：已查看 ${viewedCount}/${primaryItems.length} ✓`
                  : `审阅进度：已查看 ${viewedCount}/${primaryItems.length}`}
              </span>
              <span className="as-review-progress-track" aria-hidden="true">
                <span
                  className="as-review-progress-fill"
                  style={{ width: `${progressPct}%` }}
                />
              </span>
            </div>
            <button
              type="button"
              className="as-ghost-btn"
              data-testid="agg-mark-all-viewed"
              onClick={() => {
                const next = !allPrimaryViewed;
                onSetManyViewed(
                  primaryViewedKeys.map((it) => it.key),
                  next,
                );
                setCollapsedSections((prev) => {
                  const updated = { ...prev };
                  for (const it of primaryViewedKeys) {
                    updated[it.key] = next;
                  }
                  return updated;
                });
              }}
            >
              {allPrimaryViewed ? "取消全部已查看" : "全部标为已查看"}
            </button>
          </div>
          {showUnifiedControls && (
            <div className="as-agg-unified-controls" data-testid="agg-unified-controls">
              {hasAnyBaselineDiff && (
                <div
                  className="as-diff-mode-switch"
                  role="group"
                  aria-label="全局 Diff 对比基准"
                  data-testid="agg-diff-mode-switch"
                >
                  <button
                    type="button"
                    className={`as-diff-mode-btn ${globalDiffBaseMode === "baseline" ? "is-active" : ""}`}
                    data-testid="agg-diff-mode-baseline"
                    onClick={() => setGlobalDiffBaseMode("baseline")}
                    title="所有文件均展示相对线上基线的完整最终净改动"
                  >
                    相对基线（净改动）
                  </button>
                  <button
                    type="button"
                    className={`as-diff-mode-btn ${globalDiffBaseMode === "parent" ? "is-active" : ""}`}
                    data-testid="agg-diff-mode-parent"
                    onClick={() => setGlobalDiffBaseMode("parent")}
                    title="有父候选的版本展示相对上一版的增量改动"
                  >
                    相对上一版
                  </button>
                </div>
              )}
              {hasAnyPairedHunk && (
                <div
                  className="as-diff-mode-switch"
                  role="group"
                  aria-label="Diff 展示样式"
                  data-testid="agg-diff-layout-switch"
                >
                  <button
                    type="button"
                    className={`as-diff-mode-btn ${diffLayoutMode === "merged" ? "is-active" : ""}`}
                    data-testid="diff-layout-merged"
                    onClick={() => onChangeDiffLayoutMode("merged")}
                    title="单卡合并展示词级增删高亮，自动裁剪未改上下文"
                  >
                    合并词级
                  </button>
                  <button
                    type="button"
                    className={`as-diff-mode-btn ${diffLayoutMode === "split" ? "is-active" : ""}`}
                    data-testid="diff-layout-split"
                    onClick={() => onChangeDiffLayoutMode("split")}
                    title="经典上下红/绿双块对照展示"
                  >
                    上下分块
                  </button>
                </div>
              )}
              {conversationVersions.length > 1 && (
                <div
                  className="as-diff-mode-switch"
                  role="tablist"
                  aria-label="全局版本切换"
                  data-testid="agg-version-switch"
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={globalVersionFilter === "adopted"}
                    className={`as-diff-mode-btn ${globalVersionFilter === "adopted" ? "is-active" : ""}`}
                    data-testid="agg-version-adopted"
                    onClick={() => setGlobalVersionFilter("adopted")}
                    title="各实验均显示当前待落码定稿版本"
                  >
                    定稿
                  </button>
                  {conversationVersions.map((ver) => (
                    <button
                      key={ver}
                      type="button"
                      role="tab"
                      aria-selected={globalVersionFilter === ver}
                      className={`as-diff-mode-btn ${globalVersionFilter === ver ? "is-active" : ""}`}
                      data-testid={`agg-version-v${ver}`}
                      onClick={() => setGlobalVersionFilter(ver)}
                      title={`统一切换查看所有实验的 v${ver} 版本`}
                    >
                      v{ver}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      )}
      {primaryItems.length > 1 && (
        <div className="as-file-jump-bar" data-testid="agg-file-jump-bar">
          <span className="as-file-jump-label">文件 ({primaryItems.length})</span>
          {primaryItems.map(({ summary, detail }) => {
            const {
              activeDiff: active,
              forcedMissingVersion,
              vKey,
              isViewed,
              displayAdd,
              displayDel,
            } = resolveExperimentDisplay(summary, detail);
            const rawPath = active?.target_file ?? null;
            const label = rawPath ? rawPath.split("/").pop() || rawPath : summary.title;
            const fileUrl = active?.target_file_url ?? null;
            const activeNoChange = active && !forcedMissingVersion ? isNoChangeDiff(active) : false;
            const missing = computeMissingVersionsForDiffs(detail.diffs, conversationVersions);
            const latestMissing = missing.length > 0 ? missing[missing.length - 1] : null;
            return (
              <div key={summary.id} className="as-file-jump-item">
                <button
                  type="button"
                  className={`as-file-jump-pill ${activeNoChange || forcedMissingVersion ? "is-no-change" : ""} ${isViewed ? "is-viewed" : ""}`}
                  title={rawPath ?? summary.title}
                  onClick={() => {
                    setCollapsedSections((prev) =>
                      prev[vKey] ? { ...prev, [vKey]: false } : prev,
                    );
                    document
                      .getElementById(`agg-exp-${summary.id}`)
                      ?.scrollIntoView({ behavior: "smooth", block: "start" });
                  }}
                >
                  {isViewed && <span className="as-viewed-check">✓</span>}
                  <span className="as-file-jump-name">{label}</span>
                  {forcedMissingVersion ? (
                    <span className="as-delta-none">无 {forcedMissingVersion}</span>
                  ) : (
                    active &&
                    (activeNoChange ? (
                      <span className="as-delta-none">无改动</span>
                    ) : (
                      <span className="as-delta">
                        <span className="as-delta-add">+{displayAdd}</span>
                        <span className="as-delta-del">-{displayDel}</span>
                      </span>
                    ))
                  )}
                  {!forcedMissingVersion && !activeNoChange && latestMissing && (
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
