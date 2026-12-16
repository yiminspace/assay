import { describe, expect, it } from "vitest";
import { resolveComposerKeyAction } from "./composerKeys";

describe("resolveComposerKeyAction", () => {
  it("submits on plain Enter", () => {
    expect(
      resolveComposerKeyAction({
        key: "Enter",
        shiftKey: false,
        altKey: false,
        isComposing: false,
        keyCode: 13,
      }),
    ).toBe("submit");
  });

  it("inserts newline (no action) on Shift+Enter", () => {
    expect(
      resolveComposerKeyAction({
        key: "Enter",
        shiftKey: true,
        altKey: false,
        isComposing: false,
        keyCode: 13,
      }),
    ).toBeNull();
  });

  it("ignores Alt+Enter", () => {
    expect(
      resolveComposerKeyAction({
        key: "Enter",
        shiftKey: false,
        altKey: true,
        isComposing: false,
        keyCode: 13,
      }),
    ).toBeNull();
  });

  it("does not submit while IME composition is active", () => {
    expect(
      resolveComposerKeyAction({
        key: "Enter",
        shiftKey: false,
        altKey: false,
        isComposing: true,
        keyCode: 13,
      }),
    ).toBeNull();
    expect(
      resolveComposerKeyAction({
        key: "Enter",
        shiftKey: false,
        altKey: false,
        isComposing: false,
        keyCode: 229,
      }),
    ).toBeNull();
    expect(
      resolveComposerKeyAction({
        key: "Process",
        shiftKey: false,
        altKey: false,
        isComposing: false,
        keyCode: 229,
      }),
    ).toBeNull();
  });

  it("cancels on Escape when not composing, ignores Escape during IME", () => {
    expect(
      resolveComposerKeyAction({
        key: "Escape",
        shiftKey: false,
        altKey: false,
        isComposing: false,
        keyCode: 27,
      }),
    ).toBe("cancel");
    expect(
      resolveComposerKeyAction({
        key: "Escape",
        shiftKey: false,
        altKey: false,
        isComposing: true,
        keyCode: 27,
      }),
    ).toBeNull();
  });
});
