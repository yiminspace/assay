import { describe, expect, it } from "vitest";
import type { DiffHunk } from "../types";
import { groupHunksByFile } from "./fileGroups";

function makeHunk(
  id: string,
  index: number,
  opts: Partial<DiffHunk> = {},
): DiffHunk {
  return {
    hunk_id: id,
    content_hash: `hash_${id}`,
    index,
    before_start: 10,
    before_count: 1,
    after_start: 10,
    after_count: 2,
    collapsed_before_lines: 0,
    before: "old",
    after: "new1\nnew2",
    before_segments: [],
    after_segments: [],
    translation_status: "ready",
    before_zh: "旧",
    after_zh: "新",
    ...opts,
  };
}

describe("groupHunksByFile", () => {
  it("groups hunks across multiple files in first-seen order with per-file stats", () => {
    const hunks = [
      makeHunk("hunk_1", 0, {
        file_path: "prompts/core.md",
        file_url: "https://github.com/acme/demo/pull/7/changes#diff-aaa",
        before_count: 1,
        after_count: 2,
      }),
      makeHunk("hunk_2", 1, {
        file_path: "prompts/app.md",
        file_url: "https://github.com/acme/demo/pull/7/changes#diff-bbb",
        before_count: 3,
        after_count: 1,
      }),
      makeHunk("hunk_3", 2, {
        file_path: "prompts/core.md",
        before_count: 2,
        after_count: 4,
      }),
      makeHunk("hunk_4", 3, {
        before_start: 0,
        after_start: 0,
        file_path: "toolsets/launch.py",
        file_url: "https://github.com/acme/demo/pull/7/changes#diff-ccc",
        before_count: 5,
        after_count: 2,
      }),
    ];

    const res = groupHunksByFile(hunks, "prompts/core.md");
    expect(res.grouped).toBe(true);
    expect(res.groups.map((g) => g.filePath)).toEqual([
      "prompts/core.md",
      "prompts/app.md",
      "toolsets/launch.py",
    ]);
    expect(res.groups[0].items.map((i) => i.globalIndex)).toEqual([0, 2]);
    expect(res.groups[0].addedLines).toBe(6);
    expect(res.groups[0].removedLines).toBe(3);
    expect(res.groups[0].fileUrl).toBe("https://github.com/acme/demo/pull/7/changes#diff-aaa");
    expect(res.groups[2].fileUrl).toBe("https://github.com/acme/demo/pull/7/changes#diff-ccc");
  });

  it("stays flat when all hunks belong to the single candidate target_file", () => {
    const hunks = [
      makeHunk("hunk_1", 0, { file_path: "prompts/agent.md" }),
      makeHunk("hunk_2", 1, { file_path: "prompts/agent.md" }),
    ];
    const res = groupHunksByFile(
      hunks,
      "prompts/agent.md",
      "https://github.com/acme/demo/pull/7/changes#diff-aaa",
    );
    expect(res.grouped).toBe(false);
    expect(res.groups).toHaveLength(1);
    expect(res.groups[0].fileUrl).toBe("https://github.com/acme/demo/pull/7/changes#diff-aaa");
  });

  it("normalizes ./ prefixes, redundant slashes, and Windows separators identically to Rust backend", () => {
    const hunks = [
      makeHunk("hunk_1", 0, { file_path: "prompts/agent.md" }),
      makeHunk("hunk_2", 1, { file_path: ".\\prompts\\./agent.md" }),
    ];
    const res = groupHunksByFile(
      hunks,
      "/./prompts//agent.md/",
      "https://github.com/acme/demo/pull/7/changes#diff-aaa",
    );
    expect(res.grouped).toBe(false);
    expect(res.groups).toHaveLength(1);
    expect(res.groups[0].filePath).toBe("prompts/agent.md");
    expect(res.groups[0].fileUrl).toBe("https://github.com/acme/demo/pull/7/changes#diff-aaa");
  });
});
