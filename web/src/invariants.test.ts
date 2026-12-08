import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { checkDesignTokens, checkStorageKeys, runAll } from "../scripts/check-invariants.mjs";

const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)));

describe("frontend design token & storage invariants", () => {
  it("rejects literal hex and rgb colors", () => {
    expect(checkDesignTokens(".foo { color: #ff0000; }", "App.css").length).toBeGreaterThan(0);
    expect(checkDesignTokens(".foo { background: rgba(0, 0, 0, 0.2); }", "App.css").length).toBeGreaterThan(0);
  });

  it("allows Voyage design tokens and color-mix", () => {
    expect(
      checkDesignTokens(".foo { color: var(--fg); background: color-mix(in srgb, var(--acc) 12%, transparent); }", "App.css"),
    ).toEqual([]);
  });

  it("rejects unregistered as_* storage keys", () => {
    expect(checkStorageKeys('localStorage.setItem("as_unregistered", "1");', "App.tsx").length).toBe(1);
    expect(checkStorageKeys('localStorage.setItem("as_lang", "zh");', "App.tsx")).toEqual([]);
  });

  it("passes cleanly on all Assay frontend sources", () => {
    expect(runAll(SRC_DIR)).toEqual([]);
  });
});
