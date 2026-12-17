import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { RunDetail, RunMessageItem, RunRecord } from "../types";
import { copyTextToClipboard, formatLatency, formatToolCall } from "../lib/format";
import { IconCheck, IconCopy, IconExternal, IconX } from "./Icons";

interface RunsViewProps {
  runs: RunRecord[];
  isWide: boolean;
  onLoadRunDetail: (runId: string) => Promise<RunDetail>;
  onOpenLink: (url: string) => void;
  onNotify?: (message: string) => void;
}

interface RunBatch {
  key: string;
  batchIndex: number;
  scenarioKey: string;
  scenarioLabel: string;
  candidateId: string;
  candidateLabel: string;
  runs: RunRecord[];
  passedCount: number;
  latestAt: string;
}

interface MatrixCell {
  passed: number;
  total: number;
  latestBatchKey: string;
}

function isRunPassed(r: RunRecord): boolean {
  if (r.status === "passed") return true;
  if (r.status === "failed" || r.status === "error") return false;
  return r.assertions.length > 0 ? r.assertions.every((a) => a.passed) : true;
}

function normalizeCandidateLabel(id: string, label: string): string {
  if (id === "baseline" || label.toLowerCase() === "baseline") return "原提示词";
  return label;
}

function normalizeScenarioLabel(run: RunRecord): { key: string; label: string } {
  const key = run.scenario_id || "original";
  const label = run.scenario_label || (key === "original" ? "原始输入" : key);
  return { key, label };
}

interface ContEntry {
  run: RunRecord;
  turn: number;
}

function collectDescendants(
  rootId: string,
  contMap: Map<string, RunRecord[]>,
): ContEntry[] {
  const out: ContEntry[] = [];
  const visited = new Set<string>([rootId]);
  const walk = (parentId: string, depth: number) => {
    const children = [...(contMap.get(parentId) ?? [])].sort((a, b) =>
      a.created_at.localeCompare(b.created_at),
    );
    for (const child of children) {
      if (visited.has(child.id)) continue;
      visited.add(child.id);
      out.push({ run: child, turn: depth });
      walk(child.id, depth + 1);
    }
  };
  walk(rootId, 2);
  return out;
}

function summarizeRunStep(run: RunRecord, turn: number): string {
  const toolPart =
    run.summary.tool_calls.length > 0
      ? run.summary.tool_calls.map((tc) => formatToolCall(tc)).join(", ")
      : "";
  if (turn === 1) {
    if (toolPart) return `模型调用 ${toolPart}`;
    if (run.summary.text.trim()) return run.summary.text.trim();
    return "初始回放输出";
  }
  const prefix = run.rationale ? `回执 ${run.rationale}` : "续接回放";
  if (toolPart) return `${prefix} → 调用 ${toolPart}`;
  if (run.summary.text.trim()) return `${prefix} → ${run.summary.text.trim()}`;
  return prefix;
}

function buildBatchesAndMatrix(runs: RunRecord[]) {
  const runIds = new Set(runs.map((r) => r.id));
  const topRuns = runs.filter((r) => !r.parent_run_id || !runIds.has(r.parent_run_id));
  const contMap = new Map<string, RunRecord[]>();
  for (const r of runs) {
    if (r.parent_run_id && runIds.has(r.parent_run_id)) {
      const list = contMap.get(r.parent_run_id) ?? [];
      list.push(r);
      contMap.set(r.parent_run_id, list);
    }
  }

  const batchMap = new Map<string, RunRecord[]>();
  for (const r of topRuns) {
    const { key: sk } = normalizeScenarioLabel(r);
    const bkey = `${r.batch_id || "single"}::${sk}::${r.candidate_id}`;
    const list = batchMap.get(bkey) ?? [];
    list.push(r);
    batchMap.set(bkey, list);
  }

  const rawBatches: RunBatch[] = [];
  for (const [key, list] of batchMap.entries()) {
    list.sort((a, b) => a.created_at.localeCompare(b.created_at));
    const first = list[0];
    const last = list[list.length - 1];
    const { key: sk, label: sl } = normalizeScenarioLabel(first);
    const passedCount = list.filter(isRunPassed).length;
    rawBatches.push({
      key,
      batchIndex: 0,
      scenarioKey: sk,
      scenarioLabel: sl,
      candidateId: first.candidate_id,
      candidateLabel: normalizeCandidateLabel(first.candidate_id, first.candidate_label),
      runs: list,
      passedCount,
      latestAt: last.created_at,
    });
  }
  rawBatches.sort((a, b) => a.latestAt.localeCompare(b.latestAt));
  rawBatches.forEach((b, i) => {
    b.batchIndex = i + 1;
  });

  // Newest batch first
  const batches = [...rawBatches].reverse();

  const candOrder: Array<{ id: string; label: string }> = [];
  const seenCand = new Set<string>();
  const scenOrder: Array<{ key: string; label: string }> = [];
  const seenScen = new Set<string>();

  for (const b of rawBatches) {
    if (!seenCand.has(b.candidateId)) {
      seenCand.add(b.candidateId);
      candOrder.push({ id: b.candidateId, label: b.candidateLabel });
    }
    if (!seenScen.has(b.scenarioKey)) {
      seenScen.add(b.scenarioKey);
      scenOrder.push({ key: b.scenarioKey, label: b.scenarioLabel });
    }
  }
  candOrder.sort((a, b) => {
    if (a.id === "baseline") return -1;
    if (b.id === "baseline") return 1;
    return 0;
  });

  const cells = new Map<string, MatrixCell>();
  for (const b of rawBatches) {
    const ck = `${b.scenarioKey}::${b.candidateId}`;
    const prev = cells.get(ck);
    cells.set(ck, {
      passed: (prev?.passed ?? 0) + b.passedCount,
      total: (prev?.total ?? 0) + b.runs.length,
      latestBatchKey: b.key,
    });
  }

  const totalContinuations = runs.length - topRuns.length;
  return {
    batches,
    candidates: candOrder,
    scenarios: scenOrder,
    cells,
    contMap,
    totalTopRuns: topRuns.length,
    totalContinuations,
  };
}

function roleMeta(msg: RunMessageItem): { label: string; tone: string } {
  switch (msg.role) {
    case "user":
      return { label: "User", tone: "is-user" };
    case "assistant":
      return { label: "Assistant", tone: "is-assistant" };
    case "tool_call":
      return { label: `Tool Call${msg.name ? ` · ${msg.name}` : ""}`, tone: "is-tool" };
    case "tool_result":
      return { label: "Tool Result", tone: "is-tool-res" };
    case "reasoning":
      return { label: "Reasoning", tone: "is-reasoning" };
    case "decision_question":
      return { label: "Decision Question", tone: "is-tool" };
    case "decision":
      return {
        label: `Decision${msg.name ? ` · ${msg.name}` : ""}`,
        tone: "is-assistant",
      };
    default:
      return { label: msg.role, tone: "is-assistant" };
  }
}

export function RunsView({
  runs,
  isWide,
  onLoadRunDetail,
  onOpenLink,
  onNotify,
}: RunsViewProps) {
  const { batches, candidates, scenarios, cells, contMap, totalTopRuns, totalContinuations } = useMemo(
    () => buildBatchesAndMatrix(runs),
    [runs],
  );
  const [selectedBatchKey, setSelectedBatchKey] = useState<string | null>(null);
  const [selectedRepeatIdx, setSelectedRepeatIdx] = useState<number | null>(null);
  const [inspectingCont, setInspectingCont] = useState<{
    run: RunRecord;
    fromRepeat: number;
  } | null>(null);
  const [detailTab, setDetailTab] = useState<"messages" | "assertions" | "continuations" | "raw">(
    "messages",
  );
  const [rawSide, setRawSide] = useState<"response" | "request">("response");
  const [runDetailCache, setRunDetailCache] = useState<Record<string, RunDetail>>({});
  const [loadingRunId, setLoadingRunId] = useState<string | null>(null);
  const [expandedMsgs, setExpandedMsgs] = useState<Record<string, boolean>>({});
  const [copiedUrl, setCopiedUrl] = useState<string | null>(null);
  const [matrixExpanded, setMatrixExpanded] = useState(true);

  const outputAnchorRef = useRef<HTMLDivElement | null>(null);
  const scrollPaneRef = useRef<HTMLDivElement | null>(null);
  const chromeRef = useRef<HTMLDivElement | null>(null);
  const repeatBtnRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const autoScrolledKeyRef = useRef<string | null>(null);

  const firstRunExpId = runs[0]?.experiment_id ?? null;
  useEffect(() => {
    setSelectedBatchKey(null);
    setSelectedRepeatIdx(null);
    setInspectingCont(null);
    setDetailTab("messages");
    autoScrolledKeyRef.current = null;
  }, [firstRunExpId]);

  // Always default to the latest batch + latest repeat so output is visible immediately (0 extra clicks).
  const activeBatch = useMemo(() => {
    if (batches.length === 0) return null;
    if (selectedBatchKey) {
      const found = batches.find((b) => b.key === selectedBatchKey);
      if (found) return found;
    }
    return batches[0];
  }, [batches, selectedBatchKey]);

  const effectiveRepeatIdx = activeBatch
    ? selectedRepeatIdx === null
      ? Math.max(0, activeBatch.runs.length - 1)
      : Math.min(selectedRepeatIdx, activeBatch.runs.length - 1)
    : 0;
  const activeRun = activeBatch ? activeBatch.runs[effectiveRepeatIdx] : null;
  const displayedRun = inspectingCont?.run ?? activeRun;
  const activeDetail = displayedRun ? runDetailCache[displayedRun.id] ?? null : null;

  const scrollToCurrentOutput = useCallback((behavior: ScrollBehavior = "auto") => {
    const pane = scrollPaneRef.current;
    const anchor = outputAnchorRef.current;
    if (!pane || !anchor) return;
    const top =
      pane.scrollTop +
      anchor.getBoundingClientRect().top -
      pane.getBoundingClientRect().top -
      10;
    pane.scrollTo({ top: Math.max(0, top), behavior });
  }, []);

  // Forward vertical wheel scrolling from sticky header / repeat cards directly into the Messages pane.
  useEffect(() => {
    const chrome = chromeRef.current;
    if (!chrome || !displayedRun) return;
    const onWheel = (ev: WheelEvent) => {
      if (ev.ctrlKey || !ev.deltaY) return;
      const pane = scrollPaneRef.current;
      if (!pane) return;
      ev.preventDefault();
      const unit = ev.deltaMode === 1 ? 16 : ev.deltaMode === 2 ? pane.clientHeight : 1;
      pane.scrollBy({ top: ev.deltaY * unit, behavior: "auto" });
    };
    chrome.addEventListener("wheel", onWheel, { passive: false });
    return () => chrome.removeEventListener("wheel", onWheel);
  }, [displayedRun]);

  // Auto-locate to "本次回放输出" immediately on load, batch switch, or repeat switch.
  const activeMsgCount = activeDetail?.messages.length ?? 0;
  useLayoutEffect(() => {
    if (!displayedRun || detailTab !== "messages" || activeMsgCount === 0) return;
    const key = `${displayedRun.id}:messages`;
    if (autoScrolledKeyRef.current === key) return;
    if (!outputAnchorRef.current || !scrollPaneRef.current) return;
    autoScrolledKeyRef.current = key;
    scrollToCurrentOutput("auto");
  }, [displayedRun, detailTab, activeMsgCount, scrollToCurrentOutput]);

  useEffect(() => {
    if (!displayedRun) return;
    if (runDetailCache[displayedRun.id]) return;
    let cancelled = false;
    setLoadingRunId(displayedRun.id);
    onLoadRunDetail(displayedRun.id)
      .then((d) => {
        if (!cancelled) {
          setRunDetailCache((prev) => ({ ...prev, [displayedRun.id]: d }));
        }
      })
      .catch(() => {
        // Fallback to lightweight summary
      })
      .finally(() => {
        if (!cancelled) {
          setLoadingRunId((cur) => (cur === displayedRun.id ? null : cur));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [displayedRun, runDetailCache, onLoadRunDetail]);

  const selectBatch = (batchKey: string) => {
    autoScrolledKeyRef.current = null;
    setInspectingCont(null);
    setSelectedBatchKey(batchKey);
    const target = batches.find((b) => b.key === batchKey);
    setSelectedRepeatIdx(target ? Math.max(0, target.runs.length - 1) : 0);
    setDetailTab("messages");
    setExpandedMsgs({});
  };

  const handleCopyLink = async (url: string) => {
    const ok = await copyTextToClipboard(url);
    if (ok) {
      setCopiedUrl(url);
      onNotify?.("已复制日志链接");
      setTimeout(() => {
        setCopiedUrl((prev) => (prev === url ? null : prev));
      }, 1800);
    } else {
      onNotify?.("复制链接失败");
    }
  };

  if (runs.length === 0 || !activeBatch || !activeRun || !displayedRun) {
    return (
      <div className="as-empty" data-testid="runs-empty">
        暂无运行记录。使用 <code>assay replay</code> 或 <code>assay run</code> 执行后，这里会自动展示最新输出、场景对比矩阵与批次列表。
      </div>
    );
  }

  const passed = isRunPassed(displayedRun);
  const batchConts = activeBatch.runs.flatMap((r, idx) =>
    collectDescendants(r.id, contMap).map(({ run: c, turn }) => ({
      run: c,
      fromRepeat: idx + 1,
      turn,
    })),
  );
  const timelineRepeatIdx = inspectingCont
    ? Math.max(0, Math.min(inspectingCont.fromRepeat - 1, activeBatch.runs.length - 1))
    : effectiveRepeatIdx;
  const timelineRootRun = activeBatch.runs[timelineRepeatIdx] ?? activeRun;
  const activeRunChain: ContEntry[] = [
    { run: timelineRootRun, turn: 1 },
    ...collectDescendants(timelineRootRun.id, contMap),
  ];
  const messages = activeDetail?.messages ?? [];
  const firstOutputIdx = messages.findIndex((m) => m.is_output);

  const renderObserverActions = (url: string, testIdPrefix: string) => (
    <span className="as-link-actions">
      <button
        type="button"
        className="as-inline-link"
        data-testid={`${testIdPrefix}-open`}
        onClick={() => onOpenLink(url)}
        title="打开原始日志"
      >
        原始日志 <IconExternal />
      </button>
      <button
        type="button"
        className="as-icon-btn"
        data-testid={`${testIdPrefix}-copy`}
        onClick={() => void handleCopyLink(url)}
        aria-label="复制日志链接"
        title={copiedUrl === url ? "已复制" : "复制日志链接"}
      >
        {copiedUrl === url ? <IconCheck /> : <IconCopy />}
      </button>
    </span>
  );

  const renderMatrixCards = (compact: boolean) => (
    <section
      className={`as-matrix-cards ${compact ? "is-compact" : ""}`}
      data-testid="runs-matrix"
    >
      {scenarios.map((s) => (
        <div key={s.key} className={`as-matrix-card ${compact ? "is-compact" : ""}`}>
          <div className="as-matrix-card-title" title={s.label}>
            {s.label}
          </div>
          <div className="as-matrix-card-scores">
            {candidates.map((c) => {
              const cell = cells.get(`${s.key}::${c.id}`);
              if (!cell) return null;
              const allPass = cell.passed === cell.total;
              const isSelected = activeBatch.key === cell.latestBatchKey;
              return (
                <button
                  key={c.id}
                  type="button"
                  className={`as-score-chip ${allPass ? "is-pass" : "is-fail"} ${isSelected ? "is-selected" : ""}`}
                  data-testid={`matrix-cell-${s.key}-${c.id}`}
                  onClick={() => selectBatch(cell.latestBatchKey)}
                >
                  <span className="as-score-cand">{c.label}</span>
                  <span className="as-score-ratio">
                    {cell.passed}/{cell.total}
                  </span>
                </button>
              );
            })}
          </div>
        </div>
      ))}
    </section>
  );

  const renderWideMatrixTable = () => {
    if (scenarios.length === 0 || candidates.length === 0) return null;
    return (
      <section className="as-matrix-table-card" data-testid="runs-matrix">
        <div className="as-matrix-table-head">
          <span className="as-matrix-table-title">
            场景 × 候选通过率矩阵 · {scenarios.length} 场景 × {candidates.length} 候选
          </span>
          <div className="as-matrix-table-right">
            <span className="as-matrix-table-meta">
              {totalTopRuns} 次回放
              {totalContinuations > 0 ? ` · ${totalContinuations} 续接` : ""}
            </span>
            <button
              type="button"
              className="as-ghost-btn"
              onClick={() => setMatrixExpanded((v) => !v)}
            >
              {matrixExpanded ? "收起" : "展开"}
            </button>
          </div>
        </div>
        {matrixExpanded && (
          <div className="as-matrix-table-scroll">
            <table className="as-matrix-table">
              <thead>
                <tr>
                  <th>评估场景</th>
                  {candidates.map((c) => (
                    <th key={c.id} title={c.label}>
                      {c.label}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {scenarios.map((s) => (
                  <tr key={s.key}>
                    <td className="as-matrix-scen-cell" title={s.label}>
                      {s.label}
                    </td>
                    {candidates.map((c) => {
                      const cell = cells.get(`${s.key}::${c.id}`);
                      if (!cell) {
                        return (
                          <td key={c.id}>
                            <span className="as-matrix-dash">—</span>
                          </td>
                        );
                      }
                      const tone =
                        cell.passed === cell.total
                          ? "is-pass"
                          : cell.passed > 0
                            ? "is-partial"
                            : "is-fail";
                      const isSelected = activeBatch.key === cell.latestBatchKey;
                      return (
                        <td key={c.id}>
                          <button
                            type="button"
                            className={`as-matrix-pill ${tone} ${isSelected ? "is-selected" : ""}`}
                            data-testid={`matrix-cell-${s.key}-${c.id}`}
                            onClick={() => selectBatch(cell.latestBatchKey)}
                          >
                            {cell.passed}/{cell.total}
                          </button>
                        </td>
                      );
                    })}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    );
  };

  const renderTurnTimeline = () => {
    if (activeRunChain.length <= 1) return null;
    return (
      <div className="as-turn-timeline" data-testid="run-turn-timeline">
        {activeRunChain.map(({ run: stepRun, turn }) => {
          const isCurrent = displayedRun.id === stepRun.id;
          const stepPassed = isRunPassed(stepRun);
          const passedAssertCount = stepRun.assertions.filter((a) => a.passed).length;
          return (
            <button
              key={stepRun.id}
              type="button"
              className={`as-turn-row ${isCurrent ? "is-active" : ""}`}
              data-testid={`turn-step-${turn}`}
              onClick={() => {
                autoScrolledKeyRef.current = null;
                if (turn === 1) {
                  setSelectedRepeatIdx(timelineRepeatIdx);
                  setInspectingCont(null);
                } else {
                  setInspectingCont({ run: stepRun, fromRepeat: timelineRepeatIdx + 1 });
                }
                setDetailTab("messages");
                setExpandedMsgs({});
              }}
            >
              <span className="as-turn-step-badge">Turn {turn}</span>
              <span className="as-turn-step-summary">{summarizeRunStep(stepRun, turn)}</span>
              <span className={`as-turn-step-meta ${stepPassed ? "is-pass" : "is-fail"}`}>
                {stepRun.assertions.length > 0
                  ? `${stepPassed ? "✓" : "✗"} ${passedAssertCount}/${stepRun.assertions.length} 断言`
                  : stepPassed
                    ? "✓ 通过"
                    : "✗ 未通过"}{" "}
                · {formatLatency(stepRun.latency_ms)}
              </span>
            </button>
          );
        })}
      </div>
    );
  };

  const renderBatchRows = (compact: boolean) => (
    <section
      className={`as-batch-list ${compact ? "is-compact" : ""}`}
      data-testid="runs-batches"
    >
      {batches.map((b) => {
        const allPass = b.passedCount === b.runs.length;
        const totalCont = b.runs.reduce(
          (acc, r) => acc + collectDescendants(r.id, contMap).length,
          0,
        );
        const isSelected = b.key === activeBatch.key;
        return (
          <button
            key={b.key}
            type="button"
            className={`as-batch-row ${compact ? "is-compact" : ""} ${isSelected ? "is-active" : ""}`}
            data-testid={`batch-row-${b.batchIndex}`}
            title={`${b.scenarioLabel} · ${b.candidateLabel}`}
            onClick={() => selectBatch(b.key)}
          >
            <span className="as-batch-num">#{b.batchIndex}</span>
            {compact ? (
              <span className="as-batch-inline">
                <span className="as-batch-scen">{b.scenarioLabel}</span>
                <span className="as-batch-sep">·</span>
                <span className="as-batch-cand">{b.candidateLabel}</span>
              </span>
            ) : (
              <span className="as-batch-main">
                <span className="as-batch-scen">{b.scenarioLabel}</span>
                <span className="as-batch-cand">{b.candidateLabel}</span>
              </span>
            )}
            <span className="as-batch-right">
              <span className="as-batch-pills">
                {totalCont > 0 && <span className="as-turn-badge">{totalCont} 续接</span>}
                <span className={`as-status-pill ${allPass ? "is-pass" : "is-fail"}`}>
                  {b.passedCount}/{b.runs.length}
                </span>
              </span>
            </span>
          </button>
        );
      })}
    </section>
  );

  return (
    <div
      className={`as-runs-unified ${isWide ? "is-wide" : "is-narrow"}`}
      data-testid="runs-view"
    >
      {/* Wide desktop: persistent left rail with Batch list */}
      {isWide && (
        <aside className="as-runs-rail" data-testid="runs-rail">
          <div className="as-runs-nav-content">
            <div className="as-runs-summary">
              全部 {totalTopRuns} 次回放 · {batches.length} 批
              {totalContinuations > 0 ? ` · ${totalContinuations} 续接` : ""}
            </div>
            {renderBatchRows(false)}
          </div>
        </aside>
      )}

      {/* Main Output Stage (always live & auto-located to 本次回放输出) */}
      <div className="as-runs-stage" data-testid="run-detail-view">
        {isWide && renderWideMatrixTable()}
        {/* Narrow: always-visible, ultra-compact scrollable dock with Matrix on top + Batches below (no toggle) */}
        {!isWide && (
          <div className="as-runs-dock" data-testid="runs-dock">
            <div className="as-runs-dock-head">
              <span className="as-runs-dock-meta">
                {totalTopRuns} 回放 · {batches.length} 批
                {totalContinuations > 0 ? ` · ${totalContinuations} 续接` : ""}
              </span>
            </div>
            <div className="as-runs-dock-scroll" data-testid="runs-dock-scroll">
              {renderMatrixCards(true)}
              {renderBatchRows(true)}
            </div>
          </div>
        )}

        <div className="as-detail-chrome" ref={chromeRef} data-testid="run-detail-chrome">
          {inspectingCont && (
            <div className="as-detail-nav">
              <button
                type="button"
                className="as-ghost-btn"
                data-testid="run-cont-back"
                onClick={() => {
                  autoScrolledKeyRef.current = null;
                  setInspectingCont(null);
                  setDetailTab("continuations");
                }}
              >
                ← 返回父回放
              </button>
              <span className="as-detail-batch-meta">
                <span className="as-turn-badge">续接轮</span> 来自第 {activeBatch.batchIndex} 批
                {activeBatch.runs.length > 1 ? ` · 第 ${inspectingCont.fromRepeat} 次` : ""}
              </span>
            </div>
          )}

          <div className={`as-detail-header ${!isWide ? "is-compact" : ""}`}>
            {isWide && (
              <>
                <div className="as-detail-title-row">
                  <span className="as-detail-title">{activeBatch.candidateLabel}</span>
                  <span className="as-detail-batch-meta">
                    第 {activeBatch.batchIndex} 批 · {activeBatch.runs.length} 次回放
                    {batchConts.length > 0 ? ` · ${batchConts.length} 续接` : ""}
                  </span>
                </div>
                <div className="as-detail-sub">{activeBatch.scenarioLabel}</div>
              </>
            )}
            {inspectingCont?.run.rationale && (
              <div className="as-cont-banner">
                <span className="as-turn-badge">回执来源</span>
                <span>{inspectingCont.run.rationale}</span>
              </div>
            )}

            {!inspectingCont && activeBatch.runs.length > 1 && (
              <div
                className="as-repeat-bar"
                role="tablist"
                aria-label="Repetitions"
                data-testid="repeat-switcher"
              >
                {activeBatch.runs.map((r, idx) => {
                  const ok = isRunPassed(r);
                  const selected = idx === effectiveRepeatIdx;
                  const repContCount = collectDescendants(r.id, contMap).length;
                  return (
                    <button
                      key={r.id}
                      ref={(el) => {
                        repeatBtnRefs.current[idx] = el;
                      }}
                      type="button"
                      role="tab"
                      aria-selected={selected}
                      className={`as-repeat-btn ${selected ? "is-active" : ""}`}
                      data-testid={`repeat-btn-${idx + 1}`}
                      onClick={() => {
                        autoScrolledKeyRef.current = null;
                        setSelectedRepeatIdx(idx);
                      }}
                      onKeyDown={(e) => {
                        const count = activeBatch.runs.length;
                        if (
                          e.key === "ArrowLeft" ||
                          e.key === "ArrowRight" ||
                          e.key === "Home" ||
                          e.key === "End"
                        ) {
                          e.preventDefault();
                          const next =
                            e.key === "Home"
                              ? 0
                              : e.key === "End"
                                ? count - 1
                                : (idx + (e.key === "ArrowRight" ? 1 : -1) + count) % count;
                          autoScrolledKeyRef.current = null;
                          setSelectedRepeatIdx(next);
                          repeatBtnRefs.current[next]?.focus();
                        } else if (
                          e.key === "ArrowUp" ||
                          e.key === "ArrowDown" ||
                          e.key === "PageUp" ||
                          e.key === "PageDown"
                        ) {
                          const pane = scrollPaneRef.current;
                          if (!pane) return;
                          e.preventDefault();
                          const step =
                            e.key === "PageUp" || e.key === "PageDown"
                              ? Math.max(180, pane.clientHeight * 0.75)
                              : 120;
                          const dir = e.key === "ArrowUp" || e.key === "PageUp" ? -1 : 1;
                          pane.scrollBy({ top: dir * step, behavior: "smooth" });
                        }
                      }}
                    >
                      <span className="as-repeat-main">
                        <span className="as-repeat-num">{idx + 1}</span>
                        <span className={`as-dot ${ok ? "is-pass" : "is-fail"}`} />
                      </span>
                      {isWide && (
                        <span className="as-repeat-sub">
                          {formatLatency(r.latency_ms)}
                          {repContCount > 0 ? ` · ${repContCount} 续接` : ""}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            )}

            <div className="as-detail-metrics">
              <span className={`as-status-pill ${passed ? "is-pass" : "is-fail"}`}>
                {passed ? "断言通过" : displayedRun.status === "error" ? "报错" : "未通过"}
              </span>
              <span>{displayedRun.model}</span>
              <span>·</span>
              <span>{formatLatency(displayedRun.latency_ms)}</span>
              {displayedRun.summary.usage.total_tokens ? (
                <>
                  <span>·</span>
                  <span>{displayedRun.summary.usage.total_tokens.toLocaleString()} tok</span>
                </>
              ) : null}
              {displayedRun.observer_url &&
                renderObserverActions(displayedRun.observer_url, "run-link")}
            </div>
            {isWide && renderTurnTimeline()}
          </div>

          <div className="as-detail-tabs-row">
            <div className="as-detail-tabs" role="tablist">
              <button
                type="button"
                role="tab"
                aria-selected={detailTab === "messages"}
                className={`as-subtab ${detailTab === "messages" ? "is-active" : ""}`}
                data-testid="run-subtab-messages"
                onClick={() => {
                  autoScrolledKeyRef.current = null;
                  setDetailTab("messages");
                }}
              >
                Messages{messages.length > 0 ? ` (${messages.length})` : ""}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={detailTab === "assertions"}
                className={`as-subtab ${detailTab === "assertions" ? "is-active" : ""}`}
                data-testid="run-subtab-assertions"
                onClick={() => setDetailTab("assertions")}
              >
                断言{displayedRun.assertions.length > 0 ? ` (${displayedRun.assertions.length})` : ""}
              </button>
              {!inspectingCont && batchConts.length > 0 && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={detailTab === "continuations"}
                  className={`as-subtab ${detailTab === "continuations" ? "is-active" : ""}`}
                  data-testid="run-subtab-continuations"
                  onClick={() => setDetailTab("continuations")}
                >
                  续接 ({batchConts.length})
                </button>
              )}
              <button
                type="button"
                role="tab"
                aria-selected={detailTab === "raw"}
                className={`as-subtab ${detailTab === "raw" ? "is-active" : ""}`}
                data-testid="run-subtab-raw"
                onClick={() => setDetailTab("raw")}
              >
                Raw JSON
              </button>
            </div>
            {detailTab === "messages" && firstOutputIdx >= 0 && (
              <button
                type="button"
                className="as-inline-link as-jump-btn"
                data-testid="jump-to-output"
                onClick={() => scrollToCurrentOutput("smooth")}
              >
                定位本次输出
              </button>
            )}
          </div>
        </div>

        <div className="as-detail-scroll" ref={scrollPaneRef} data-testid="run-detail-scroll">
          {detailTab === "messages" && (
            <div className="as-messages-list" data-testid="run-messages">
              {displayedRun.summary.decisions && displayedRun.summary.decisions.length > 0 && (
                <div className="as-decisions-panel" data-testid="run-decisions-panel">
                  {displayedRun.summary.decisions.map((dec, dIdx) => {
                    const probs = dec.probabilities ?? [];
                    return (
                      <div key={`${dec.name}-${dIdx}`} className="as-decision-card">
                        <div className="as-decision-head">
                          <span className="as-decision-name">{dec.name}</span>
                          <div className="as-decision-badges">
                            {dec.choice && (
                              <span
                                className={`as-status-pill ${dec.choice === "deny" ? "is-fail" : "is-pass"}`}
                              >
                                {dec.choice}
                              </span>
                            )}
                            {dec.probability !== undefined && dec.probability !== null && (
                              <span className="as-decision-conf">
                                {(dec.probability * 100).toFixed(1)}%
                              </span>
                            )}
                            {dec.confidence !== undefined && dec.confidence !== null && (
                              <span className="as-decision-conf">
                                conf {dec.confidence.toFixed(2)}
                              </span>
                            )}
                          </div>
                        </div>
                        {probs.length > 0 && (
                          <div className="as-decision-bars">
                            {probs.map((p) => {
                              const pct = Math.max(0, Math.min(100, Math.round(p.probability * 100)));
                              const isChosen = dec.choice === p.value;
                              const isDeny = p.value.toLowerCase() === "deny";
                              return (
                                <div key={p.value} className="as-decision-bar-row">
                                  <span
                                    className={`as-decision-val ${isChosen ? "is-chosen" : ""}`}
                                  >
                                    {p.value}
                                  </span>
                                  <span className="as-decision-track">
                                    <span
                                      className={`as-decision-fill ${isDeny ? "is-deny" : "is-allow"}`}
                                      style={{ width: `${pct}%` }}
                                    />
                                  </span>
                                  <span className="as-decision-pct">{pct}%</span>
                                </div>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
              {loadingRunId === displayedRun.id && messages.length === 0 ? (
                <div className="as-empty">加载对话上下文…</div>
              ) : messages.length === 0 ? (
                <div className="as-empty">
                  {displayedRun.summary.tool_calls.length > 0 || displayedRun.summary.text ? (
                    <div className="as-fallback-summary">
                      {displayedRun.summary.tool_calls.map((tc, i) => (
                        <div key={i} className="as-tool-chip">
                          <code>{formatToolCall(tc)}</code>
                        </div>
                      ))}
                      {displayedRun.summary.text && <p>{displayedRun.summary.text}</p>}
                    </div>
                  ) : (
                    "此运行记录未保存原始消息上下文。"
                  )}
                </div>
              ) : (
                messages.map((msg, idx) => {
                  const { label, tone } = roleMeta(msg);
                  const key = `${displayedRun.id}-${idx}`;
                  const isLong = msg.line_count > 10 || msg.content.length > 480;
                  const isExpanded = Boolean(expandedMsgs[key]);
                  const displayContent =
                    isLong && !isExpanded && !msg.encrypted
                      ? `${msg.content.split("\n").slice(0, 8).join("\n")}\n…`
                      : msg.content;
                  const isOutputBoundary = idx === firstOutputIdx;

                  return (
                    <div key={key} className="as-msg-group">
                      {isOutputBoundary && (
                        <div
                          ref={outputAnchorRef}
                          className="as-output-divider"
                          data-testid="run-output-anchor"
                        >
                          <span>本次回放输出</span>
                        </div>
                      )}
                      <div
                        className={`as-msg-card ${tone} ${msg.is_output ? "is-output" : ""}`}
                        data-testid={`msg-item-${idx}`}
                      >
                        <div className="as-msg-head">
                          <span className={`as-role-dot ${tone}`} />
                          <span className="as-msg-role">{label}</span>
                          <span className="as-msg-lines">{msg.line_count} 行</span>
                        </div>
                        <pre className={`as-msg-body ${msg.encrypted ? "is-encrypted" : ""}`}>
                          {displayContent}
                        </pre>
                        {isLong && !msg.encrypted && (
                          <button
                            type="button"
                            className="as-inline-link as-msg-expand"
                            onClick={() =>
                              setExpandedMsgs((prev) => ({ ...prev, [key]: !prev[key] }))
                            }
                          >
                            {isExpanded ? "收起内容" : `展开完整内容 (${msg.line_count} 行)`}
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          )}

          {detailTab === "assertions" && (
            <div className="as-assertions-panel" data-testid="run-assertions-panel">
              {displayedRun.error && <div className="as-run-error">{displayedRun.error}</div>}
              {displayedRun.assertions.length === 0 ? (
                <div className="as-empty">本次回放未配置显式断言。</div>
              ) : (
                <ul className="as-assertions">
                  {displayedRun.assertions.map((a, idx) => (
                    <li key={idx} className={`as-assert-row ${a.passed ? "is-pass" : "is-fail"}`}>
                      <span className="as-assert-icon">
                        {a.passed ? <IconCheck /> : <IconX />}
                      </span>
                      <div className="as-assert-col">
                        <span className="as-assert-label">{a.label}</span>
                        {a.detail && <span className="as-assert-detail">{a.detail}</span>}
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {detailTab === "continuations" && !inspectingCont && (
            <div className="as-cont-panel" data-testid="run-continuations-panel">
              {batchConts.map(({ run: c, fromRepeat, turn }, idx) => (
                <div key={c.id} className="as-run-card is-continuation">
                  <header className="as-run-head">
                    <div className="as-run-head-left">
                      <span className="as-turn-badge">
                        Turn {turn} · 续接 #{idx + 1}
                        {activeBatch.runs.length > 1 ? ` · 第 ${fromRepeat} 次` : ""}
                      </span>
                      <span className={`as-status-pill ${isRunPassed(c) ? "is-pass" : "is-fail"}`}>
                        {isRunPassed(c) ? "通过" : "未通过"}
                      </span>
                    </div>
                    <div className="as-run-metrics">
                      <span>{formatLatency(c.latency_ms)}</span>
                      {c.summary.usage.total_tokens ? (
                        <>
                          <span>·</span>
                          <span>{c.summary.usage.total_tokens.toLocaleString()} tok</span>
                        </>
                      ) : null}
                    </div>
                  </header>
                  {c.rationale && (
                    <div className="as-run-section">
                      <div className="as-run-label">回执来源</div>
                      <div className="as-run-rationale">{c.rationale}</div>
                    </div>
                  )}
                  {c.summary.tool_calls.length > 0 && (
                    <div className="as-tool-calls">
                      {c.summary.tool_calls.map((tc, i) => (
                        <div key={i} className="as-tool-chip">
                          <code>{formatToolCall(tc)}</code>
                        </div>
                      ))}
                    </div>
                  )}
                  {c.summary.text && (
                    <div className="as-run-text">
                      <p>{c.summary.text}</p>
                    </div>
                  )}
                  {c.assertions.length > 0 && (
                    <ul className="as-assertions">
                      {c.assertions.map((a, aIdx) => (
                        <li
                          key={aIdx}
                          className={`as-assert-row ${a.passed ? "is-pass" : "is-fail"}`}
                        >
                          <span className="as-assert-icon">
                            {a.passed ? <IconCheck /> : <IconX />}
                          </span>
                          <div className="as-assert-col">
                            <span className="as-assert-label">{a.label}</span>
                            {a.detail && <span className="as-assert-detail">{a.detail}</span>}
                          </div>
                        </li>
                      ))}
                    </ul>
                  )}
                  <footer className="as-cont-foot">
                    <button
                      type="button"
                      className="as-mini-btn"
                      data-testid={`open-cont-detail-${idx}`}
                      onClick={() => {
                        autoScrolledKeyRef.current = null;
                        setInspectingCont({ run: c, fromRepeat });
                        setDetailTab("messages");
                        setExpandedMsgs({});
                      }}
                    >
                      查看完整 Messages →
                    </button>
                    {c.observer_url && renderObserverActions(c.observer_url, `cont-link-${idx}`)}
                  </footer>
                </div>
              ))}
            </div>
          )}

          {detailTab === "raw" && (
            <div className="as-raw-panel" data-testid="run-raw-panel">
              <div className="as-raw-toggle">
                <button
                  type="button"
                  className={`as-mini-btn ${rawSide === "response" ? "is-active" : ""}`}
                  onClick={() => setRawSide("response")}
                >
                  Response JSON
                </button>
                <button
                  type="button"
                  className={`as-mini-btn ${rawSide === "request" ? "is-active" : ""}`}
                  onClick={() => setRawSide("request")}
                >
                  Request JSON
                </button>
              </div>
              <pre className="as-raw-pre">
                {JSON.stringify(
                  rawSide === "response"
                    ? activeDetail?.run.response_json ?? {}
                    : activeDetail?.run.request_json ?? {},
                  null,
                  2,
                )}
              </pre>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
