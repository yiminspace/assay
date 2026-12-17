import { useEffect, useMemo, useState } from "react";
import type {
  CandidateDiffView,
  DiffHunk,
  HostCapabilities,
  InlineSegment,
  ReviewComment,
} from "../types";
import { buildCandidateTabItems, isNoChangeDiff } from "../lib/allDiffs";
import { resolveComposerKeyAction } from "../lib/composerKeys";
import { parseMarkdownLinks } from "../lib/format";
import { groupHunksByFile } from "../lib/fileGroups";
import { extractMarkdownLinks, resolveHunkLinks } from "../lib/hunkLinks";
import {
  computeInlineDiff,
  computeMergedInlineDiff,
  trimMergedDiffContext,
} from "../lib/inlineDiff";
import {
  isOriginalCollapsed,
  originalCollapseKey,
  type OriginalCollapseState,
} from "../lib/originalCollapse";
import { fileViewedKey, type ViewedMap } from "../lib/viewedState";
import { IconCheck, IconChevronDown, IconExternal, IconPlus, IconRefresh, IconX } from "./Icons";

interface ComposerAnchor {
  hunkId: string;
  side: "before" | "after";
  lang: "zh" | "en";
  selectedQuote?: string;
}

interface DiffViewProps {
  experimentId: string;
  diffs: CandidateDiffView[];
  selectedCandidateId: string | null;
  adoptedCandidateId?: string | null;
  missingVersions?: string[];
  selectionResetNonce?: number;
  onSelectCandidate: (candidateId: string) => void;
  onAdoptCandidate?: (candidateId: string) => void;
  reviews: ReviewComment[];
  queuedReviewIds: Set<string>;
  capabilities: HostCapabilities;
  isWide: boolean;
  bilingualWide: boolean;
  translationConfigured: boolean;
  originalCollapse: OriginalCollapseState;
  onToggleHunkOriginal: (key: string) => void;
  onToggleBilingualWide: () => void;
  onRetryTranslation: () => void;
  onOpenLink: (url: string) => void;
  viewedMap?: ViewedMap;
  onToggleViewed?: (key: string) => void;
  hideCandidateTabs?: boolean;
  compactAggregated?: boolean;
  diffBaseModeOverride?: "baseline" | "parent";
  diffLayoutMode?: "merged" | "split";
  onChangeDiffLayoutMode?: (mode: "merged" | "split") => void;
  forcedMissingVersion?: string | null;
  onSubmitComment: (params: {
    candidateId: string;
    hunk: DiffHunk;
    side: "before" | "after";
    lang: "zh" | "en";
    selectedQuote?: string;
    body: string;
    mode: "context" | "copy";
  }) => Promise<void>;
  onDeleteComment: (reviewId: string) => Promise<void>;
}

export function DiffView({
  experimentId,
  diffs,
  selectedCandidateId,
  adoptedCandidateId,
  missingVersions,
  selectionResetNonce,
  onSelectCandidate,
  onAdoptCandidate,
  reviews,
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
  viewedMap,
  onToggleViewed,
  hideCandidateTabs = false,
  compactAggregated = false,
  diffBaseModeOverride,
  diffLayoutMode = "merged",
  onChangeDiffLayoutMode,
  forcedMissingVersion = null,
  onSubmitComment,
  onDeleteComment,
}: DiffViewProps) {
  const [expandedLargeHunks, setExpandedLargeHunks] = useState<Record<string, boolean>>({});
  const [collapsedFileGroups, setCollapsedFileGroups] = useState<Record<string, boolean>>({});
  const [expandedNoiseGroups, setExpandedNoiseGroups] = useState<Record<string, boolean>>({});
  const [localDiffBaseMode, setLocalDiffBaseMode] = useState<"baseline" | "parent">("baseline");
  const diffBaseMode = diffBaseModeOverride ?? localDiffBaseMode;
  const [composerAnchor, setComposerAnchor] = useState<ComposerAnchor | null>(null);
  const [draftText, setDraftText] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [selectedMissingVersion, setSelectedMissingVersion] = useState<string | null>(null);

  const resolvedIdx = useMemo(() => {
    if (diffs.length === 0) return 0;
    if (selectedCandidateId) {
      const idx = diffs.findIndex((d) => d.candidate_id === selectedCandidateId);
      if (idx >= 0) return idx;
    }
    return diffs.length - 1;
  }, [diffs, selectedCandidateId]);
  const activeDiff = diffs.length > 0 ? diffs[resolvedIdx] : null;
  const activeCandidateId = activeDiff?.candidate_id ?? null;

  useEffect(() => {
    setComposerAnchor(null);
    setDraftText("");
  }, [activeCandidateId]);

  useEffect(() => {
    setSelectedMissingVersion(null);
  }, [experimentId, selectedCandidateId, selectionResetNonce]);

  const missingVersionsKey = (missingVersions ?? []).join("\u0000");
  useEffect(() => {
    setSelectedMissingVersion((prev) => {
      if (!prev) return null;
      const list = missingVersionsKey ? missingVersionsKey.split("\u0000") : [];
      return list.includes(prev) ? prev : null;
    });
  }, [missingVersionsKey]);

  const useBaselineDiff = Boolean(
    activeDiff?.baseline_diff && diffBaseMode === "baseline",
  );
  const effectiveHunks = useMemo(() => {
    if (!activeDiff) return [];
    return useBaselineDiff && activeDiff.baseline_diff
      ? activeDiff.baseline_diff.hunks
      : activeDiff.hunks;
  }, [activeDiff, useBaselineDiff]);

  const zhSegmentsByHunk = useMemo(() => {
    const map = new Map<
      string,
      { beforeSegments: InlineSegment[]; afterSegments: InlineSegment[] }
    >();
    if (!activeDiff) return map;
    for (const h of effectiveHunks) {
      if (h.translation_status === "ready") {
        map.set(h.hunk_id, computeInlineDiff(h.before_zh, h.after_zh));
      }
    }
    return map;
  }, [activeDiff, effectiveHunks]);

  const rationaleLinks = useMemo(
    () => (activeDiff ? extractMarkdownLinks(activeDiff.rationale) : []),
    [activeDiff],
  );

  const fileGrouping = useMemo(
    () =>
      activeDiff
        ? groupHunksByFile(effectiveHunks, activeDiff.target_file, activeDiff.target_file_url)
        : { grouped: false, groups: [] },
    [activeDiff, effectiveHunks],
  );

  if (!activeDiff) {
    return (
      <div className="as-empty" data-testid="diff-empty">
        当前实验还没有 Prompt 候选改动。使用 <code>assay candidate create</code> 创建候选后，这里会自动展示中文 Diff。
      </div>
    );
  }

  const candidateReviews = reviews.filter((r) => r.candidate_id === activeDiff.candidate_id);
  const submitMode: "context" | "copy" = capabilities.canUpdateContext ? "context" : "copy";
  const effectiveAddedLines =
    useBaselineDiff && activeDiff.baseline_diff
      ? activeDiff.baseline_diff.added_lines
      : activeDiff.added_lines;
  const effectiveRemovedLines =
    useBaselineDiff && activeDiff.baseline_diff
      ? activeDiff.baseline_diff.removed_lines
      : activeDiff.removed_lines;
  const effectivePendingTranslations =
    useBaselineDiff && activeDiff.baseline_diff
      ? activeDiff.baseline_diff.pending_translations
      : activeDiff.pending_translations;
  const effectiveFailedTranslations =
    useBaselineDiff && activeDiff.baseline_diff
      ? activeDiff.baseline_diff.failed_translations
      : activeDiff.failed_translations;
  const semanticHunkCount = effectiveHunks.filter((h) => !h.is_metadata_noise).length;
  const noiseHunkCount = effectiveHunks.length - semanticHunkCount;
  const promptHunkCount = effectiveHunks.filter((h) => h.before_start > 0 || h.after_start > 0).length;
  const allHunksHaveExplicitNotes =
    effectiveHunks.length > 0 && effectiveHunks.every((h) => Boolean(h.note?.trim()));
  const inlineSingleRationale =
    effectiveHunks.length === 1 && !effectiveHunks[0].note?.trim() && activeDiff.rationale.trim() !== "";
  const showTopRationale =
    activeDiff.rationale.trim() !== "" && !allHunksHaveExplicitNotes && !inlineSingleRationale;

  const openComposerFor = (hunkId: string, side: "before" | "after", lang: "zh" | "en") => {
    if (
      composerAnchor &&
      composerAnchor.hunkId === hunkId &&
      composerAnchor.side === side &&
      composerAnchor.lang === lang
    ) {
      setComposerAnchor(null);
      return;
    }
    const sel =
      typeof window !== "undefined" ? window.getSelection()?.toString().trim() ?? "" : "";
    const selectedQuote = sel.length > 0 && sel.length <= 280 ? sel : undefined;
    setComposerAnchor({ hunkId, side, lang, selectedQuote });
    setDraftText("");
  };

  const handleSubmit = async (hunk: DiffHunk) => {
    const trimmed = draftText.trim();
    if (!trimmed || submitting || !composerAnchor) return;
    const submittedAnchor = composerAnchor;
    setSubmitting(true);
    try {
      await onSubmitComment({
        candidateId: activeDiff.candidate_id,
        hunk,
        side: submittedAnchor.side,
        lang: submittedAnchor.lang,
        selectedQuote: submittedAnchor.selectedQuote,
        body: trimmed,
        mode: submitMode,
      });
      setComposerAnchor((prev) => {
        const same =
          prev &&
          prev.hunkId === submittedAnchor.hunkId &&
          prev.side === submittedAnchor.side &&
          prev.lang === submittedAnchor.lang;
        if (same) {
          setDraftText("");
          return null;
        }
        return prev;
      });
    } finally {
      setSubmitting(false);
    }
  };

  const renderMarkdownText = (text: string) =>
    parseMarkdownLinks(text).map((part, idx) =>
      part.kind === "link" && part.href ? (
        <button
          key={idx}
          type="button"
          className="as-inline-link"
          onClick={() => onOpenLink(part.href!)}
        >
          {part.text}
        </button>
      ) : (
        <span key={idx}>{part.text}</span>
      ),
    );

  // Filter any legacy oversized raw JSON strings defensively in case an older DB entry has one
  const visibleOtherChanges = activeDiff.other_changes.filter((chg) => chg.length <= 160);

  const renderHunk = (hunk: DiffHunk, hunkIdx: number) => {
    const hasZh = hunk.translation_status === "ready";
    const origKey = originalCollapseKey(experimentId, activeDiff.candidate_id, hunk.hunk_id);
    const showOrig = !isOriginalCollapsed(originalCollapse, origKey);
    const isComposing = composerAnchor?.hunkId === hunk.hunk_id;
    const hunkReviews = candidateReviews.filter((r) => r.hunk_id === hunk.hunk_id);
    const zhInline = zhSegmentsByHunk.get(hunk.hunk_id) ?? {
      beforeSegments: [],
      afterSegments: [],
    };
    const primarySide: "before" | "after" =
      (hasZh ? zhInline.afterSegments.length > 0 : hunk.after_segments.length > 0)
        ? "after"
        : "before";
    const isToolHunk = hunk.before_start === 0 && hunk.after_start === 0;
    const hunkLinks = resolveHunkLinks(
      hunk,
      rationaleLinks,
      promptHunkCount,
      hunk.file_path ?? activeDiff.target_file,
    );
    const hunkNote = hunk.note?.trim() || (inlineSingleRationale ? activeDiff.rationale.trim() : "");
    const locText = isToolHunk
      ? hunk.section_label || "工具 Schema"
      : `L${hunk.before_start} → L${hunk.after_start}`;
    const maxLines = Math.max(hunk.before_count, hunk.after_count);
    const maxChars = Math.max(
      hunk.before.length,
      hunk.after.length,
      hunk.before_zh.length,
      hunk.after_zh.length,
    );
    const isSingleParagraphEdit =
      maxLines <= 3 && hunk.before.trim().length > 0 && hunk.after.trim().length > 0;
    const isOversized = isSingleParagraphEdit
      ? maxChars > 3200
      : maxLines > 18 || maxChars > 1400;
    const largeKey = `${activeDiff.candidate_id}:${hunk.hunk_id}`;
    const isClamped = isOversized && !expandedLargeHunks[largeKey];

    return (
      <section
        key={hunk.hunk_id}
        className="as-hunk-wrap"
        data-testid={`hunk-${hunk.hunk_id}`}
      >
        {hunk.collapsed_before_lines > 0 && (
          <div className="as-collapsed-divider">
            <span>省略 {hunk.collapsed_before_lines} 行未改动上下文</span>
          </div>
        )}

        <div className="as-hunk-card">
          <header className="as-hunk-head">
            <div className="as-hunk-head-left">
              <span className="as-hunk-loc">
                {activeDiff.hunks.length > 1 ? `#${hunkIdx + 1} · ` : ""}
                {locText}
              </span>
              {!isToolHunk && hunk.section_label && (
                <span className="as-hunk-section" title={hunk.section_label}>
                  {hunk.section_label}
                </span>
              )}
              {hunkLinks.map((lnk, li) => (
                <button
                  key={li}
                  type="button"
                  className="as-hunk-src-link"
                  data-testid={`hunk-link-${hunk.hunk_id}-${li}`}
                  onClick={() => onOpenLink(lnk.href)}
                  title={lnk.href}
                >
                  <span>{lnk.text}</span>
                  <IconExternal />
                </button>
              ))}
              {hunkReviews.length > 0 && (
                <span className="as-hunk-rev-badge">{hunkReviews.length} 评论</span>
              )}
            </div>
            <div className="as-hunk-actions">
              {hunk.translation_status === "pending" && (
                <span className="as-hunk-state">翻译中…</span>
              )}
              {hunk.translation_status === "failed" && (
                <button
                  type="button"
                  className="as-mini-btn is-error"
                  onClick={onRetryTranslation}
                >
                  重试译文
                </button>
              )}
              {hasZh && (!showOrig || !(isWide && bilingualWide)) && (
                <button
                  type="button"
                  className="as-mini-btn"
                  data-testid={`toggle-orig-${hunk.hunk_id}`}
                  onClick={() => onToggleHunkOriginal(origKey)}
                >
                  {showOrig ? "收起原文" : "展开原文"}
                </button>
              )}
            </div>
          </header>

          {hunkNote && (
            <div className="as-hunk-note" data-testid={`hunk-note-${hunk.hunk_id}`}>
              {renderMarkdownText(hunkNote)}
            </div>
          )}

          <div className={`as-hunk-body-wrap ${isClamped ? "is-clamped" : ""}`}>
            {isWide && bilingualWide && hasZh && showOrig ? (
              <div className="as-bilingual-grid" data-testid="bilingual-grid">
                <div className="as-diff-col">
                  <div className="as-col-label">中文译文</div>
                  <UnifiedSegmentBlocks
                    hunkId={hunk.hunk_id}
                    lang="zh"
                    beforeSegs={zhInline.beforeSegments}
                    afterSegs={zhInline.afterSegments}
                    layoutMode={diffLayoutMode}
                    mono={false}
                    primaryTestIdSide={primarySide}
                    activeAnchor={composerAnchor}
                    onCommentBlock={(side) => openComposerFor(hunk.hunk_id, side, "zh")}
                  />
                </div>
                <div className="as-diff-col">
                  <div className="as-col-label">英文原文</div>
                  <UnifiedSegmentBlocks
                    hunkId={hunk.hunk_id}
                    lang="en"
                    beforeSegs={hunk.before_segments}
                    afterSegs={hunk.after_segments}
                    layoutMode={diffLayoutMode}
                    mono
                    activeAnchor={composerAnchor}
                    onCommentBlock={(side) => openComposerFor(hunk.hunk_id, side, "en")}
                  />
                </div>
              </div>
            ) : (
              <div className="as-unified-body" data-testid={`unified-body-${hunk.hunk_id}`}>
                {hasZh ? (
                  <>
                    <UnifiedSegmentBlocks
                      hunkId={hunk.hunk_id}
                      lang="zh"
                      beforeSegs={zhInline.beforeSegments}
                      afterSegs={zhInline.afterSegments}
                      layoutMode={diffLayoutMode}
                      mono={false}
                      primaryTestIdSide={primarySide}
                      activeAnchor={composerAnchor}
                      onCommentBlock={(side) => openComposerFor(hunk.hunk_id, side, "zh")}
                    />
                    {showOrig && (
                      <div
                        className="as-orig-drawer"
                        data-testid={`orig-drawer-${hunk.hunk_id}`}
                      >
                        <div className="as-col-label">英文原文</div>
                        <UnifiedSegmentBlocks
                          hunkId={hunk.hunk_id}
                          lang="en"
                          beforeSegs={hunk.before_segments}
                          afterSegs={hunk.after_segments}
                          layoutMode={diffLayoutMode}
                          mono
                          activeAnchor={composerAnchor}
                          onCommentBlock={(side) =>
                            openComposerFor(hunk.hunk_id, side, "en")
                          }
                        />
                      </div>
                    )}
                  </>
                ) : (
                  <UnifiedSegmentBlocks
                    hunkId={hunk.hunk_id}
                    lang="en"
                    beforeSegs={hunk.before_segments}
                    afterSegs={hunk.after_segments}
                    layoutMode={diffLayoutMode}
                    mono
                    primaryTestIdSide={primarySide}
                    activeAnchor={composerAnchor}
                    onCommentBlock={(side) => openComposerFor(hunk.hunk_id, side, "en")}
                  />
                )}
              </div>
            )}
            {isClamped && <div className="as-hunk-fade" aria-hidden="true" />}
          </div>

          {isOversized && (
            <button
              type="button"
              className="as-hunk-expand-btn"
              data-testid={`toggle-expand-${hunk.hunk_id}`}
              onClick={() =>
                setExpandedLargeHunks((prev) => ({
                  ...prev,
                  [largeKey]: !prev[largeKey],
                }))
              }
            >
              {isClamped
                ? maxLines > 18
                  ? `展开全部（共 ${maxLines} 行）`
                  : "展开长改动"
                : "收起长改动"}
            </button>
          )}

          {isComposing && composerAnchor && (
            <div className="as-composer" data-testid={`comment-composer-${hunk.hunk_id}`}>
              <div className="as-composer-anchor">
                <span>
                  {locText} · {composerAnchor.side === "after" ? "改动后" : "改动前"}
                </span>
                {composerAnchor.selectedQuote && (
                  <span className="as-composer-quote" title={composerAnchor.selectedQuote}>
                    「{composerAnchor.selectedQuote}」
                  </span>
                )}
              </div>
              <textarea
                className="as-textarea"
                data-testid={`comment-input-${hunk.hunk_id}`}
                rows={2}
                autoFocus
                placeholder={
                  submitMode === "context"
                    ? "写下评论（Enter 加入对话，Shift+Enter 换行）…"
                    : "写下评论（Enter 添加，Shift+Enter 换行）…"
                }
                value={draftText}
                onChange={(e) => setDraftText(e.target.value)}
                onKeyDown={(e) => {
                  const action = resolveComposerKeyAction({
                    key: e.key,
                    shiftKey: e.shiftKey,
                    altKey: e.altKey,
                    isComposing: e.nativeEvent.isComposing,
                    keyCode: e.nativeEvent.keyCode,
                  });
                  if (action === "submit") {
                    e.preventDefault();
                    void handleSubmit(hunk);
                  } else if (action === "cancel") {
                    setComposerAnchor(null);
                  }
                }}
              />
              <div className="as-composer-actions">
                <button
                  type="button"
                  className="as-ghost-btn"
                  onClick={() => setComposerAnchor(null)}
                >
                  <IconX /> 取消
                </button>
                <div className="as-composer-submit">
                  {submitMode === "context" ? (
                    <button
                      type="button"
                      className="as-btn-primary"
                      data-testid={`btn-add-context-${hunk.hunk_id}`}
                      disabled={!draftText.trim() || submitting}
                      onClick={() => void handleSubmit(hunk)}
                    >
                      <IconPlus /> 加入对话
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="as-btn-primary"
                      data-testid={`btn-copy-review-${hunk.hunk_id}`}
                      disabled={!draftText.trim() || submitting}
                      onClick={() => void handleSubmit(hunk)}
                    >
                      <IconCheck /> 添加评论
                    </button>
                  )}
                </div>
              </div>
            </div>
          )}

          {hunkReviews.length > 0 && (
            <div className="as-review-list" data-testid={`review-list-${hunk.hunk_id}`}>
              {hunkReviews.map((rev) => {
                const inQueue = queuedReviewIds.has(rev.id);
                return (
                  <div key={rev.id} className="as-review-item">
                    <span className="as-review-body">{rev.body}</span>
                    {inQueue && <span className="as-review-queued">已加入对话</span>}
                    <button
                      type="button"
                      className="as-review-del"
                      aria-label="删除评论"
                      title="删除评论"
                      onClick={() => void onDeleteComment(rev.id)}
                    >
                      <IconX />
                    </button>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </section>
    );
  };

  const activeNoChange = isNoChangeDiff(activeDiff);
  const latestDiff =
    [...diffs].reverse().find((d) => d.kind !== "replay" && d.label !== "replay") ??
    diffs[diffs.length - 1] ??
    activeDiff;
  const hasOtherChangedCandidate = diffs.some(
    (d) => d.candidate_id !== activeDiff.candidate_id && !isNoChangeDiff(d),
  );
  const normalizedMissingVersions = missingVersions ?? [];
  const activeMissingVersion =
    forcedMissingVersion ??
    (selectedMissingVersion && normalizedMissingVersions.includes(selectedMissingVersion)
      ? selectedMissingVersion
      : null);
  const tabItems = buildCandidateTabItems(diffs, normalizedMissingVersions);

  return (
    <div className="as-diff-view" data-testid="diff-view">
      {!hideCandidateTabs && tabItems.length > 0 && (
        <div className="as-cand-strip" role="tablist" aria-label="Candidates">
          {tabItems.map((item) => {
            if (item.kind === "missing") {
              const isSelected = activeMissingVersion === item.version;
              return (
                <button
                  key={`missing-${item.version}`}
                  type="button"
                  role="tab"
                  aria-selected={isSelected}
                  className={`as-chip is-missing-version ${isSelected ? "is-active" : ""}`}
                  data-testid={`cand-tab-missing-${item.version}`}
                  title={`本对话其他实验已有 ${item.version}，当前实验未创建 ${item.version} 版本`}
                  onClick={() => {
                    setSelectedMissingVersion(item.version);
                    setComposerAnchor(null);
                  }}
                >
                  <span>{item.version}</span>
                  <span className="as-delta-none">空</span>
                </button>
              );
            }
            const d = item.diff;
            const idx = item.index;
            const noChange = isNoChangeDiff(d);
            const isSelected = !activeMissingVersion && idx === resolvedIdx;
            return (
              <button
                key={d.candidate_id}
                type="button"
                role="tab"
                aria-selected={isSelected}
                className={`as-chip ${isSelected ? "is-active" : ""} ${noChange ? "is-no-change" : ""}`}
                data-testid={`cand-tab-${idx}`}
                onClick={() => {
                  setSelectedMissingVersion(null);
                  onSelectCandidate(d.candidate_id);
                  setComposerAnchor(null);
                }}
              >
                {adoptedCandidateId && d.candidate_id === adoptedCandidateId && (
                  <span
                    className={`as-chip-adopted-dot ${noChange ? "is-no-change" : ""}`}
                    title={noChange ? "当前采用版本（无改动，无需落码）" : "当前待落码版本"}
                  >
                    ●
                  </span>
                )}
                <span>{d.label}</span>
                {noChange ? (
                  <span className="as-delta-none">无改动</span>
                ) : (
                  <span className="as-delta">
                    <span className="as-delta-add">+{d.added_lines}</span>
                    <span className="as-delta-del">-{d.removed_lines}</span>
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}

      {activeMissingVersion ? (
        <>
          <div className="as-meta-bar">
            <div className="as-meta-left">
              <span className="as-cand-title">{activeMissingVersion} · 无此版本</span>
              <span
                className="as-badge as-nochange-badge"
                data-testid="diff-missing-version-badge"
              >
                空
              </span>
              {latestDiff.target_file && (
                <span className="as-badge as-target-file" title={latestDiff.target_file}>
                  {latestDiff.target_file}
                </span>
              )}
            </div>
          </div>
          <div className="as-nochange-card" data-testid="diff-missing-version-state">
            <div className="as-nochange-title">此实验没有 {activeMissingVersion} 版本（空）</div>
            <div className="as-nochange-hint">
              本对话其他实验已包含 {activeMissingVersion}，当前实验最新候选仍为「{latestDiff.label}
              」。可点击上方版本标签查看已有改动；若 {activeMissingVersion} 已放弃此改动，可点击右上角「放弃」或创建{" "}
              <code>--no-change</code> 候选。
            </div>
          </div>
        </>
      ) : (
        <>
          <div className={`as-meta-bar ${compactAggregated ? "is-compact-agg" : ""}`}>
        <div className="as-meta-left">
          <span className="as-cand-title">{activeDiff.label}</span>
          {adoptedCandidateId &&
            activeDiff.candidate_id === adoptedCandidateId &&
            (activeNoChange ? (
              <span
                className="as-badge as-nochange-badge"
                data-testid="diff-nochange-badge"
                title="此版本相对基线无改动，无需修改目标文件"
              >
                无需落码
              </span>
            ) : (
              <span className="as-badge as-adopted-badge" data-testid="diff-adopted-badge">
                待落码
              </span>
            ))}
          {onAdoptCandidate &&
            activeDiff.kind !== "replay" &&
            activeDiff.label !== "replay" &&
            adoptedCandidateId !== activeDiff.candidate_id && (
              <button
                type="button"
                className="as-badge as-badge-btn as-adopt-btn"
                data-testid="btn-adopt-candidate"
                onClick={() => onAdoptCandidate(activeDiff.candidate_id)}
                title={
                  activeNoChange
                    ? "将此无改动版本设为当前采用版本（不修改目标文件）"
                    : "将此版本设为待落码版本"
                }
              >
                {activeNoChange ? "采用（不改）" : "设为待落码"}
              </button>
            )}
          {activeDiff.target_file &&
            (activeDiff.target_file_url && /^https?:\/\//i.test(activeDiff.target_file_url) ? (
              <button
                type="button"
                className="as-badge as-badge-btn as-target-file is-link"
                data-testid="diff-target-file"
                onClick={() => onOpenLink(activeDiff.target_file_url!)}
                title={`在外部打开 ${activeDiff.target_file}：${activeDiff.target_file_url}`}
              >
                <span>{activeDiff.target_file}</span>
                <IconExternal />
              </button>
            ) : (
              <span
                className="as-badge as-target-file"
                data-testid="diff-target-file"
                title={`待落码目标文件：${activeDiff.target_file}`}
              >
                {activeDiff.target_file}
              </span>
            ))}
          {!activeDiff.target_file_url &&
            activeDiff.pr_url &&
            /^https?:\/\//i.test(activeDiff.pr_url) && (
              <button
                type="button"
                className="as-badge as-badge-btn as-target-file is-link"
                data-testid="diff-pr-link"
                onClick={() => onOpenLink(activeDiff.pr_url!)}
                title={`在外部打开 PR：${activeDiff.pr_url}`}
              >
                <span>PR</span>
                <IconExternal />
              </button>
            )}
          {activeDiff.base_label &&
            !diffBaseModeOverride &&
            (activeDiff.baseline_diff ? (
              <div
                className="as-diff-mode-switch"
                role="group"
                aria-label="Diff 对比基准"
                data-testid="diff-mode-switch"
              >
                <button
                  type="button"
                  className={`as-diff-mode-btn ${useBaselineDiff ? "is-active" : ""}`}
                  data-testid="diff-mode-baseline"
                  onClick={() => setLocalDiffBaseMode("baseline")}
                  title="显示此版本相对线上基线的完整最终净改动"
                >
                  相对基线
                </button>
                <button
                  type="button"
                  className={`as-diff-mode-btn ${!useBaselineDiff ? "is-active" : ""}`}
                  data-testid="diff-base-badge"
                  onClick={() => setLocalDiffBaseMode("parent")}
                  title={`仅显示相对于候选「${activeDiff.base_label}」的增量改动`}
                >
                  基于 {activeDiff.base_label}
                </button>
              </div>
            ) : (
              <span
                className="as-badge is-base"
                data-testid="diff-base-badge"
                title={`相对于候选「${activeDiff.base_label}」的增量改动`}
              >
                基于 {activeDiff.base_label}
              </span>
            ))}
          {activeNoChange ? (
            <span className="as-delta-none">无改动</span>
          ) : (
            <span className="as-delta">
              <span className="as-delta-add">+{effectiveAddedLines}</span>
              <span className="as-delta-del">-{effectiveRemovedLines}</span>
            </span>
          )}
          {semanticHunkCount > 1 && (
            <span className="as-hunk-count" data-testid="hunk-count">
              {semanticHunkCount} 处改动
            </span>
          )}
          {noiseHunkCount > 0 && (
            <span
              className="as-badge is-noise"
              data-testid="noise-hunk-count"
              title="已自动折叠 Pydantic/JSON Schema 的 title、ref 等无语义元数据差异"
            >
              已折叠 {noiseHunkCount} 处噪音
            </span>
          )}
          {effectivePendingTranslations > 0 && translationConfigured && (
            <span className="as-badge is-pending" data-testid="translation-pending-badge">
              翻译中 ({effectivePendingTranslations})
            </span>
          )}
          {effectivePendingTranslations > 0 && !translationConfigured && (
            <span className="as-badge" data-testid="translation-unconfigured-badge">
              未配置翻译
            </span>
          )}
          {effectiveFailedTranslations > 0 && (
            <button
              type="button"
              className="as-badge is-error as-badge-btn"
              onClick={onRetryTranslation}
              title="点击重试翻译失败的改动块"
            >
              <IconRefresh /> 翻译失败 · 重试
            </button>
          )}
        </div>
        {!compactAggregated &&
          onChangeDiffLayoutMode &&
          effectiveHunks.some((h) => !h.is_metadata_noise && h.before.length > 0 && h.after.length > 0) && (
            <div
              className="as-diff-mode-switch"
              role="group"
              aria-label="Diff 展示样式"
              data-testid="diff-layout-switch"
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
        {isWide && (
          <button
            type="button"
            className="as-ghost-btn"
            onClick={onToggleBilingualWide}
            data-testid="toggle-bilingual-wide"
          >
            {bilingualWide ? "上下对照" : "双语并排"}
          </button>
        )}
      </div>

      {showTopRationale && (
        <div className="as-rationale" data-testid="candidate-rationale">
          {renderMarkdownText(activeDiff.rationale)}
        </div>
      )}

      {visibleOtherChanges.length > 0 && (
        <div className="as-other-changes">
          {visibleOtherChanges.map((chg, i) => (
            <span key={i} className="as-tag">
              {chg}
            </span>
          ))}
        </div>
      )}

      {effectiveHunks.length === 0 ? (
        activeNoChange ? (
          <div className="as-nochange-card" data-testid="diff-no-change-state">
            <div className="as-nochange-title">此版本相对基线无改动（保持原样，无需落码）</div>
            {hasOtherChangedCandidate && (
              <div className="as-nochange-hint">可切换上方版本标签回看历史候选改动。</div>
            )}
          </div>
        ) : (
          <div className="as-empty">此候选未修改系统提示词或工具描述正文。</div>
        )
      ) : fileGrouping.grouped ? (
        <>
          <nav
            className="as-file-jump-bar"
            aria-label="改动文件导航"
            data-testid="diff-file-jump-bar"
          >
            <span className="as-file-jump-label">{fileGrouping.groups.length} 个文件</span>
            {fileGrouping.groups.map((group, gi) => {
              const anchorId = `diff-file-${experimentId}-${activeDiff.candidate_id}-${gi}`;
              const collapseKey = `${activeDiff.candidate_id}:${group.key}`;
              const vKey = fileViewedKey(experimentId, activeDiff.candidate_id, group.key);
              const isViewed = Boolean(viewedMap?.[vKey]);
              const displayPath = group.filePath ?? "其他改动";
              const shortName = group.filePath
                ? (group.filePath.split("/").filter(Boolean).pop() ?? group.filePath)
                : "其他改动";
              return (
                <button
                  key={group.key}
                  type="button"
                  className={`as-file-jump-pill ${isViewed ? "is-viewed" : ""}`}
                  data-testid={`diff-file-jump-${gi}`}
                  title={displayPath}
                  onClick={() => {
                    setCollapsedFileGroups((prev) =>
                      prev[collapseKey] ? { ...prev, [collapseKey]: false } : prev,
                    );
                    document
                      .getElementById(anchorId)
                      ?.scrollIntoView({ behavior: "smooth", block: "start" });
                  }}
                >
                  {isViewed && <span className="as-viewed-check">✓</span>}
                  <span className="as-file-jump-name">{shortName}</span>
                  <span className="as-delta">
                    <span className="as-delta-add">+{group.addedLines}</span>
                    <span className="as-delta-del">-{group.removedLines}</span>
                  </span>
                </button>
              );
            })}
          </nav>

          <div className="as-hunks">
            {fileGrouping.groups.map((group, gi) => {
              const anchorId = `diff-file-${experimentId}-${activeDiff.candidate_id}-${gi}`;
              const collapseKey = `${activeDiff.candidate_id}:${group.key}`;
              const vKey = fileViewedKey(experimentId, activeDiff.candidate_id, group.key);
              const isViewed = Boolean(viewedMap?.[vKey]);
              const isCollapsed =
                collapsedFileGroups[collapseKey] !== undefined
                  ? Boolean(collapsedFileGroups[collapseKey])
                  : isViewed;
              const displayPath = group.filePath ?? "其他改动";
              const semanticItems = group.items.filter((it) => !it.hunk.is_metadata_noise);
              const noiseItems = group.items.filter((it) => Boolean(it.hunk.is_metadata_noise));
              const noiseKey = `${activeDiff.candidate_id}:${group.key}:noise`;
              const noiseOpen = Boolean(expandedNoiseGroups[noiseKey]);
              return (
                <section
                  key={group.key}
                  id={anchorId}
                  className={`as-file-group ${isCollapsed ? "is-collapsed" : ""} ${isViewed ? "is-viewed" : ""}`}
                  data-testid={`diff-file-group-${gi}`}
                >
                  <header className="as-file-group-head">
                    <button
                      type="button"
                      className={`as-file-group-toggle ${!isCollapsed ? "is-open" : ""}`}
                      aria-expanded={!isCollapsed}
                      data-testid={`diff-file-toggle-${gi}`}
                      onClick={() =>
                        setCollapsedFileGroups((prev) => ({
                          ...prev,
                          [collapseKey]: !isCollapsed,
                        }))
                      }
                    >
                      <IconChevronDown />
                      <span className="as-file-group-path" title={displayPath}>
                        {displayPath}
                      </span>
                    </button>
                    <div className="as-file-group-meta">
                      <span className="as-delta">
                        <span className="as-delta-add">+{group.addedLines}</span>
                        <span className="as-delta-del">-{group.removedLines}</span>
                      </span>
                      <span className="as-hunk-count">
                        {semanticItems.length > 0 ? `${semanticItems.length} 处` : `${group.items.length} 处`}
                      </span>
                      {group.fileUrl && (
                        <button
                          type="button"
                          className="as-hunk-src-link"
                          data-testid={`diff-file-link-${gi}`}
                          onClick={() => onOpenLink(group.fileUrl!)}
                          title={group.fileUrl}
                        >
                          <span>打开</span>
                          <IconExternal />
                        </button>
                      )}
                      {onToggleViewed && (
                        <label
                          className={`as-viewed-pill ${isViewed ? "is-checked" : ""}`}
                          data-testid={`diff-file-viewed-${gi}`}
                        >
                          <input
                            type="checkbox"
                            checked={isViewed}
                            onChange={() => {
                              const next = !isViewed;
                              onToggleViewed(vKey);
                              setCollapsedFileGroups((prev) => ({
                                ...prev,
                                [collapseKey]: next,
                              }));
                            }}
                          />
                          <span>{isViewed ? "已查看" : "已查看"}</span>
                        </label>
                      )}
                    </div>
                  </header>
                  {!isCollapsed && (
                    <div className="as-file-group-body">
                      {semanticItems.map((item) => renderHunk(item.hunk, item.globalIndex))}
                      {noiseItems.length > 0 && (
                        <div className="as-noise-fold" data-testid={`schema-noise-fold-${gi}`}>
                          <button
                            type="button"
                            className="as-noise-fold-btn"
                            data-testid={`schema-noise-toggle-${gi}`}
                            aria-expanded={noiseOpen}
                            onClick={() =>
                              setExpandedNoiseGroups((prev) => ({
                                ...prev,
                                [noiseKey]: !noiseOpen,
                              }))
                            }
                          >
                            <span className="as-badge is-noise">已折叠噪音</span>
                            <span className="as-noise-fold-desc">
                              隐藏了 {noiseItems.length} 处 Schema 元数据噪音（title / ref / additionalProperties）
                            </span>
                            <span className="as-inline-link">
                              {noiseOpen ? "收起" : "展开查看"}
                            </span>
                          </button>
                          {noiseOpen && (
                            <div className="as-noise-fold-body">
                              {noiseItems.map((item) => renderHunk(item.hunk, item.globalIndex))}
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  )}
                </section>
              );
            })}
          </div>
        </>
      ) : (
        <div className="as-hunks">
          {effectiveHunks.map((hunk, hunkIdx) =>
            hunk.is_metadata_noise ? null : renderHunk(hunk, hunkIdx),
          )}
          {noiseHunkCount > 0 && (() => {
            const noiseKey = `${activeDiff.candidate_id}:ungrouped:noise`;
            const noiseOpen = Boolean(expandedNoiseGroups[noiseKey]);
            return (
              <div className="as-noise-fold" data-testid="schema-noise-fold-0">
                <button
                  type="button"
                  className="as-noise-fold-btn"
                  data-testid="schema-noise-toggle-0"
                  aria-expanded={noiseOpen}
                  onClick={() =>
                    setExpandedNoiseGroups((prev) => ({
                      ...prev,
                      [noiseKey]: !noiseOpen,
                    }))
                  }
                >
                  <span className="as-badge is-noise">已折叠噪音</span>
                  <span className="as-noise-fold-desc">
                    隐藏了 {noiseHunkCount} 处 Schema 元数据噪音（title / ref / additionalProperties）
                  </span>
                  <span className="as-inline-link">{noiseOpen ? "收起" : "展开查看"}</span>
                </button>
                {noiseOpen && (
                  <div className="as-noise-fold-body">
                    {effectiveHunks.map((hunk, hunkIdx) =>
                      hunk.is_metadata_noise ? renderHunk(hunk, hunkIdx) : null,
                    )}
                  </div>
                )}
              </div>
            );
          })()}
        </div>
      )}
        </>
      )}
    </div>
  );
}

function renderInlineCode(text: string) {
  const parts = text.split(/(`[^`]+`)/g);
  return parts.map((part, idx) =>
    part.startsWith("`") && part.endsWith("`") && part.length >= 2 ? (
      <code key={idx} className="as-inline-code">
        {part.slice(1, -1)}
      </code>
    ) : (
      <span key={idx}>{part}</span>
    ),
  );
}

function UnifiedSegmentBlocks({
  hunkId,
  lang,
  beforeSegs,
  afterSegs,
  layoutMode = "merged",
  mono,
  primaryTestIdSide,
  activeAnchor,
  onCommentBlock,
}: {
  hunkId: string;
  lang: "zh" | "en";
  beforeSegs: InlineSegment[];
  afterSegs: InlineSegment[];
  layoutMode?: "merged" | "split";
  mono: boolean;
  primaryTestIdSide?: "before" | "after";
  activeAnchor: ComposerAnchor | null;
  onCommentBlock: (side: "before" | "after") => void;
}) {
  const [showFullContext, setShowFullContext] = useState(false);
  const isPairedReplace = beforeSegs.length > 0 && afterSegs.length > 0;

  const mergedInfo = useMemo(() => {
    if (!isPairedReplace || layoutMode !== "merged") return null;
    const beforeText = beforeSegs.map((s) => s.text).join("");
    const afterText = afterSegs.map((s) => s.text).join("");
    const merged = computeMergedInlineDiff(beforeText, afterText);
    const totalLen = Math.max(beforeText.length, afterText.length, 1);
    const equalLen = merged
      .filter((s) => s.kind === "equal")
      .reduce((acc, s) => acc + s.text.length, 0);
    if (equalLen / totalLen < 0.2) return null;
    const trimmed = trimMergedDiffContext(merged, lang === "zh");
    return { full: merged, trimmed: trimmed.segments, wasTrimmed: trimmed.trimmed };
  }, [isPairedReplace, layoutMode, beforeSegs, afterSegs, lang]);

  if (mergedInfo) {
    const segs = showFullContext ? mergedInfo.full : mergedInfo.trimmed;
    const isSelected = activeAnchor?.hunkId === hunkId && activeAnchor.lang === lang;
    const testId = primaryTestIdSide
      ? `open-comment-${hunkId}`
      : `gutter-comment-${hunkId}-${lang}-after`;

    return (
      <div className="as-diff-blocks">
        <div
          className={`as-diff-block is-merged ${isSelected ? "is-selected" : ""}`}
          data-testid={`merged-diff-${hunkId}-${lang}`}
        >
          <button
            type="button"
            className={`as-gutter-btn ${isSelected ? "is-active" : ""}`}
            data-testid={testId}
            aria-label="评论此改动块"
            title="在此处添加评论"
            onClick={() => onCommentBlock("after")}
          >
            <IconPlus />
          </button>
          <div
            className={`as-diff-text ${mono ? "is-mono" : ""}`}
            data-testid={`diff-text-${hunkId}-${lang}-after`}
          >
            {segs.map((seg, i) => {
              if (seg.kind === "delete") {
                return (
                  <del key={i} className="as-word-del is-inline-del">
                    {mono ? seg.text : renderInlineCode(seg.text)}
                  </del>
                );
              }
              if (seg.kind === "insert") {
                return (
                  <mark key={i} className="as-word-add is-inline-add">
                    {mono ? seg.text : renderInlineCode(seg.text)}
                  </mark>
                );
              }
              return <span key={i}>{mono ? seg.text : renderInlineCode(seg.text)}</span>;
            })}
            {mergedInfo.wasTrimmed && (
              <button
                type="button"
                className="as-inline-context-toggle"
                data-testid={`toggle-full-context-${hunkId}-${lang}`}
                onClick={() => setShowFullContext((v) => !v)}
              >
                {showFullContext ? "收起未改上下文" : "展开完整段落"}
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  const renderBlock = (side: "before" | "after", segs: InlineSegment[]) => {
    if (segs.length === 0) return null;
    const isSelected =
      activeAnchor?.hunkId === hunkId &&
      activeAnchor.side === side &&
      activeAnchor.lang === lang;
    const testId =
      primaryTestIdSide === side
        ? `open-comment-${hunkId}`
        : `gutter-comment-${hunkId}-${lang}-${side}`;
    const wordClass = side === "before" ? "as-word-del" : "as-word-add";
    const matchKind = side === "before" ? "delete" : "insert";

    return (
      <div
        className={`as-diff-block ${side === "before" ? "is-del" : "is-add"} ${isSelected ? "is-selected" : ""}`}
      >
        <button
          type="button"
          className={`as-gutter-btn ${isSelected ? "is-active" : ""}`}
          data-testid={testId}
          aria-label={`评论此${side === "before" ? "改动前" : "改动后"}块`}
          title="在此处添加评论"
          onClick={() => onCommentBlock(side)}
        >
          <IconPlus />
        </button>
        <span className="as-diff-marker" aria-hidden="true">
          {side === "before" ? "−" : "+"}
        </span>
        <div
          className={`as-diff-text ${mono ? "is-mono" : ""}`}
          data-testid={`diff-text-${hunkId}-${lang}-${side}`}
        >
          {segs.map((seg, i) =>
            isPairedReplace && seg.kind === matchKind ? (
              <mark key={i} className={wordClass}>
                {mono ? seg.text : renderInlineCode(seg.text)}
              </mark>
            ) : (
              <span key={i}>{mono ? seg.text : renderInlineCode(seg.text)}</span>
            ),
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="as-diff-blocks">
      {renderBlock("before", beforeSegs)}
      {renderBlock("after", afterSegs)}
    </div>
  );
}
