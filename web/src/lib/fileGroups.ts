import type { DiffHunk } from "../types";

export interface FileHunkEntry {
  hunk: DiffHunk;
  globalIndex: number;
}

export interface FileHunkGroup {
  key: string;
  filePath: string | null;
  fileUrl: string | null;
  addedLines: number;
  removedLines: number;
  items: FileHunkEntry[];
}

export interface FileGroupingResult {
  /** True when hunks should render inside GitHub-style per-file headers. */
  grouped: boolean;
  groups: FileHunkGroup[];
}

function normalizePath(path?: string | null): string | null {
  const normalized = path
    ?.trim()
    .replace(/\\/g, "/")
    .split("/")
    .filter((seg) => seg.length > 0 && seg !== ".")
    .join("/");
  return normalized ? normalized : null;
}

export function groupHunksByFile(
  hunks: DiffHunk[],
  targetFile?: string | null,
  targetFileUrl?: string | null,
): FileGroupingResult {
  const fallbackFile = normalizePath(targetFile);
  const byKey = new Map<string, FileHunkGroup>();
  const order: FileHunkGroup[] = [];

  hunks.forEach((hunk, globalIndex) => {
    const path = normalizePath(hunk.file_path) ?? fallbackFile;
    const key = path ?? "__unassigned__";
    let group = byKey.get(key);
    if (!group) {
      const defaultUrl = path && path === fallbackFile ? (targetFileUrl ?? null) : null;
      group = {
        key,
        filePath: path,
        fileUrl: hunk.file_url ?? defaultUrl,
        addedLines: 0,
        removedLines: 0,
        items: [],
      };
      byKey.set(key, group);
      order.push(group);
    } else if (!group.fileUrl && hunk.file_url) {
      group.fileUrl = hunk.file_url;
    }

    group.addedLines += hunk.after_count;
    group.removedLines += hunk.before_count;
    group.items.push({ hunk, globalIndex });
  });

  const namedGroups = order.filter((g) => g.filePath !== null);
  const grouped =
    order.length > 1 ||
    (namedGroups.length === 1 && namedGroups[0].filePath !== fallbackFile);

  return { grouped, groups: order };
}
