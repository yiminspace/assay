import { describe, expect, it } from "vitest";
import { formatLatency, formatToolCall, parseMarkdownLinks, shortExperimentLabel } from "./format";

describe("format helpers", () => {
  it("parses markdown links cleanly", () => {
    const parts = parseMarkdownLinks(
      "Updated fallback in [policy prompt](https://github.com/org/repo/blob/main/prompt.md#L12) safely.",
    );
    expect(parts).toEqual([
      { kind: "text", text: "Updated fallback in " },
      {
        kind: "link",
        text: "policy prompt",
        href: "https://github.com/org/repo/blob/main/prompt.md#L12",
      },
      { kind: "text", text: " safely." },
    ]);
  });

  it("truncates long titles and formats tool calls", () => {
    expect(shortExperimentLabel("A very long experiment title exceeding twenty four chars", "exp_1"))
      .toHaveLength(24);
    expect(formatLatency(420)).toBe("420ms");
    expect(formatLatency(1850)).toBe("1.9s");
    expect(
      formatToolCall({ name: "check_lock", arguments: { device: "android" } }),
    ).toBe('check_lock({"device":"android"})');
  });
});
