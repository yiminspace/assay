import { useState } from "react";
import type { ExperimentSummary } from "../types";
import {
  flattenCandidateTree,
  formatNodeRunStat,
  isSummaryDiscarded,
  isSummaryPromotable,
  isSummaryReplayOnly,
  partitionExperimentsForTree,
} from "../lib/candidateTree";
import { IconCheck, IconChevronDown, IconX } from "./Icons";

interface ExperimentTreeMenuProps {
  variant: "menu" | "sidebar";
  conversationId: string | null;
  experiments: ExperimentSummary[];
  activeExpId: string | null;
  activeCandId: string | null;
  isAggregatedDiff: boolean;
  canAggregateDiffs: boolean;
  activeConvIdFromExp: string | null;
  onSelectAllDiffs: () => void;
  onScopeToConversationAllDiffs: (convId: string) => void;
  onSelectExperiment: (expId: string) => void;
  onSelectCandidate: (expId: string, candidateId: string) => void;
  onAdoptCandidate: (expId: string, candidateId: string) => void;
  onDiscardExperiment: (expId: string) => void;
  onRestoreExperiment: (expId: string) => void;
  onUnpinExperiment?: (expId: string) => void;
}

export function ExperimentTreeMenu({
  variant,
  conversationId,
  experiments,
  activeExpId,
  activeCandId,
  isAggregatedDiff,
  canAggregateDiffs,
  activeConvIdFromExp,
  onSelectAllDiffs,
  onScopeToConversationAllDiffs,
  onSelectExperiment,
  onSelectCandidate,
  onAdoptCandidate,
  onDiscardExperiment,
  onRestoreExperiment,
  onUnpinExperiment,
}: ExperimentTreeMenuProps) {
  const [secondaryOpen, setSecondaryOpen] = useState(false);

  const { active, secondary, promotableCount } = partitionExperimentsForTree(experiments);
  const showSecondary = active.length === 0 || secondaryOpen;
  const itemPrefix = variant === "menu" ? "switch" : "side";

  const renderExperimentGroup = (exp: ExperimentSummary, idx: number, isSecondary: boolean) => {
    const expActive = !isAggregatedDiff && exp.id === activeExpId;
    const discarded = isSummaryDiscarded(exp);
    const replayOnly = isSummaryReplayOnly(exp);
    const promotable = isSummaryPromotable(exp);
    const nodes = exp.candidates ?? [];
    const flatTree = flattenCandidateTree(nodes, discarded ? null : exp.adopted_candidate_id);

    return (
      <div
        key={exp.id}
        className={`as-tree-exp ${expActive ? "is-exp-active" : ""} ${isSecondary ? "is-secondary" : ""}`}
        data-testid={`tree-exp-${exp.id}`}
      >
        <div className={`as-switcher-item as-tree-exp-row ${expActive ? "is-active" : ""}`}>
          <button
            type="button"
            role={variant === "menu" ? "menuitem" : undefined}
            className={`as-switcher-item-btn ${expActive ? "is-active" : ""}`}
            data-testid={`${itemPrefix}-exp-${exp.id}`}
            onClick={() => onSelectExperiment(exp.id)}
          >
            {variant === "menu" && (
              <span className="as-switcher-check">
                {expActive && flatTree.length === 0 ? <IconCheck /> : null}
              </span>
            )}
            <span className="as-switcher-item-body">
              <span className="as-switcher-item-title">
                {!isSecondary && idx === 0 && <span className="as-latest-dot">最新</span>}
                <span className="as-tree-exp-title">{exp.title}</span>
                {discarded && <span className="as-tree-tag is-discarded">已放弃</span>}
                {!discarded && replayOnly && <span className="as-tree-tag">临时回放</span>}
              </span>
              {flatTree.length === 0 && (
                <span className="as-switcher-item-meta">
                  {exp.candidate_count} 候选 · {exp.run_count} 运行
                </span>
              )}
            </span>
          </button>

          <div className="as-tree-exp-actions">
            {!discarded && promotable && (
              <button
                type="button"
                className="as-tree-action-btn"
                data-testid={`tree-discard-${exp.id}`}
                title="标为已放弃（保留记录，移出待落码清单）"
                onClick={(e) => {
                  e.stopPropagation();
                  onDiscardExperiment(exp.id);
                }}
              >
                放弃
              </button>
            )}
            {discarded && (
              <button
                type="button"
                className="as-tree-action-btn is-restore"
                data-testid={`tree-restore-${exp.id}`}
                title="恢复到待落码清单"
                onClick={(e) => {
                  e.stopPropagation();
                  onRestoreExperiment(exp.id);
                }}
              >
                恢复
              </button>
            )}
            {conversationId && onUnpinExperiment && (
              <button
                type="button"
                className="as-switcher-rm"
                aria-label={`移除 ${exp.title}`}
                title="从本对话移除"
                onClick={(e) => {
                  e.stopPropagation();
                  onUnpinExperiment(exp.id);
                }}
              >
                <IconX />
              </button>
            )}
          </div>
        </div>

        {flatTree.length > 0 && (
          <div className="as-tree-nodes" data-testid={`tree-nodes-${exp.id}`}>
            {flatTree.map(({ node, prefix, isAdopted }) => {
              const nodeSelected = expActive && activeCandId === node.id;
              const runStat = formatNodeRunStat(node);
              const canAdopt = !isAdopted && node.kind !== "replay" && node.label !== "replay";
              return (
                <div
                  key={node.id}
                  className={`as-tree-node-row ${nodeSelected ? "is-selected" : ""} ${isAdopted ? "is-adopted" : ""}`}
                  data-testid={`tree-node-${node.id}`}
                >
                  <button
                    type="button"
                    role={variant === "menu" ? "menuitem" : undefined}
                    className="as-tree-node-btn"
                    data-testid={`tree-select-${node.id}`}
                    onClick={() => onSelectCandidate(exp.id, node.id)}
                    title={node.target_file ? `${node.label} (${node.target_file})` : node.label}
                  >
                    <span className="as-tree-branch" aria-hidden="true">
                      {prefix}
                    </span>
                    <span
                      className={`as-tree-dot ${isAdopted ? "is-adopted" : ""}`}
                      aria-hidden="true"
                    >
                      {isAdopted ? "●" : "○"}
                    </span>
                    <span className="as-tree-node-label">{node.label}</span>
                    {runStat && (
                      <span
                        className={`as-tree-node-stat ${
                          node.failed_count > 0
                            ? "is-fail"
                            : node.passed_count > 0
                              ? "is-pass"
                              : ""
                        }`}
                      >
                        {runStat}
                      </span>
                    )}
                  </button>

                  {isAdopted &&
                    !discarded &&
                    (node.no_change ? (
                      <span
                        className="as-tree-nochange-pill"
                        data-testid={`tree-adopted-${node.id}`}
                        title="此版本相对基线无改动，无需修改目标文件"
                      >
                        无需落码
                      </span>
                    ) : (
                      <span className="as-tree-adopted-pill" data-testid={`tree-adopted-${node.id}`}>
                        待落码
                      </span>
                    ))}
                  {canAdopt && (
                    <button
                      type="button"
                      className="as-tree-adopt-btn"
                      data-testid={`tree-adopt-${node.id}`}
                      title={
                        node.no_change
                          ? "将此无改动版本设为当前采用版本（不修改目标文件）"
                          : "设为该实验的待落码版本"
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        onAdoptCandidate(exp.id, node.id);
                      }}
                    >
                      {node.no_change ? "采用（不改）" : "设为待落码"}
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className={`as-tree-root is-${variant}`}>
      {variant === "menu" && (
        <div className="as-switcher-head">
          {conversationId ? "本对话实验（候选树）" : "全部实验"}
        </div>
      )}

      {canAggregateDiffs && (
        <div className={`as-switcher-item ${isAggregatedDiff ? "is-active" : ""}`}>
          <button
            type="button"
            role={variant === "menu" ? "menuitem" : undefined}
            className="as-switcher-item-btn"
            data-testid={`${itemPrefix}-exp-all`}
            onClick={onSelectAllDiffs}
          >
            {variant === "menu" && (
              <span className="as-switcher-check">
                {isAggregatedDiff ? <IconCheck /> : null}
              </span>
            )}
            <span className="as-switcher-item-body">
              <span className="as-switcher-item-title">
                全部改动
                {promotableCount > 0 && (
                  <span className="as-tree-count-pill">{promotableCount} 待落码</span>
                )}
              </span>
              <span className="as-switcher-item-meta">
                {promotableCount > 0
                  ? `汇总本对话 ${promotableCount} 个待落码候选`
                  : `汇总本对话 ${experiments.length} 个实验`}
              </span>
            </span>
          </button>
        </div>
      )}

      {!canAggregateDiffs && activeConvIdFromExp && (
        <div className="as-switcher-item">
          <button
            type="button"
            role={variant === "menu" ? "menuitem" : undefined}
            className="as-switcher-item-btn"
            data-testid={`${itemPrefix}-exp-conv-all`}
            onClick={() => onScopeToConversationAllDiffs(activeConvIdFromExp)}
          >
            {variant === "menu" && <span className="as-switcher-check" />}
            <span className="as-switcher-item-body">
              <span className="as-switcher-item-title">本会话全部改动</span>
              <span className="as-switcher-item-meta">仅汇总当前实验所属会话的待落码改动</span>
            </span>
          </button>
        </div>
      )}

      {active.length > 0 && (
        <div className="as-tree-section">
          {promotableCount > 0 && (
            <div className="as-tree-section-label">待落码 ({promotableCount})</div>
          )}
          {active.map((exp, idx) => renderExperimentGroup(exp, idx, false))}
        </div>
      )}

      {secondary.length > 0 && (
        <div className="as-tree-section is-secondary-section">
          {active.length > 0 && (
            <button
              type="button"
              className={`as-tree-secondary-toggle ${showSecondary ? "is-open" : ""}`}
              data-testid="tree-secondary-toggle"
              aria-expanded={showSecondary}
              onClick={() => setSecondaryOpen((v) => !v)}
            >
              <IconChevronDown />
              <span>已放弃 / 临时回放 ({secondary.length})</span>
            </button>
          )}
          {showSecondary && secondary.map((exp, idx) => renderExperimentGroup(exp, idx, true))}
        </div>
      )}

      {experiments.length === 0 && <div className="as-side-empty">没有匹配的实验</div>}
    </div>
  );
}
