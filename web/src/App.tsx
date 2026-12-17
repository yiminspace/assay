import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  AdoptionStatus,
  DiffHunk,
  ExperimentDetail,
  ExperimentSummary,
  HostCapabilities,
  InitialStatePayload,
} from "./types";
import {
  collectConversationVersionNumbers,
  computeMissingVersionsForDiffs,
  isAdhocReplayDetail,
} from "./lib/allDiffs";
import { createTransport } from "./lib/transport";
import { partitionExperimentsForTree } from "./lib/candidateTree";
import {
  INITIAL_ORIGINAL_COLLAPSE_STATE,
  areAllOriginalsCollapsed,
  collectAggregatedTranslatedHunkKeys,
  collectDiffTranslatedHunkKeys,
  toggleAllOriginals,
  toggleSingleOriginal,
  type OriginalCollapseState,
} from "./lib/originalCollapse";
import { loadViewedMap, saveViewedMap, type ViewedMap } from "./lib/viewedState";
import { AllDiffsView } from "./components/AllDiffsView";
import { DiffView } from "./components/DiffView";
import { ExperimentTreeMenu } from "./components/ExperimentTreeMenu";
import { RunsView } from "./components/RunsView";
import { IconAssayMark, IconChevronDown } from "./components/Icons";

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
  const [detailsByExpId, setDetailsByExpId] = useState<Record<string, ExperimentDetail>>({});
  const [selectedCandByExp, setSelectedCandByExp] = useState<Record<string, string>>({});
  const [secondaryExpanded, setSecondaryExpanded] = useState(false);
  const [loadingExpIds, setLoadingExpIds] = useState<Set<string>>(() => new Set());
  const [viewAllDiffs, setViewAllDiffs] = useState(false);
  const [diffSelectionNonce, setDiffSelectionNonce] = useState(0);
  const [translationConfigured, setTranslationConfigured] = useState(true);
  const [originalCollapse, setOriginalCollapse] = useState<OriginalCollapseState>(
    INITIAL_ORIGINAL_COLLAPSE_STATE,
  );
  const [viewedMap, setViewedMap] = useState<ViewedMap>(() => loadViewedMap());
  const [diffLayoutMode, setDiffLayoutMode] = useState<"merged" | "split">(() => {
    if (typeof window === "undefined") return "merged";
    try {
      return window.localStorage.getItem("as_diff_mode") === "split" ? "split" : "merged";
    } catch {
      return "merged";
    }
  });
  const handleChangeDiffLayoutMode = useCallback((next: "merged" | "split") => {
    setDiffLayoutMode(next);
    try {
      window.localStorage.setItem("as_diff_mode", next);
    } catch {
      // Ignore restricted storage in sandboxed frames
    }
  }, []);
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
  const conversationIdRef = useRef<string | null>(null);
  conversationIdRef.current = conversationId;
  const experimentsRef = useRef<ExperimentSummary[]>([]);
  experimentsRef.current = experiments;
  const isMountedRef = useRef(true);
  const detailRef = useRef<ExperimentDetail | null>(null);
  detailRef.current = detail;
  const detailsByExpIdRef = useRef<Record<string, ExperimentDetail>>({});
  detailsByExpIdRef.current = detailsByExpId;
  const inflightExpIdsRef = useRef<Set<string>>(new Set());
  const viewAllDiffsRef = useRef(false);
  viewAllDiffsRef.current = viewAllDiffs;
  const expReqSeqRef = useRef(0);
  const expDetailSeqRef = useRef<Record<string, number>>({});
  const tabRef = useRef<"diff" | "runs">("diff");
  tabRef.current = tab;
  const switcherRef = useRef<HTMLDivElement | null>(null);

  const bumpExpDetailSeq = useCallback((expId: string): number => {
    const next = (expDetailSeqRef.current[expId] ?? 0) + 1;
    expDetailSeqRef.current[expId] = next;
    return next;
  }, []);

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
    const adopted = nextDetail?.adopted_candidate_id;
    if (adopted && diffs.some((d) => d.candidate_id === adopted)) {
      return adopted;
    }
    return diffs[diffs.length - 1].candidate_id;
  };

  const syncBrowserUrl = useCallback(
    (
      nextExpId: string | null,
      nextTab: "diff" | "runs",
      nextCandId: string | null,
      historyMode: "replace" | "push",
      nextConvId?: string | null,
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
        if (nextConvId !== undefined) {
          if (nextConvId) {
            url.searchParams.set("conversation_id", nextConvId);
          } else {
            url.searchParams.delete("conversation_id");
          }
        }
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
    (
      payload: InitialStatePayload,
      opts?: {
        forceViewAll?: boolean;
        historyMode?: "replace" | "push";
        syncConversation?: boolean;
        preferredCandId?: string | null;
      },
    ) => {
      setLoading(false);
      const nextConvId =
        payload.conversation_id !== undefined ? (payload.conversation_id ?? null) : conversationIdRef.current;
      if (payload.conversation_id !== undefined) {
        conversationIdRef.current = nextConvId;
        setConversationId(nextConvId);
      }
      if (payload.translation_configured !== undefined) {
        setTranslationConfigured(Boolean(payload.translation_configured));
      }
      const nextExps = payload.experiments ?? [];
      experimentsRef.current = nextExps;
      setExperiments(nextExps);
      const nextTab: "diff" | "runs" =
        payload.tab === "runs" ? "runs" : payload.tab === "diff" ? "diff" : tabRef.current;
      if (payload.tab === "diff" || payload.tab === "runs") {
        setTab(payload.tab);
      }
      const nextId =
        payload.active_experiment_id ??
        payload.detail?.experiment.id ??
        nextExps[0]?.id ??
        null;
      const nextDetail = payload.detail ?? null;
      const preferredCand =
        opts?.preferredCandId !== undefined
          ? opts.preferredCandId
          : !transport.capabilities.isMcpApp
            ? activeCandRef.current
            : null;
      const resolvedCand = resolveCandidateId(nextDetail, preferredCand);
      const urlCand = (nextDetail?.diffs.length ?? 0) > 1 ? resolvedCand : null;
      const hasExplicitBrowserExp =
        !transport.capabilities.isMcpApp &&
        typeof window !== "undefined" &&
        window.location.protocol.startsWith("http") &&
        new URLSearchParams(window.location.search).has("experiment");
      const isConversationScoped = Boolean(nextConvId);
      const nextViewAll =
        isConversationScoped &&
        nextExps.length > 1 &&
        nextTab === "diff" &&
        (Boolean(opts?.forceViewAll) || transport.capabilities.isMcpApp || !hasExplicitBrowserExp);

      ++expReqSeqRef.current;
      tabRef.current = nextTab;
      activeExpRef.current = nextId;
      activeCandRef.current = resolvedCand;
      detailRef.current = nextDetail;
      viewAllDiffsRef.current = nextViewAll;
      setActiveExpId(nextId);
      setActiveCandId(resolvedCand);
      setDetail(nextDetail);
      setViewAllDiffs(nextViewAll);
      setSelectedCandByExp({});
      if (nextDetail) {
        bumpExpDetailSeq(nextDetail.experiment.id);
        setDetailsByExpId((prev) => ({ ...prev, [nextDetail.experiment.id]: nextDetail }));
      }
      syncBrowserUrl(
        nextViewAll ? null : nextId,
        nextTab,
        nextViewAll ? null : urlCand,
        opts?.historyMode ?? "replace",
        opts?.syncConversation ? nextConvId : undefined,
      );
    },
    [bumpExpDetailSeq, syncBrowserUrl, transport.capabilities.isMcpApp],
  );

  const refreshActiveExperiment = useCallback(
    async (expId: string) => {
      const navSeq = expReqSeqRef.current;
      const detailSeq = expDetailSeqRef.current[expId] ?? 0;
      try {
        const fresh = await transport.getExperiment(expId);
        if (!isMountedRef.current || (expDetailSeqRef.current[expId] ?? 0) !== detailSeq) {
          return;
        }
        setDetailsByExpId((prev) => ({ ...prev, [expId]: fresh }));
        if (navSeq === expReqSeqRef.current && activeExpRef.current === expId) {
          const prevAdopted = detailRef.current?.adopted_candidate_id ?? null;
          const nextAdopted = fresh.adopted_candidate_id ?? null;
          const currentCand = activeCandRef.current;
          const currentStillExists = Boolean(
            currentCand && fresh.diffs.some((d) => d.candidate_id === currentCand),
          );
          const shouldFollowAdopted =
            !currentStillExists ||
            (nextAdopted !== null && nextAdopted !== prevAdopted && currentCand === prevAdopted);
          detailRef.current = fresh;
          setDetail(fresh);
          if (shouldFollowAdopted) {
            const resolvedCand = resolveCandidateId(fresh, null);
            activeCandRef.current = resolvedCand;
            setActiveCandId(resolvedCand);
            if (!viewAllDiffsRef.current) {
              const urlCand = fresh.diffs.length > 1 ? resolvedCand : null;
              syncBrowserUrl(expId, tabRef.current, urlCand, "replace");
            }
          }
        }
      } catch {
        // Ignore transient refresh failure
      }
    },
    [syncBrowserUrl, transport],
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
        if (activeExpRef.current === eid || (viewAllDiffsRef.current && detailsByExpIdRef.current[eid])) {
          void refreshActiveExperiment(eid);
        }
      },
    });
  }, [transport, applyPayload, refreshActiveExperiment]);

  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (tab !== "diff" || !viewAllDiffs || experiments.length <= 1) return;
    const missing = experiments.filter((exp) => {
      if (inflightExpIdsRef.current.has(exp.id)) return false;
      const cached = detailsByExpIdRef.current[exp.id];
      if (!cached) return true;
      return (
        cached.experiment.updated_at !== exp.updated_at ||
        cached.candidates.length !== exp.candidate_count ||
        cached.runs.length !== exp.run_count ||
        (cached.adopted_candidate_id ?? null) !== (exp.adopted_candidate_id ?? null) ||
        (cached.adoption_status ?? "active") !== (exp.adoption_status ?? "active")
      );
    });
    if (missing.length === 0) return;

    const seqByExp = new Map<string, number>();
    for (const exp of missing) {
      inflightExpIdsRef.current.add(exp.id);
      seqByExp.set(exp.id, expDetailSeqRef.current[exp.id] ?? 0);
    }
    setLoadingExpIds(new Set(inflightExpIdsRef.current));

    void Promise.all(
      missing.map(async (exp) => {
        try {
          const fetched = await transport.getExperiment(exp.id);
          if (
            isMountedRef.current &&
            (expDetailSeqRef.current[exp.id] ?? 0) === seqByExp.get(exp.id)
          ) {
            setDetailsByExpId((prev) => ({ ...prev, [exp.id]: fetched }));
            if (activeExpRef.current === exp.id && !detailRef.current) {
              detailRef.current = fetched;
              setDetail(fetched);
            }
          }
        } catch {
          // Ignore individual experiment fetch failure
        } finally {
          inflightExpIdsRef.current.delete(exp.id);
          if (isMountedRef.current) {
            setLoadingExpIds(new Set(inflightExpIdsRef.current));
          }
        }
      }),
    );
  }, [tab, viewAllDiffs, experiments, transport]);

  const handleToggleViewed = useCallback((key: string) => {
    setViewedMap((prev) => {
      const next: ViewedMap = { ...prev };
      if (next[key]) {
        delete next[key];
      } else {
        next[key] = true;
      }
      saveViewedMap(next);
      return next;
    });
  }, []);

  const handleSetManyViewed = useCallback((keys: string[], viewed: boolean) => {
    setViewedMap((prev) => {
      const next: ViewedMap = { ...prev };
      for (const k of keys) {
        if (viewed) {
          next[k] = true;
        } else {
          delete next[k];
        }
      }
      saveViewedMap(next);
      return next;
    });
  }, []);

  const pendingTranslationExpIds = useMemo(() => {
    if (!translationConfigured) return [];
    const hasPending = (d: ExperimentDetail["diffs"][number]) =>
      d.pending_translations > 0 || (d.baseline_diff?.pending_translations ?? 0) > 0;
    if (tab === "diff" && viewAllDiffs && experiments.length > 1) {
      return experiments
        .filter((exp) => detailsByExpId[exp.id]?.diffs.some(hasPending))
        .map((exp) => exp.id);
    }
    if (activeExpId && detail?.diffs.some(hasPending)) {
      return [activeExpId];
    }
    return [];
  }, [translationConfigured, tab, viewAllDiffs, experiments, detailsByExpId, activeExpId, detail]);

  useEffect(() => {
    if (pendingTranslationExpIds.length === 0) return;
    const timer = setInterval(() => {
      for (const eid of pendingTranslationExpIds) {
        void refreshActiveExperiment(eid);
      }
    }, 1500);
    return () => clearInterval(timer);
  }, [pendingTranslationExpIds, refreshActiveExperiment]);

  useEffect(() => {
    if (capabilities.isMcpApp || typeof window === "undefined") return;
    const onPopState = () => {
      const params = new URLSearchParams(window.location.search);
      const urlConvId = params.get("conversation_id");
      const urlExpId = params.get("experiment");
      const urlTab: "diff" | "runs" = params.get("tab") === "runs" ? "runs" : "diff";
      const urlCandId = params.get("candidate");

      if ((urlConvId ?? null) !== (conversationIdRef.current ?? null)) {
        void transport
          .getState(urlConvId, urlExpId)
          .then((payload) => {
            payload.tab = urlTab;
            applyPayload(payload, { preferredCandId: urlCandId });
          })
          .catch(() => showToast("加载实验失败"));
        return;
      }

      const nextViewAll =
        Boolean(conversationIdRef.current) &&
        experimentsRef.current.length > 1 &&
        urlTab === "diff" &&
        !urlExpId;
      viewAllDiffsRef.current = nextViewAll;
      setViewAllDiffs(nextViewAll);
      tabRef.current = urlTab;
      setTab(urlTab);
      if (nextViewAll) {
        ++expReqSeqRef.current;
        return;
      }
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
  }, [capabilities.isMcpApp, transport, showToast, applyPayload]);

  const handleSelectExperiment = async (
    expId: string,
    nextTabOverride?: "diff" | "runs",
    preferredCandId?: string | null,
  ) => {
    const reqSeq = ++expReqSeqRef.current;
    const detailSeq = expDetailSeqRef.current[expId] ?? 0;
    const nextTab = nextTabOverride ?? tabRef.current;
    const cached = detailsByExpIdRef.current[expId] ?? null;
    viewAllDiffsRef.current = false;
    tabRef.current = nextTab;
    activeExpRef.current = expId;
    const cachedCand = preferredCandId ?? resolveCandidateId(cached, null);
    activeCandRef.current = cachedCand;
    detailRef.current = cached;
    setViewAllDiffs(false);
    setTab(nextTab);
    setActiveExpId(expId);
    setActiveCandId(cachedCand);
    setDiffSelectionNonce((n) => n + 1);
    setDetail(cached);
    setSwitcherOpen(false);
    syncBrowserUrl(expId, nextTab, (cached?.diffs.length ?? 0) > 1 ? cachedCand : null, "push");
    try {
      const next = await transport.getExperiment(expId);
      if ((expDetailSeqRef.current[expId] ?? 0) !== detailSeq) {
        return;
      }
      setDetailsByExpId((prev) => ({ ...prev, [expId]: next }));
      if (reqSeq === expReqSeqRef.current && activeExpRef.current === expId) {
        const userPickedDuringFetch = activeCandRef.current !== cachedCand;
        const desiredCand = userPickedDuringFetch
          ? activeCandRef.current
          : (preferredCandId ?? null);
        const resolvedCand = resolveCandidateId(next, desiredCand);
        const urlCand = next.diffs.length > 1 ? resolvedCand : null;
        activeCandRef.current = resolvedCand;
        detailRef.current = next;
        setActiveCandId(resolvedCand);
        setDetail(next);
        syncBrowserUrl(expId, tabRef.current, urlCand, "replace");
      }
    } catch {
      if (reqSeq === expReqSeqRef.current && activeExpRef.current === expId && !cached) {
        showToast("加载实验失败");
      }
    }
  };

  const handleSelectTreeCandidate = (expId: string, candidateId: string) => {
    void handleSelectExperiment(expId, "diff", candidateId);
  };

  const handleSetAdoption = async (
    expId: string,
    opts: { status?: AdoptionStatus; adopted_candidate_id?: string },
  ) => {
    const mutationSeq = bumpExpDetailSeq(expId);
    try {
      const res = await transport.setAdoption({
        experiment_id: expId,
        status: opts.status,
        adopted_candidate_id: opts.adopted_candidate_id,
        conversation_id: conversationId,
      });
      if ((expDetailSeqRef.current[expId] ?? 0) !== mutationSeq) {
        return;
      }
      if (res.experiments) {
        setExperiments(res.experiments);
      }
      if (res.detail) {
        setDetailsByExpId((prev) => ({ ...prev, [expId]: res.detail! }));
        if (activeExpRef.current === expId) {
          detailRef.current = res.detail;
          setDetail(res.detail);
          if (opts.adopted_candidate_id) {
            const resolvedCand = resolveCandidateId(
              res.detail,
              res.detail.adopted_candidate_id ?? opts.adopted_candidate_id,
            );
            activeCandRef.current = resolvedCand;
            setActiveCandId(resolvedCand);
            if (!viewAllDiffsRef.current) {
              const urlCand = res.detail.diffs.length > 1 ? resolvedCand : null;
              syncBrowserUrl(expId, tabRef.current, urlCand, "replace");
            }
          }
        }
      }
      if (opts.status === "discarded") {
        showToast("已移入「已放弃」分组");
      } else if (opts.adopted_candidate_id) {
        showToast("已更新待落码版本");
      } else if (opts.status === "active") {
        showToast("已恢复到待落码清单");
      }
    } catch {
      showToast("更新状态失败");
    }
  };

  const handleAdoptCandidate = (expId: string, candidateId: string) => {
    void handleSetAdoption(expId, { status: "active", adopted_candidate_id: candidateId });
  };

  const handleDiscardExperiment = (expId: string) => {
    void handleSetAdoption(expId, { status: "discarded" });
  };

  const handleRestoreExperiment = (expId: string) => {
    void handleSetAdoption(expId, { status: "active" });
  };

  const handleSelectAllDiffs = () => {
    ++expReqSeqRef.current;
    viewAllDiffsRef.current = true;
    tabRef.current = "diff";
    setViewAllDiffs(true);
    setTab("diff");
    setSwitcherOpen(false);
    syncBrowserUrl(null, "diff", null, "push");
  };

  const handleScopeToConversationAllDiffs = async (targetConvId: string) => {
    setSwitcherOpen(false);
    try {
      const scoped = await transport.getState(targetConvId, null);
      scoped.tab = "diff";
      applyPayload(scoped, {
        forceViewAll: true,
        historyMode: "push",
        syncConversation: true,
        preferredCandId: null,
      });
    } catch {
      showToast("加载该会话改动失败");
    }
  };

  const handleJumpToExperimentRuns = (expId: string) => {
    void handleSelectExperiment(expId, "runs");
  };

  const handleJumpToExperimentDiff = (expId: string) => {
    void handleSelectExperiment(expId, "diff");
  };

  const handleSelectCandidate = (candidateId: string) => {
    activeCandRef.current = candidateId;
    setActiveCandId(candidateId);
    setDiffSelectionNonce((n) => n + 1);
    const urlCand = (detailRef.current?.diffs.length ?? 0) > 1 ? candidateId : null;
    syncBrowserUrl(activeExpRef.current, tabRef.current, urlCand, "push");
  };

  const handleSelectTab = (nextTab: "diff" | "runs") => {
    tabRef.current = nextTab;
    setTab(nextTab);
    if (nextTab === "diff" && viewAllDiffsRef.current && experiments.length > 1) {
      syncBrowserUrl(null, "diff", null, "push");
      return;
    }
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

  const handleRetryTranslation = async (targetExpId?: string) => {
    const eid = targetExpId ?? activeExpId;
    if (!eid) return;
    showToast("正在重新翻译改动块…");
    try {
      const updated = await transport.retryTranslation(eid, true);
      if (updated) {
        setDetailsByExpId((prev) => ({ ...prev, [eid]: updated }));
        if (activeExpRef.current === eid) {
          detailRef.current = updated;
          setDetail(updated);
        }
      }
    } catch {
      showToast("翻译服务未配置或不可用");
    }
  };

  const handleSubmitCommentFor = async (
    targetExpId: string,
    params: {
      candidateId: string;
      hunk: DiffHunk;
      side: "before" | "after";
      lang: "zh" | "en";
      selectedQuote?: string;
      body: string;
      mode: "context" | "copy";
    },
  ) => {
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
      experiment_id: targetExpId,
      candidate_id: params.candidateId,
      hunk_id: params.hunk.hunk_id,
      quote_en: quoteEn,
      quote_zh: quoteZh,
      body: params.body,
      intent: "comment",
      dispatched_to: dispatchedTo,
    });
    if (res.detail) {
      setDetailsByExpId((prev) => ({ ...prev, [targetExpId]: res.detail! }));
      if (activeExpRef.current === targetExpId) {
        detailRef.current = res.detail;
        setDetail(res.detail);
      }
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
    await handleSubmitCommentFor(activeExpId, params);
  };

  const handleDeleteCommentFor = async (targetExpId: string, reviewId: string) => {
    try {
      const updated = await transport.deleteReview(reviewId);
      if (updated) {
        setDetailsByExpId((prev) => ({ ...prev, [targetExpId]: updated }));
        if (activeExpRef.current === targetExpId) {
          detailRef.current = updated;
          setDetail(updated);
        }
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

  const handleDeleteComment = async (reviewId: string) => {
    if (!activeExpId) return;
    await handleDeleteCommentFor(activeExpId, reviewId);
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

  const activeConvIdFromExp =
    !conversationId
      ? (activeSummary?.conversation_id ?? detail?.experiment.conversation_id ?? null)
      : null;
  const { promotableCount } = useMemo(
    () => partitionExperimentsForTree(experiments),
    [experiments],
  );
  const canAggregateDiffs = Boolean(conversationId) && experiments.length > 1;
  const isAggregatedDiff = tab === "diff" && viewAllDiffs && canAggregateDiffs;
  const visibleTranslatedHunkKeys = useMemo(() => {
    if (loading || tab !== "diff") return [];
    if (isAggregatedDiff) {
      return collectAggregatedTranslatedHunkKeys(
        experiments,
        detailsByExpId,
        selectedCandByExp,
        secondaryExpanded,
      );
    }
    if (!detail) return [];
    return collectDiffTranslatedHunkKeys(detail.experiment.id, detail.diffs, activeCandId);
  }, [
    loading,
    tab,
    isAggregatedDiff,
    experiments,
    detailsByExpId,
    selectedCandByExp,
    secondaryExpanded,
    detail,
    activeCandId,
  ]);
  const allOriginalsCollapsed = areAllOriginalsCollapsed(
    originalCollapse,
    visibleTranslatedHunkKeys,
  );
  const showToggleAllOriginal = visibleTranslatedHunkKeys.length > 0;
  const handleToggleHunkOriginal = useCallback((key: string) => {
    setOriginalCollapse((prev) => toggleSingleOriginal(prev, key));
  }, []);
  const handleToggleAllOriginals = useCallback(() => {
    setOriginalCollapse((prev) => toggleAllOriginals(prev, visibleTranslatedHunkKeys));
  }, [visibleTranslatedHunkKeys]);
  const handleSelectCandForExp = useCallback((expId: string, candId: string | null) => {
    setSelectedCandByExp((prev) => {
      if (candId === null) {
        if (!(expId in prev)) return prev;
        const next = { ...prev };
        delete next[expId];
        return next;
      }
      return { ...prev, [expId]: candId };
    });
  }, []);
  const showNarrowSwitcher =
    experiments.length > 1 ||
    (experiments.length === 1 &&
      (experiments[0]?.candidates?.length ?? experiments[0]?.candidate_count ?? 0) > 1);
  const switcherCount =
    isAggregatedDiff && promotableCount > 0 ? promotableCount : experiments.length;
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
            !showNarrowSwitcher ? (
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
                  title={isAggregatedDiff ? "本对话全部待落码改动" : (activeSummary?.title ?? "切换本对话实验")}
                >
                  <span className="as-switcher-label">
                    {isAggregatedDiff
                      ? "全部改动"
                      : (activeSummary?.title ?? detail?.experiment.title ?? "选择实验")}
                  </span>
                  <span className="as-switcher-count">{switcherCount}</span>
                  <IconChevronDown />
                </button>
                {switcherOpen && (
                  <div className="as-switcher-menu" role="menu" data-testid="exp-switcher-menu">
                    <ExperimentTreeMenu
                      variant="menu"
                      conversationId={conversationId}
                      experiments={experiments}
                      activeExpId={activeExpId}
                      activeCandId={activeCandId}
                      isAggregatedDiff={isAggregatedDiff}
                      canAggregateDiffs={canAggregateDiffs}
                      activeConvIdFromExp={activeConvIdFromExp}
                      onSelectAllDiffs={handleSelectAllDiffs}
                      onScopeToConversationAllDiffs={(cid) =>
                        void handleScopeToConversationAllDiffs(cid)
                      }
                      onSelectExperiment={(eid) => void handleSelectExperiment(eid)}
                      onSelectCandidate={handleSelectTreeCandidate}
                      onAdoptCandidate={handleAdoptCandidate}
                      onDiscardExperiment={handleDiscardExperiment}
                      onRestoreExperiment={handleRestoreExperiment}
                      onUnpinExperiment={(eid) => void handleUnpin(eid)}
                    />
                  </div>
                )}
              </div>
            )
          )}
          {isWide && (
            <div className="as-wide-brand">
              <IconAssayMark />
              <span className="as-brand-name">Assay</span>
              {isAggregatedDiff ? (
                <span className="as-wide-title">
                  全部改动 ({promotableCount > 0 ? `${promotableCount} 待落码` : experiments.length})
                </span>
              ) : (
                detail && <span className="as-wide-title">{detail.experiment.title}</span>
              )}
            </div>
          )}
        </div>

        <div className="as-topbar-right">
          {showToggleAllOriginal && (
            <button
              type="button"
              className={`as-mode-btn as-orig-all-btn ${allOriginalsCollapsed ? "is-active" : ""}`}
              data-testid="toggle-all-orig"
              aria-pressed={allOriginalsCollapsed}
              onClick={handleToggleAllOriginals}
              title={allOriginalsCollapsed ? "一键展开全部英文原文" : "一键收起全部英文原文"}
            >
              {isWide
                ? allOriginalsCollapsed
                  ? "展开全部原文"
                  : "收起全部原文"
                : allOriginalsCollapsed
                  ? "展开原文"
                  : "收起原文"}
            </button>
          )}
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
              <ExperimentTreeMenu
                variant="sidebar"
                conversationId={conversationId}
                experiments={filteredExperiments}
                activeExpId={activeExpId}
                activeCandId={activeCandId}
                isAggregatedDiff={isAggregatedDiff}
                canAggregateDiffs={canAggregateDiffs && !searchQuery.trim()}
                activeConvIdFromExp={!searchQuery.trim() ? activeConvIdFromExp : null}
                onSelectAllDiffs={handleSelectAllDiffs}
                onScopeToConversationAllDiffs={(cid) =>
                  void handleScopeToConversationAllDiffs(cid)
                }
                onSelectExperiment={(eid) => void handleSelectExperiment(eid)}
                onSelectCandidate={handleSelectTreeCandidate}
                onAdoptCandidate={handleAdoptCandidate}
                onDiscardExperiment={handleDiscardExperiment}
                onRestoreExperiment={handleRestoreExperiment}
              />
            </div>
          </aside>
        )}

        <main
          className={`as-main ${tab === "runs" && detail && detail.runs.length > 0 ? "is-run-detail" : ""}`}
          data-testid="assay-main"
        >
          {loading ? (
            <div className="as-empty">加载中…</div>
          ) : isAggregatedDiff ? (
            <AllDiffsView
              experiments={experiments}
              detailsByExpId={detailsByExpId}
              loadingExpIds={loadingExpIds}
              selectedCandByExp={selectedCandByExp}
              onSelectCandForExp={handleSelectCandForExp}
              secondaryExpanded={secondaryExpanded}
              onToggleSecondaryExpanded={() => setSecondaryExpanded((v) => !v)}
              queuedReviewIds={queuedReviewIds}
              capabilities={capabilities}
              isWide={isWide}
              bilingualWide={bilingualWide}
              translationConfigured={translationConfigured}
              originalCollapse={originalCollapse}
              onToggleHunkOriginal={handleToggleHunkOriginal}
              onToggleBilingualWide={() => setBilingualWide((v) => !v)}
              onRetryTranslation={(eid) => void handleRetryTranslation(eid)}
              onOpenLink={(url) => void transport.openLink(url)}
              onJumpToExperimentRuns={handleJumpToExperimentRuns}
              onJumpToExperimentDiff={handleJumpToExperimentDiff}
              onAdoptCandidate={handleAdoptCandidate}
              onDiscardExperiment={handleDiscardExperiment}
              onRestoreExperiment={handleRestoreExperiment}
              viewedMap={viewedMap}
              onToggleViewed={handleToggleViewed}
              onSetManyViewed={handleSetManyViewed}
              diffLayoutMode={diffLayoutMode}
              onChangeDiffLayoutMode={handleChangeDiffLayoutMode}
              onSubmitComment={handleSubmitCommentFor}
              onDeleteComment={handleDeleteCommentFor}
            />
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
              adoptedCandidateId={
                detail.adoption_status === "discarded" ? null : detail.adopted_candidate_id
              }
              missingVersions={
                conversationId &&
                detail.adoption_status !== "discarded" &&
                !isAdhocReplayDetail(detail)
                  ? computeMissingVersionsForDiffs(
                      detail.diffs,
                      collectConversationVersionNumbers(experiments, {
                        [detail.experiment.id]: detail,
                      }),
                    )
                  : []
              }
              selectionResetNonce={diffSelectionNonce}
              onSelectCandidate={handleSelectCandidate}
              onAdoptCandidate={(cid) => handleAdoptCandidate(detail.experiment.id, cid)}
              reviews={detail.reviews}
              queuedReviewIds={queuedReviewIds}
              capabilities={capabilities}
              isWide={isWide}
              bilingualWide={bilingualWide}
              translationConfigured={translationConfigured}
              originalCollapse={originalCollapse}
              onToggleHunkOriginal={handleToggleHunkOriginal}
              onToggleBilingualWide={() => setBilingualWide((v) => !v)}
              onRetryTranslation={() => void handleRetryTranslation()}
              onOpenLink={(url) => void transport.openLink(url)}
              viewedMap={viewedMap}
              onToggleViewed={handleToggleViewed}
              diffLayoutMode={diffLayoutMode}
              onChangeDiffLayoutMode={handleChangeDiffLayoutMode}
              onSubmitComment={handleSubmitComment}
              onDeleteComment={handleDeleteComment}
            />
          ) : (
            <div className="as-runs-host">
              {(() => {
                const activeExps = experiments.filter((e) => e.adoption_status !== "discarded");
                if (activeExps.length <= 1) return null;
                return (
                  <div
                    className="as-runs-exp-strip"
                    role="tablist"
                    aria-label="切换本对话实验运行记录"
                    data-testid="runs-exp-switcher"
                  >
                    {activeExps.map((exp) => {
                      const isCur = exp.id === detail.experiment.id;
                      return (
                        <button
                          key={exp.id}
                          type="button"
                          role="tab"
                          aria-selected={isCur}
                          className={`as-runs-exp-pill ${isCur ? "is-active" : ""}`}
                          data-testid={`runs-exp-pill-${exp.id}`}
                          onClick={() => {
                            if (!isCur) void handleSelectExperiment(exp.id, "runs");
                          }}
                          title={exp.title}
                        >
                          <span className="as-runs-exp-title">{exp.title}</span>
                          <span className="as-runs-exp-count">{exp.run_count}</span>
                        </button>
                      );
                    })}
                  </div>
                );
              })()}
              <RunsView
                key={detail.experiment.id}
                runs={detail.runs}
                isWide={isWide}
                onLoadRunDetail={(runId) => transport.getRunDetail(runId)}
                onOpenLink={(url) => void transport.openLink(url)}
                onNotify={showToast}
              />
            </div>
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
