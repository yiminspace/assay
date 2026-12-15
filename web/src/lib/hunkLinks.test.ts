import { describe, expect, it } from "vitest";
import { extractMarkdownLinks, resolveHunkLinks } from "./hunkLinks";

describe("resolveHunkLinks", () => {
  it("prefers per-hunk note links over candidate rationale links and avoids repeating section label", () => {
    const rationaleLinks = extractMarkdownLinks(
      "Context reference [plan_toolset.py](https://github.com/example/repo/blob/abc/app/toolsets/plan_toolset.py#L1524-L1538).",
    );

    const promptHunkLinks = resolveHunkLinks(
      {
        before_start: 40,
        before_count: 1,
        after_start: 40,
        section_label: "Session Files",
        note: "Pass bound files directly; see [Session Files](https://github.com/example/repo/blob/abc/app/prompts/agent.md#L28-L37).",
      },
      rationaleLinks,
      1,
      "app/prompts/agent.md",
    );
    expect(promptHunkLinks).toEqual([
      {
        text: "agent.md",
        href: "https://github.com/example/repo/blob/abc/app/prompts/agent.md#L28-L37",
        lineStart: 28,
        lineEnd: 37,
      },
    ]);

    const toolHunkLinks = resolveHunkLinks(
      {
        before_start: 0,
        before_count: 1,
        after_start: 0,
        section_label: "工具 · make_plan.description · L3",
        note: "Update skill doc [app_actions.yaml](https://github.com/example/repo/blob/abc/config/skills/app_actions.yaml#L4-L7) and [run_task](https://github.com/example/repo/blob/abc/app/toolsets/runner.py#L69-L76).",
      },
      rationaleLinks,
      1,
      "app/prompts/agent.md",
    );
    expect(toolHunkLinks.map((l) => l.text)).toEqual(["app_actions.yaml", "run_task"]);
    expect(toolHunkLinks.map((l) => l.href)).toEqual([
      "https://github.com/example/repo/blob/abc/config/skills/app_actions.yaml#L4-L7",
      "https://github.com/example/repo/blob/abc/app/toolsets/runner.py#L69-L76",
    ]);
  });

  it("does not attach unrelated toolset python links from rationale to a single prompt hunk", () => {
    const rationaleLinks = extractMarkdownLinks(
      "Context reference [plan_toolset.py](https://github.com/example/repo/blob/abc/app/toolsets/plan_toolset.py#L1524-L1538).",
    );

    const promptHunkLinks = resolveHunkLinks(
      {
        before_start: 40,
        before_count: 1,
        after_start: 40,
        section_label: "Session Files",
        note: null,
      },
      rationaleLinks,
      1,
      "app/prompts/agent.md",
    );
    expect(promptHunkLinks).toEqual([]);
  });

  it("still matches rationale prompt links and line anchors when hunk note has no links", () => {
    const rationaleLinks = extractMarkdownLinks(
      "Updated [agent.md](https://github.com/example/repo/blob/abc/app/prompts/agent.md#L41) and [make_plan.py](https://github.com/example/repo/blob/abc/app/toolsets/make_plan.py#L12).",
    );

    const promptHunkLinks = resolveHunkLinks(
      {
        before_start: 40,
        before_count: 2,
        after_start: 40,
        section_label: "Routing",
        note: "Clarified rule without inline URL.",
      },
      rationaleLinks,
      2,
      "app/prompts/agent.md",
    );
    expect(promptHunkLinks.map((l) => l.text)).toEqual(["agent.md"]);

    const toolHunkLinks = resolveHunkLinks(
      {
        before_start: 0,
        before_count: 1,
        after_start: 0,
        section_label: "工具 · make_plan.description · L3",
        note: null,
      },
      rationaleLinks,
      2,
      "app/prompts/agent.md",
    );
    expect(toolHunkLinks.map((l) => l.text)).toEqual(["make_plan.py"]);
  });

  it("deduplicates repeated links in hunk note", () => {
    const links = resolveHunkLinks(
      {
        before_start: 10,
        before_count: 1,
        after_start: 10,
        section_label: "Intro",
        note: "See [agent.md](https://example.com/agent.md#L10) and again [agent.md](https://example.com/agent.md#L10).",
      },
      [],
      1,
    );
    expect(links).toHaveLength(1);
  });

  it("distinguishes same-basename files in different directories and tolerates trailing slashes", () => {
    const rationaleLinks = extractMarkdownLinks(
      "Compare [email SKILL.md](https://github.com/example/repo/blob/abc/skills/email/SKILL.md#L10) and [calendar SKILL.md](https://github.com/example/repo/blob/abc/skills/calendar/SKILL.md/#L10).",
    );

    const matched = resolveHunkLinks(
      {
        before_start: 10,
        before_count: 1,
        after_start: 10,
        section_label: "Calendar",
        note: null,
      },
      rationaleLinks,
      1,
      "skills/calendar/SKILL.md",
    );
    expect(matched.map((l) => l.text)).toEqual(["calendar SKILL.md"]);
  });

  it("parses GitHub column-qualified line anchors and uses after_start when before_start is 0", () => {
    const rationaleLinks = extractMarkdownLinks(
      "See [intro](https://github.com/example/repo/blob/abc/app/prompts/agent.md#L1-L2) and [new rule](https://github.com/example/repo/blob/abc/app/prompts/agent.md#L28C5-L37C12).",
    );
    expect(rationaleLinks[1]?.lineStart).toBe(28);
    expect(rationaleLinks[1]?.lineEnd).toBe(37);

    const matched = resolveHunkLinks(
      {
        before_start: 0,
        before_count: 0,
        after_start: 35,
        section_label: "New Section",
        note: null,
      },
      rationaleLinks,
      2,
      "app/prompts/agent.md",
    );
    expect(matched.map((l) => l.text)).toEqual(["new rule"]);
  });

  it("prepends explicit hunk file_url link and deduplicates against note links", () => {
    const prFileUrl =
      "https://github.com/example/repo/pull/42/changes#diff-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const links = resolveHunkLinks(
      {
        before_start: 12,
        before_count: 2,
        after_start: 12,
        section_label: "Media Handoff",
        note: "See [doc](https://github.com/example/repo/blob/main/app/prompts/agent.md#L12).",
        file_path: "app/prompts/agent.md",
        file_url: prFileUrl,
      },
      [],
      1,
      "app/prompts/agent.md",
    );
    expect(links.map((l) => l.href)).toEqual([
      prFileUrl,
      "https://github.com/example/repo/blob/main/app/prompts/agent.md#L12",
    ]);
    expect(links[0]?.text).toBe("agent.md");
  });
});
