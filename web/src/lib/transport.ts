import {
  App,
  applyHostStyleVariables,
} from "@modelcontextprotocol/ext-apps";
import type {
  AdoptionStatus,
  ExperimentDetail,
  ExperimentSummary,
  HostCapabilities,
  InitialStatePayload,
  RunDetail,
  SaveReviewInput,
  SaveReviewResult,
  SetAdoptionResult,
} from "../types";

export interface AssayTransport {
  readonly capabilities: HostCapabilities;
  connect(callbacks: {
    onPayload: (payload: InitialStatePayload) => void;
    onTheme: (theme: "light" | "dark") => void;
    onCapabilities: (caps: HostCapabilities) => void;
    onServerEvent?: (experimentId: string) => void;
  }): Promise<void>;
  getState(conversationId?: string | null, experimentId?: string | null): Promise<InitialStatePayload>;
  getExperiment(experimentId: string): Promise<ExperimentDetail>;
  getRunDetail(runId: string): Promise<RunDetail>;
  retryTranslation(experimentId: string, force?: boolean): Promise<ExperimentDetail | null>;
  saveReview(input: SaveReviewInput): Promise<SaveReviewResult>;
  deleteReview(reviewId: string): Promise<ExperimentDetail | null>;
  unpinExperiment(conversationId: string, experimentId: string): Promise<ExperimentSummary[]>;
  setAdoption(input: {
    experiment_id: string;
    status?: AdoptionStatus;
    adopted_candidate_id?: string;
    conversation_id?: string | null;
  }): Promise<SetAdoptionResult>;
  sendMessageToChat(text: string): Promise<boolean>;
  updateChatContext(items: string[]): Promise<boolean>;
  openLink(url: string): Promise<void>;
}

class HttpTransport implements AssayTransport {
  readonly capabilities: HostCapabilities = {
    canSendMessage: false,
    canUpdateContext: false,
    canOpenLinks: true,
    isMcpApp: false,
  };

  private eventSource: EventSource | null = null;

  async connect(callbacks: {
    onPayload: (payload: InitialStatePayload) => void;
    onTheme: (theme: "light" | "dark") => void;
    onCapabilities: (caps: HostCapabilities) => void;
    onServerEvent?: (experimentId: string) => void;
  }): Promise<void> {
    callbacks.onCapabilities(this.capabilities);
    const params = new URLSearchParams(window.location.search);
    const convId = params.get("conversation_id");
    const expId = params.get("experiment");
    const tabParam = params.get("tab") === "runs" ? "runs" : "diff";

    const payload = await this.getState(convId, expId);
    payload.tab = tabParam;
    callbacks.onPayload(payload);

    try {
      this.eventSource?.close();
      this.eventSource = new EventSource("/api/events");
      this.eventSource.addEventListener("assay", (ev) => {
        try {
          const parsed = JSON.parse((ev as MessageEvent<string>).data) as {
            experiment_id?: string;
          };
          if (parsed.experiment_id) {
            callbacks.onServerEvent?.(parsed.experiment_id);
          }
        } catch {
          // Ignore malformed SSE event
        }
      });
    } catch {
      // SSE optional in static preview
    }
  }

  async getState(
    conversationId?: string | null,
    experimentId?: string | null,
  ): Promise<InitialStatePayload> {
    const query = new URLSearchParams();
    if (conversationId) query.set("conversation_id", conversationId);
    const listUrl = query.toString() ? `/api/experiments?${query.toString()}` : "/api/experiments";
    const listRes = await fetch(listUrl);
    if (!listRes.ok) throw new Error(`HTTP ${listRes.status}`);
    const listData = (await listRes.json()) as {
      experiments: ExperimentSummary[];
      translation_configured?: boolean;
    };
    const experiments = listData.experiments ?? [];
    const targetId = experimentId || experiments[0]?.id || null;
    const detail = targetId ? await this.getExperiment(targetId).catch(() => null) : null;
    return {
      conversation_id: conversationId ?? null,
      active_experiment_id: targetId,
      experiments,
      detail,
      translation_configured: Boolean(listData.translation_configured),
    };
  }

  async getExperiment(experimentId: string): Promise<ExperimentDetail> {
    const res = await fetch(`/api/experiments/${encodeURIComponent(experimentId)}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as ExperimentDetail;
  }

  async getRunDetail(runId: string): Promise<RunDetail> {
    const res = await fetch(`/api/runs/${encodeURIComponent(runId)}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as RunDetail;
  }

  async retryTranslation(experimentId: string, force = true): Promise<ExperimentDetail | null> {
    const res = await fetch(`/api/experiments/${encodeURIComponent(experimentId)}/translate`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ force }),
    });
    if (!res.ok) {
      let msg = `HTTP ${res.status}`;
      try {
        const body = (await res.json()) as { error?: string };
        if (body.error) msg = body.error;
      } catch {
        // Ignore non-JSON error body
      }
      throw new Error(msg);
    }
    return this.getExperiment(experimentId).catch(() => null);
  }

  async saveReview(input: SaveReviewInput): Promise<SaveReviewResult> {
    const res = await fetch(`/api/experiments/${encodeURIComponent(input.experiment_id)}/reviews`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(input),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = (await res.json()) as SaveReviewResult;
    const detail = await this.getExperiment(input.experiment_id).catch(() => null);
    return { ...data, detail };
  }

  async deleteReview(reviewId: string): Promise<ExperimentDetail | null> {
    const res = await fetch(`/api/reviews/${encodeURIComponent(reviewId)}`, {
      method: "DELETE",
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = (await res.json()) as { detail?: ExperimentDetail | null };
    return data.detail ?? null;
  }

  async unpinExperiment(conversationId: string, experimentId: string): Promise<ExperimentSummary[]> {
    const res = await fetch(
      `/api/conversations/${encodeURIComponent(conversationId)}/unpin/${encodeURIComponent(experimentId)}`,
      { method: "POST" },
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = (await res.json()) as { experiments: ExperimentSummary[] };
    return data.experiments ?? [];
  }

  async setAdoption(input: {
    experiment_id: string;
    status?: AdoptionStatus;
    adopted_candidate_id?: string;
    conversation_id?: string | null;
  }): Promise<SetAdoptionResult> {
    const res = await fetch(
      `/api/experiments/${encodeURIComponent(input.experiment_id)}/adoption`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          ...(input.status ? { status: input.status } : {}),
          ...(input.adopted_candidate_id
            ? { adopted_candidate_id: input.adopted_candidate_id }
            : {}),
          ...(input.conversation_id ? { conversation_id: input.conversation_id } : {}),
        }),
      },
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as SetAdoptionResult;
  }

  async sendMessageToChat(): Promise<boolean> {
    return false;
  }

  async updateChatContext(): Promise<boolean> {
    return false;
  }

  async openLink(url: string): Promise<void> {
    if (!/^https?:\/\//i.test(url)) return;
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

class McpAppTransport implements AssayTransport {
  private app: App;
  private caps: HostCapabilities = {
    canSendMessage: false,
    canUpdateContext: false,
    canOpenLinks: true,
    isMcpApp: true,
  };

  constructor() {
    this.app = new App({ name: "Assay", version: "0.1.0" }, {});
  }

  get capabilities(): HostCapabilities {
    return this.caps;
  }

  async connect(callbacks: {
    onPayload: (payload: InitialStatePayload) => void;
    onTheme: (theme: "light" | "dark") => void;
    onCapabilities: (caps: HostCapabilities) => void;
    onServerEvent?: (experimentId: string) => void;
  }): Promise<void> {
    let receivedInitialToolResult = false;

    const syncTheme = (ctx: ReturnType<App["getHostContext"]>) => {
      if (!ctx) return;
      if (ctx.theme === "light" || ctx.theme === "dark") {
        // Keep Voyage's data-theme="github" intact; only update Voyage's data-mode and colorScheme.
        const rootEl = document.documentElement;
        rootEl.classList.add("vg");
        if (!rootEl.getAttribute("data-theme") || rootEl.getAttribute("data-theme") === "dark" || rootEl.getAttribute("data-theme") === "light") {
          rootEl.setAttribute("data-theme", "github");
        }
        rootEl.setAttribute("data-mode", ctx.theme);
        rootEl.style.colorScheme = ctx.theme;
        callbacks.onTheme(ctx.theme);
      }
      if (ctx.styles?.variables) {
        applyHostStyleVariables(ctx.styles.variables);
      }
    };

    // Register handlers BEFORE connect() so no host notification is missed.
    this.app.ontoolresult = (result) => {
      const sc = result?.structuredContent as unknown as InitialStatePayload | undefined;
      if (sc && Array.isArray(sc.experiments)) {
        receivedInitialToolResult = true;
        callbacks.onPayload(sc);
      }
    };

    this.app.onhostcontextchanged = (ctx) => {
      syncTheme(ctx);
    };

    await this.app.connect();

    const hostCaps = this.app.getHostCapabilities() as Record<string, unknown> | undefined;
    this.caps = {
      canSendMessage: Boolean(hostCaps?.message),
      canUpdateContext: Boolean(hostCaps?.updateModelContext),
      canOpenLinks: Boolean(hostCaps?.openLinks ?? true),
      isMcpApp: true,
    };
    callbacks.onCapabilities(this.caps);
    syncTheme(this.app.getHostContext());

    // Fallback fetch if host mounted the frame without pushing an immediate toolresult
    setTimeout(async () => {
      if (!receivedInitialToolResult) {
        try {
          const payload = await this.getState(null, null);
          if (!receivedInitialToolResult) {
            callbacks.onPayload(payload);
          }
        } catch {
          // Ignore transient startup error
        }
      }
    }, 250);
  }

  async getState(
    conversationId?: string | null,
    experimentId?: string | null,
  ): Promise<InitialStatePayload> {
    const res = await this.app.callServerTool({
      name: "assay_get_state",
      arguments: {
        ...(conversationId ? { conversation_id: conversationId } : {}),
        ...(experimentId ? { experiment_id: experimentId } : {}),
      },
    });
    const sc = res?.structuredContent as unknown as InitialStatePayload | undefined;
    return (
      sc ?? {
        experiments: [],
        detail: null,
      }
    );
  }

  async getExperiment(experimentId: string): Promise<ExperimentDetail> {
    const res = await this.app.callServerTool({
      name: "assay_get_experiment",
      arguments: { experiment_id: experimentId },
    });
    const sc = res?.structuredContent as unknown as { detail?: ExperimentDetail } | undefined;
    if (!sc?.detail) throw new Error("Missing experiment detail");
    return sc.detail;
  }

  async getRunDetail(runId: string): Promise<RunDetail> {
    const res = await this.app.callServerTool({
      name: "assay_get_run",
      arguments: { run_id: runId },
    });
    const sc = res?.structuredContent as unknown as { detail?: RunDetail } | undefined;
    if (!sc?.detail) throw new Error("Missing run detail");
    return sc.detail;
  }

  async retryTranslation(experimentId: string, force = true): Promise<ExperimentDetail | null> {
    const res = await this.app.callServerTool({
      name: "assay_retry_translation",
      arguments: { experiment_id: experimentId, force },
    });
    const sc = res?.structuredContent as unknown as { detail?: ExperimentDetail } | undefined;
    return sc?.detail ?? null;
  }

  async saveReview(input: SaveReviewInput): Promise<SaveReviewResult> {
    const res = await this.app.callServerTool({
      name: "assay_save_review",
      arguments: input as unknown as Record<string, unknown>,
    });
    const sc = res?.structuredContent as unknown as SaveReviewResult | undefined;
    if (!sc?.review) throw new Error("Failed to save review");
    return sc;
  }

  async deleteReview(reviewId: string): Promise<ExperimentDetail | null> {
    const res = await this.app.callServerTool({
      name: "assay_delete_review",
      arguments: { review_id: reviewId },
    });
    const sc = res?.structuredContent as unknown as { detail?: ExperimentDetail | null } | undefined;
    return sc?.detail ?? null;
  }

  async unpinExperiment(conversationId: string, experimentId: string): Promise<ExperimentSummary[]> {
    const res = await this.app.callServerTool({
      name: "assay_unpin_experiment",
      arguments: { conversation_id: conversationId, experiment_id: experimentId },
    });
    const sc = res?.structuredContent as unknown as { experiments?: ExperimentSummary[] } | undefined;
    return sc?.experiments ?? [];
  }

  async setAdoption(input: {
    experiment_id: string;
    status?: AdoptionStatus;
    adopted_candidate_id?: string;
    conversation_id?: string | null;
  }): Promise<SetAdoptionResult> {
    const res = await this.app.callServerTool({
      name: "assay_set_adoption",
      arguments: {
        experiment_id: input.experiment_id,
        ...(input.status ? { status: input.status } : {}),
        ...(input.adopted_candidate_id
          ? { adopted_candidate_id: input.adopted_candidate_id }
          : {}),
        ...(input.conversation_id ? { conversation_id: input.conversation_id } : {}),
      },
    });
    const sc = res?.structuredContent as unknown as SetAdoptionResult | undefined;
    if (!sc) throw new Error("Failed to update adoption");
    return sc;
  }

  async sendMessageToChat(text: string): Promise<boolean> {
    if (!this.caps.canSendMessage) return false;
    await this.app.sendMessage({
      role: "user",
      content: [{ type: "text", text }],
    });
    return true;
  }

  async updateChatContext(items: string[]): Promise<boolean> {
    if (!this.caps.canUpdateContext) return false;
    await this.app.updateModelContext({
      content: items.map((text) => ({ type: "text" as const, text })),
    });
    return true;
  }

  async openLink(url: string): Promise<void> {
    if (!/^https?:\/\//i.test(url)) return;
    try {
      await this.app.openLink({ url });
    } catch {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }
}

export function createTransport(): AssayTransport {
  if (typeof __ASSAY_SURFACE__ !== "undefined" && __ASSAY_SURFACE__ === "mcp") {
    return new McpAppTransport();
  }
  return new HttpTransport();
}
