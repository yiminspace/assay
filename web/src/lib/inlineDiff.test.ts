import { describe, expect, it } from "vitest";
import {
  computeInlineDiff,
  computeMergedInlineDiff,
  trimMergedDiffContext,
} from "./inlineDiff";

describe("computeInlineDiff (CJK char-level + ASCII word-level)", () => {
  it("highlights exact Chinese phrase changes while preserving shared text", () => {
    const before =
      "对于其他结果，请以确切的 intent 传递观察到的凭据状态。在已确认凭据的情况下，请在目标中说明：在 Android 受保护的当前凭据提示处预期会出现黑屏捕获。当确切的 intent 启动成功，并且确认同一 Settings 任务可供用户继续时，该条目即就绪。请单独报告捕获限制。";
    const after =
      "对于其他结果，请以确切的 intent 传递观察到的凭据状态。请在目标中说明：在 Android 受保护的屏幕锁定凭据界面预期会出现黑屏捕获——既包括已设置凭据时的当前凭据提示，也包括在选择新的锁定方式（如图案、PIN 或密码）之后。当 intent 启动或锁定方式选择成功，并且确认同一 Settings 任务可供用户继续时，该条目即就绪，无需按下返回、重试或请求接管；请单独报告捕获限制。";

    const { beforeSegments, afterSegments } = computeInlineDiff(before, after);

    // Reconstructed text must match original inputs exactly
    expect(beforeSegments.map((s) => s.text).join("")).toBe(before);
    expect(afterSegments.map((s) => s.text).join("")).toBe(after);

    const deleted = beforeSegments
      .filter((s) => s.kind === "delete")
      .map((s) => s.text)
      .join("");
    const inserted = afterSegments
      .filter((s) => s.kind === "insert")
      .map((s) => s.text)
      .join("");

    expect(deleted).toContain("在已确认凭据的情况下，");
    expect(inserted).toContain("屏幕锁定");
    expect(inserted).toContain("界面——既包括已设置凭据时的当前凭据提示");
    expect(inserted).toContain("或锁定方式选择");
    expect(inserted).toContain("无需按下返回、重试或请求接管");

    // Shared prefix & suffix stay equal (unhighlighted)
    expect(beforeSegments[0].kind).toBe("equal");
    expect(beforeSegments[0].text).toContain("对于其他结果，请以确切的 intent");
    expect(afterSegments[afterSegments.length - 1].kind).toBe("equal");
    expect(afterSegments[afterSegments.length - 1].text).toContain("请单独报告捕获限制。");
  });

  it("keeps backtick inline code spans atomic", () => {
    const { beforeSegments, afterSegments } = computeInlineDiff(
      "调用 `open_settings` 打开设置页。",
      "先检查 `isDeviceSecure`，再决定是否调用 `open_settings` 打开设置页。",
    );
    expect(beforeSegments.some((s) => s.kind === "equal" && s.text.includes("`open_settings`"))).toBe(
      true,
    );
    expect(afterSegments.some((s) => s.kind === "insert" && s.text.includes("`isDeviceSecure`"))).toBe(
      true,
    );
  });

  it("handles pure insertion and pure deletion cleanly", () => {
    expect(computeInlineDiff("", "新增中文规则")).toEqual({
      beforeSegments: [],
      afterSegments: [{ kind: "insert", text: "新增中文规则" }],
    });
    expect(computeInlineDiff("删除旧规则", "")).toEqual({
      beforeSegments: [{ kind: "delete", text: "删除旧规则" }],
      afterSegments: [],
    });
  });

  it("merges paired edits into one inline stream and trims long untouched context", () => {
    const prefix =
      "你是一名严格的执行策略守卫。判断拟议的工具调用是否严格处于用户已批准的计划、目标收件人/应用和范围约束之内。仅当该操作明确执行了已批准的步骤且未引入未批准副作用时才返回 allow。";
    const before = `${prefix}在 Android 设置界面中完成已批准的设置更改。`;
    const after = `${prefix}在系统界面中完成已批准的更改。`;

    const merged = computeMergedInlineDiff(before, after);
    expect(merged.some((s) => s.kind === "delete" && s.text.includes("Android 设置"))).toBe(true);
    expect(merged.some((s) => s.kind === "insert" && s.text.includes("系统"))).toBe(true);

    const { segments, trimmed } = trimMergedDiffContext(merged, true);
    expect(trimmed).toBe(true);
    expect(segments[0].text.startsWith("……")).toBe(true);
    expect(segments[0].text.length).toBeLessThan(prefix.length);
  });
});
