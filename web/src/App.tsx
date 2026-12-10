import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  DiffHunk,
  ExperimentDetail,
  ExperimentSummary,
  HostCapabilities,
  InitialStatePayload,
} from "./types";
import { createTransport } from "./lib/transport";
import { DiffView } from "./components/DiffView";
import { RunsView } from "./components/RunsView";
import { IconAssayMark, IconCheck, IconChevronDown, IconX } from "./components/Icons";

export default function App() {
  const transport = useMemo(() => createTransport(), []);
  const [capabilities, setCapabilities] = useState<HostCapabilities>(transport.capabilities);
  const [conversationId, setConversationId] = useState<string | null>(null);
  const [experiments, setExperiments] = useState<ExperimentSummary[]>([]);
  const [activeExpId, setActiveExpId] = useState<string | null>(null);
  const [activeCandId, setActiveCandId] = useState<string | null>(() => {
    if (typeof window === "undefined" || !window.location.protocol.startsWith("http")) {
      return null;
    }
    return new URLSearchParams(window.location.search).get("candidate");
  });
  const [detail, setDetail] = useState<ExperimentDetail | null>(null);
  const [translationConfigured, setTranslationConfigured] = useState(true);
  const [tab, setTab] = useState<"diff" | "runs">("diff");
  const [loading, setLoading] = useState(true);
  const [toast, setToast] = useState<string | null>(null);
  const [pendingComments, setPendingComments] = useState<
    Array<{ reviewId: string; hunkId: string; handoffText: string }>
  >([]);
  const [bilingualWide, setBilingualWide] = useState(true);
  const [searchQuery, setSearchQuery] = useState("");
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [viewportWidth, setViewportWidth] = useState(() =>
    typeof window !== "undefined" ? window.innerWidth : 420,
  );
  const [mode, setMode] = useState<"dark" | "light">(() =>
    document.documentElement.getAttribute("data-mode") === "light" ? "light" : "dark",
  );
  const activeExpRef = useRef<string | null>(null);
  activeExpRef.current = activeExpId;
  const activeCandRef = useRef<string | null>(activeCandId);
  activeCandRef.current = activeCandId;
  const detailRef = useRef<ExperimentDetail | null>(null);
  detailRef.current = detail;
  const expReqSeqRef = useRef(0);
  const tabRef = useRef<"diff" | "runs">("diff");
  tabRef.current = tab;
  const switcherRef = useRef<HTMLDivElement | null>(null);

  const isWide = viewportWidth >= 900;

  const resolveCandidateId = (
    nextDetail: ExperimentDetail | null,
    preferred: string | null,
  ): string | null => {
    const diffs = nextDetail?.diffs ?? [];
    if (diffs.length === 0) return null;
    if (preferred && diffs.some((d) => d.candidate_id === preferred)) {
      return preferred;
    }
    return diffs[diffs.length - 1].candidate_id;
  };

  const syncBrowserUrl = useCallback(
    (
      nextExpId: string | null,
      nextTab: "diff" | "runs",
      nextCandId: string | null,
      historyMode: "replace" | "push",
    ) => {
      if (
        capabilities.isMcpApp ||
        typeof window === "undefined" ||
        !window.location.protocol.startsWith("http")
      ) {
        return;
      }
      try {
        const url = new URL(window.location.href);
        if (nextExpId) {
          url.searchParams.set("experiment", nextExpId);
        } else {
          url.searchParams.delete("experiment");
        }
        if (nextTab === "runs") {
          url.searchParams.set("tab", "runs");
        } else {
          url.searchParams.delete("tab");
        }
        if (nextCandId) {
          url.searchParams.set("candidate", nextCandId);
        } else {
          url.searchParams.delete("candidate");
        }
        const nextRelative = `${url.pathname}${url.search}${url.hash}`;
        const curRelative = `${window.location.pathname}${window.location.search}${window.location.hash}`;
        if (nextRelative === curRelative) return;
        if (historyMode === "push") {
          window.history.pushState(null, "", nextRelative);
        } else {
          window.history.replaceState(null, "", nextRelative);
        }
      } catch {
        // Ignore restricted history API in sandboxed frames
      }
    },
    [capabilities.isMcpApp],
  );

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => {
      setToast((prev) => (prev === msg ? null : prev));
    }, 2600);
  }, []);

  const applyPayload = useCallback(
    (payload: InitialStatePayload) => {
      setLoading(false);
      if (payload.conversation_id !== undefined) {
        setConversationId(payload.conversation_id ?? null);
      }
      if (payload.translation_configured !== undefined) {
        setTranslationConfigured(Boolean(payload.translation_configured));
      }
      setExperiments(payload.experiments ?? []);
      const nextTab: "diff" | "runs" =
        payload.tab === "runs" ? "runs" : payload.tab === "diff" ? "diff" : tabRef.current;
      if (payload.tab === "diff" || payload.tab === "runs") {
        setTab(payload.tab);
      }
      const nextId =
        payload.active_experiment_id ??
        payload.detail?.experiment.id ??
        payload.experiments?.[0]?.id ??
        null;
      const nextDetail = payload.detail ?? null;
      const resolvedCand = resolveCandidateId(nextDetail, activeCandRef.current);
      const urlCand = (nextDetail?.diffs.length ?? 0) > 1 ? resolvedCand : null;
      tabRef.current = nextTab;
      activeExpRef.current = nextId;
      activeCandRef.current = resolvedCand;
      detailRef.current = nextDetail;
      setActiveExpId(nextId);
      setActiveCandId(resolvedCand);
      setDetail(nextDetail);
      syncBrowserUrl(nextId, nextTab, urlCand, "replace");
    },
    [syncBrowserUrl],
  );

  const refreshActiveExperiment = useCallback(
    async (expId: string) => {
      try {
        const fresh = await transport.getExperiment(expId);
        if (activeExpRef.current === expId) {
          setDetail(fresh);
        }
      } catch {
        // Ignore transient refresh failure
      }
    },
    [transport],
  );

  useEffect(() => {
    const onResize = () => setViewportWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  useEffect(() => {
    if (!switcherOpen) return;
    const onDocClick = (e: MouseEvent) => {
      if (switcherRef.current && !switcherRef.current.contains(e.target as Node)) {
        setSwitcherOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  }, [switcherOpen]);

  useEffect(() => {
    void transport.connect({
      onPayload: applyPayload,
      onTheme: (t) => setMode(t),
      onCapabilities: (caps) => setCapabilities(caps),
      onServerEvent: (eid) => {
        if (activeExpRef.current === eid) {
          void refreshActiveExperiment(eid);
        }
      },
    });
  }, [transport, applyPayload, refreshActiveExperiment]);

  const hasPendingTranslation = Boolean(
    translationConfigured && detail?.diffs.some((d) => d.pending_translations > 0),
  );
  useEffect(() => {
    if (!hasPendingTranslation || !activeExpId) return;
    const timer = setInterval(() => {
      void refreshActiveExperiment(activeExpId);
    }, 1500);
    return () => clearInterval(timer);
  }, [hasPendingTranslation, activeExpId, refreshActiveExperiment]);

  useEffect(() => {
    if (capabilities.isMcpApp || typeof window === "undefined") return;
    const onPopState = () => {
      const params = new URLSearchParams(window.location.search);
      const urlExpId = params.get("experiment");
      const urlTab: "diff" | "runs" = params.get("tab") === "runs" ? "runs" : "diff";
      const urlCandId = params.get("candidate");
      tabRef.current = urlTab;
      setTab(urlTab);
      if (urlExpId && urlExpId !== activeExpRef.current) {
        const reqSeq = ++expReqSeqRef.current;
        activeExpRef.current = urlExpId;
        activeCandRef.current = urlCandId;
        detailRef.current = null;
        setActiveExpId(urlExpId);
        setActiveCandId(urlCandId);
        void transport
          .getExperiment(urlExpId)
          .then((next) => {
            if (reqSeq === expReqSeqRef.current && activeExpRef.current === urlExpId) {
              const latestCand = activeCandRef.current;
              const resolvedCand = resolveCandidateId(next, latestCand);
              activeCandRef.current = resolvedCand;
              detailRef.current = next;
              setActiveCandId(resolvedCand);
              setDetail(next);
            }
          })
          .catch(() => {
            if (reqSeq === expReqSeqRef.current && activeExpRef.current === urlExpId) {
              showToast("加载实验失败");
            }
          });
      } else if (detailRef.current && detailRef.current.experiment.id === urlExpId) {
        const resolvedCand = resolveCandidateId(detailRef.current, urlCandId);
        activeCandRef.current = resolvedCand;
        setActiveCandId(resolvedCand);
      } else {
        activeCandRef.current = urlCandId;
        setActiveCandId(urlCandId);
      }
    };
    window.addEventListener("popstate", onPopState);
    return () => window.removeEventListener("popstate", onPopState);
  }, [capabilities.isMcpApp, transport, showToast]);

  const handleSelectExperiment = async (expId: string) => {
    const reqSeq = ++expReqSeqRef.current;
    activeExpRef.current = expId;
    activeCandRef.current = null;
    detailRef.current = null;
    setActiveExpId(expId);
    setActiveCandId(null);
    setSwitcherOpen(false);
    syncBrowserUrl(expId, tabRef.current, null, "push");
    try {
      const next = await transport.getExperiment(expId);
      if (reqSeq === expReqSeqRef.current && activeExpRef.current === expId) {
        const resolvedCand = resolveCandidateId(next, activeCandRef.current);
        const urlCand = next.diffs.length > 1 ? resolvedCand : null;
        activeCandRef.current = resolvedCand;
        detailRef.current = next;
        setActiveCandId(resolvedCand);
        setDetail(next);
        syncBrowserUrl(expId, tabRef.current, urlCand, "replace");
      }
    } catch {
      if (reqSeq === expReqSeqRef.current && activeExpRef.current === expId) {
        showToast("加载实验失败");
      }
    }
  };

  const handleSelectCandidate = (candidateId: string) => {
    activeCandRef.current = candidateId;
    setActiveCandId(candidateId);
    const urlCand = (detailRef.current?.diffs.length ?? 0) > 1 ? candidateId : null;
    syncBrowserUrl(activeExpRef.current, tabRef.current, urlCand, "push");
  };

  const handleSelectTab = (nextTab: "diff" | "runs") => {
    tabRef.current = nextTab;
    setTab(nextTab);
    const urlCand = (detailRef.current?.diffs.length ?? 0) > 1 ? activeCandRef.current : null;
    syncBrowserUrl(activeExpRef.current, nextTab, urlCand, "push");
  };

  const handleUnpin = async (expId: string) => {
    if (!conversationId) return;
    try {
      const remaining = await transport.unpinExperiment(conversationId, expId);
      setExperiments(remaining);
      if (activeExpId === expId) {
        const nextId = remaining[0]?.id ?? null;
        activeExpRef.current = nextId;
        activeCandRef.current = null;
        setActiveExpId(nextId);
        setActiveCandId(null);
        if (nextId) {
          const nextDetail = await transport.getExperiment(nextId);
          const resolvedCand = resolveCandidateId(nextDetail, null);
          const urlCand = nextDetail.diffs.length > 1 ? resolvedCand : null;
          activeCandRef.current = resolvedCand;
          detailRef.current = nextDetail;
          setActiveCandId(resolvedCand);
          setDetail(nextDetail);
          syncBrowserUrl(nextId, tabRef.current, urlCand, "replace");
        } else {
          detailRef.current = null;
          setDetail(null);
          syncBrowserUrl(null, tabRef.current, null, "replace");
        }
      }
    } catch {
      showToast("移除失败");
    }
  };

  const handleRetryTranslation = async () => {
    if (!activeExpId) return;
    showToast("正在重新翻译改动块…");
    try {
      const updated = await transport.retryTranslation(activeExpId, true);
      if (updated) setDetail(updated);
    } catch {
      showToast("翻译服务未配置或不可用");
    }
  };

  const handleSubmitComment = async (params: {
    candidateId: string;
    hunk: DiffHunk;
    side: "before" | "after";
    lang: "zh" | "en";
    selectedQuote?: string;
    body: string;
    mode: "context" | "copy";
  }) => {
    if (!activeExpId) return;
    const dispatchedTo = params.mode === "context" ? "model_context" : "clipboard";
    const quoteEn = params.selectedQuote
      ? params.lang === "en"
        ? params.selectedQuote
        : ""
      : params.side === "before"
        ? params.hunk.before || params.hunk.after
        : params.hunk.after || params.hunk.before;
    const quoteZh = params.selectedQuote
      ? params.lang === "zh"
        ? params.selectedQuote
        : ""
      : params.side === "before"
        ? params.hunk.before_zh || params.hunk.after_zh
        : params.hunk.after_zh || params.hunk.before_zh;

    const res = await transport.saveReview({
      experiment_id: activeExpId,
      candidate_id: params.candidateId,
      hunk_id: params.hunk.hunk_id,
      quote_en: quoteEn,
      quote_zh: quoteZh,
      body: params.body,
      intent: "comment",
      dispatched_to: dispatchedTo,
    });
    if (res.detail) {
      setDetail(res.detail);
    }

    if (params.mode === "context") {
      const next = [
        ...pendingComments,
        {
          reviewId: res.review.id,
          hunkId: params.hunk.hunk_id,
          handoffText: res.handoff_text,
        },
      ];
      setPendingComments(next);
      const ok = await transport.updateChatContext(next.map((item) => item.handoffText));
      showToast(ok ? `已加入对话 (${next.length})` : "评论已保存");
    } else {
      try {
        await navigator.clipboard.writeText(res.handoff_text);
        showToast("已保存并复制到剪贴板");
      } catch {
        showToast("评论已保存");
      }
    }
  };

  const handleDeleteComment = async (reviewId: string) => {
    try {
      const updated = await transport.deleteReview(reviewId);
      if (updated) {
        setDetail(updated);
      }
      const next = pendingComments.filter((item) => item.reviewId !== reviewId);
      if (next.length !== pendingComments.length) {
        setPendingComments(next);
        await transport.updateChatContext(next.map((item) => item.handoffText));
      }
      showToast("已删除评论");
    } catch {
      showToast("删除评论失败");
    }
  };

  const handleClearContext = async () => {
    setPendingComments([]);
    await transport.updateChatContext([]);
    showToast("已清空待发评论");
  };

  const queuedReviewIds = useMemo(
    () => new Set(pendingComments.map((item) => item.reviewId)),
    [pendingComments],
  );

  const toggleBrowserMode = () => {
    const next = mode === "dark" ? "light" : "dark";
    setMode(next);
    document.documentElement.setAttribute("data-mode", next);
  };

  const filteredExperiments = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return experiments;
    return experiments.filter(
      (e) =>
        e.title.toLowerCase().includes(q) ||
        e.id.toLowerCase().includes(q) ||
        Object.values(e.labels).some((v) => v.toLowerCase().includes(q)),
    );
  }, [experiments, searchQuery]);

  const activeSummary = useMemo(
    () => experiments.find((e) => e.id === activeExpId) ?? null,
    [experiments, activeExpId],
  );

  const runCount = detail?.runs.length ?? 0;

  return (
    <div
      className={`as-shell ${isWide ? "is-wide" : "is-narrow"}`}
      data-testid="assay-shell"
      data-layout={isWide ? "wide" : "narrow"}
    >
      <header className="as-topbar" data-testid="assay-topbar">
        <div className="as-topbar-left" ref={switcherRef}>
          {!isWide && (
            experiments.length <= 1 ? (
              <span
                className="as-single-title"
                title={activeSummary?.title ?? detail?.experiment.title ?? "Assay"}
              >
                {activeSummary?.title ?? detail?.experiment.title ?? "Assay"}
              </span>
            ) : (
              <div className="as-switcher-wrap">
                <button
                  type="button"
                  className="as-switcher-btn"
                  data-testid="exp-switcher-btn"
                  aria-expanded={switcherOpen}
                  onClick={() => setSwitcherOpen((v) => !v)}
                  title={activeSummary?.title ?? "切换本对话实验"}
                >
                  <span className="as-switcher-label">
                    {activeSummary?.title ?? detail?.experiment.title ?? "选择实验"}
                  </span>
                  <span className="as-switcher-count">{experiments.length}</span>
                  <IconChevronDown />
                </button>
                {switcherOpen && (
                  <div className="as-switcher-menu" role="menu" data-testid="exp-switcher-menu">
                    <div className="as-switcher-head">
                      {conversationId ? "本对话实验（最新在前）" : "全部实验"}
                    </div>
                    {experiments.map((exp, idx) => {
                      const active = exp.id === activeExpId;
                      return (
                        <div
                          key={exp.id}
                          className={`as-switcher-item ${active ? "is-active" : ""}`}
                        >
                          <button
                            type="button"
                            role="menuitem"
                            className="as-switcher-item-btn"
                            data-testid={`switch-exp-${exp.id}`}
                            onClick={() => void handleSelectExperiment(exp.id)}
                          >
                            <span className="as-switcher-check">
                              {active ? <IconCheck /> : null}
                            </span>
                            <span className="as-switcher-item-body">
                              <span className="as-switcher-item-title">
                                {idx === 0 && <span className="as-latest-dot">最新</span>}
                                {exp.title}
                              </span>
                              <span className="as-switcher-item-meta">
                                {exp.candidate_count} 候选 · {exp.run_count} 运行
                              </span>
                            </span>
                          </button>
                          {conversationId && (
                            <button
                              type="button"
                              className="as-switcher-rm"
                              aria-label={`移除 ${exp.title}`}
                              onClick={() => void handleUnpin(exp.id)}
                            >
                              <IconX />
                            </button>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            )
          )}
          {isWide && (
            <div className="as-wide-brand">
              <IconAssayMark />
              <span className="as-brand-name">Assay</span>
              {detail && <span className="as-wide-title">{detail.experiment.title}</span>}
            </div>
          )}
        </div>

        <div className="as-topbar-right">
          <div className="as-tab-switch" role="tablist" aria-label="View mode">
            <button
              type="button"
              role="tab"
              aria-selected={tab === "diff"}
              className={`as-tab-btn ${tab === "diff" ? "is-active" : ""}`}
              data-testid="tab-diff"
              onClick={() => handleSelectTab("diff")}
            >
              改动
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "runs"}
              className={`as-tab-btn ${tab === "runs" ? "is-active" : ""}`}
              data-testid="tab-runs"
              onClick={() => handleSelectTab("runs")}
            >
              运行{runCount > 0 ? ` (${runCount})` : ""}
            </button>
          </div>
          {!capabilities.isMcpApp && (
            <button
              type="button"
              className="as-mode-btn"
              data-testid="toggle-theme-mode"
              onClick={toggleBrowserMode}
              title="切换明暗主题"
            >
              {mode === "dark" ? "浅色" : "深色"}
            </button>
          )}
        </div>
      </header>

      {pendingComments.length > 0 && (
        <div className="as-context-bar" data-testid="pending-context-bar">
          <span>已加入对话 {pendingComments.length} 条评论（发送下一条消息时一并带给 Agent）</span>
          <button type="button" className="as-inline-link" onClick={() => void handleClearContext()}>
            清空
          </button>
        </div>
      )}

      <div className="as-body">
        {isWide && (
          <aside className="as-sidebar" data-testid="assay-sidebar">
            <input
              type="search"
              className="as-search"
              placeholder="筛选实验或标签…"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
            />
            <div className="as-sidebar-list">
              {filteredExperiments.map((exp) => (
                <button
                  key={exp.id}
                  type="button"
                  className={`as-side-item ${exp.id === activeExpId ? "is-active" : ""}`}
                  data-testid={`side-exp-${exp.id}`}
                  onClick={() => void handleSelectExperiment(exp.id)}
                >
                  <div className="as-side-title">{exp.title}</div>
                  <div className="as-side-meta">
                    <span>{exp.id}</span>
                    <span>
                      {exp.candidate_count} 候选 · {exp.run_count} 运行
                    </span>
                  </div>
                </button>
              ))}
              {filteredExperiments.length === 0 && (
                <div className="as-side-empty">没有匹配的实验</div>
              )}
            </div>
          </aside>
        )}

        <main
          className={`as-main ${tab === "runs" && detail && detail.runs.length > 0 ? "is-run-detail" : ""}`}
          data-testid="assay-main"
        >
          {loading ? (
            <div className="as-empty">加载中…</div>
          ) : !detail ? (
            <div className="as-empty" data-testid="empty-state">
              {conversationId
                ? "当前对话还没有 Assay 实验。"
                : "暂无实验。运行 assay replay 或 assay import 即可在此审阅。"}
            </div>
          ) : tab === "diff" ? (
            <DiffView
              key={detail.experiment.id}
              experimentId={detail.experiment.id}
              diffs={detail.diffs}
              selectedCandidateId={activeCandId}
              onSelectCandidate={handleSelectCandidate}
              reviews={detail.reviews}
              queuedReviewIds={queuedReviewIds}
              capabilities={capabilities}
              isWide={isWide}
              bilingualWide={bilingualWide}
              translationConfigured={translationConfigured}
              onToggleBilingualWide={() => setBilingualWide((v) => !v)}
              onRetryTranslation={() => void handleRetryTranslation()}
              onOpenLink={(url) => void transport.openLink(url)}
              onSubmitComment={handleSubmitComment}
              onDeleteComment={handleDeleteComment}
            />
          ) : (
            <RunsView
              key={detail.experiment.id}
              runs={detail.runs}
              isWide={isWide}
              onLoadRunDetail={(runId) => transport.getRunDetail(runId)}
              onOpenLink={(url) => void transport.openLink(url)}
              onNotify={showToast}
            />
          )}
        </main>
      </div>

      {toast && (
        <div className="as-toast" role="status" data-testid="assay-toast">
          {toast}
        </div>
      )}
    </div>
  );
}
