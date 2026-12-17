const VIEWED_STORAGE_KEY = "as_viewed_files";

export type ViewedMap = Record<string, boolean>;

export function loadViewedMap(): ViewedMap {
  if (typeof window === "undefined") return {};
  try {
    const raw = window.localStorage.getItem(VIEWED_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: ViewedMap = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (v === true) out[k] = true;
    }
    return out;
  } catch {
    return {};
  }
}

export function saveViewedMap(map: ViewedMap): void {
  if (typeof window === "undefined") return;
  try {
    const compacted: ViewedMap = {};
    for (const [k, v] of Object.entries(map)) {
      if (v) compacted[k] = true;
    }
    window.localStorage.setItem(VIEWED_STORAGE_KEY, JSON.stringify(compacted));
  } catch {
    // Ignore storage quota or sandbox restrictions
  }
}

export function experimentViewedKey(experimentId: string, candidateId: string | null): string {
  return `exp:${experimentId}:${candidateId ?? "latest"}`;
}

export function fileViewedKey(
  experimentId: string,
  candidateId: string,
  fileKey: string,
): string {
  return `file:${experimentId}:${candidateId}:${fileKey}`;
}
