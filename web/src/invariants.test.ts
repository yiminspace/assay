import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  checkCssCustomProperties,
  checkDesignTokens,
  checkStorageKeys,
  collectDeclaredCssVars,
  runAll,
} from "../scripts/check-invariants.mjs";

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

  it("rejects undefined CSS custom properties without fallback", () => {
    const declared = new Set(["--fg", "--acc"]);
    expect(checkCssCustomProperties(".foo { color: var(--missing-token); }", "App.css", declared).length).toBe(1);
    expect(checkCssCustomProperties(".foo {\n  color: var(\n    --missing-token\n  );\n}", "App.css", declared).length).toBe(1);
    expect(checkCssCustomProperties(`<div style={{ color: "var(--missing-inline)" }} />`, "App.tsx", declared).length).toBe(1);
    expect(checkCssCustomProperties(".foo { color: var(--missing-a, var(--missing-b)); }", "App.css", declared).length).toBe(1);
    expect(checkCssCustomProperties(".foo { color: var(--missing-token, var(--fg)); }", "App.css", declared)).toEqual([]);
    expect(checkCssCustomProperties(".foo { color: var(--fg); }", "App.css", declared)).toEqual([]);
  });

  it("collects Voyage and declared CSS vars without treating TS array literals as declarations", () => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "assay-invariants-"));
    const tmpSrc = path.join(tmpRoot, "src");
    fs.mkdirSync(tmpSrc, { recursive: true });
    try {
      fs.writeFileSync(
        path.join(tmpSrc, "theme.ts"),
        `const list = ["--not-declared", "--fg"];\nexport const s = { "--local-obj": "1px" };\nel.style.setProperty("--local-set", "2px");\n`,
      );
      fs.writeFileSync(
        path.join(tmpSrc, "bad.css"),
        `.a { color: var(--not-declared); margin: var(--local-obj); padding: var(--local-set); }\n`,
      );
      const { declared, voyageLoaded } = collectDeclaredCssVars(tmpSrc);
      expect(voyageLoaded).toBe(true);
      expect(declared.has("--fg")).toBe(true);
      expect(declared.has("--local-obj")).toBe(true);
      expect(declared.has("--local-set")).toBe(true);
      expect(declared.has("--not-declared")).toBe(false);
      const errors = runAll(tmpSrc);
      expect(errors.some((e) => e.includes("--not-declared"))).toBe(true);
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  it("rejects unregistered as_* storage keys", () => {
    expect(checkStorageKeys('localStorage.setItem("as_unregistered", "1");', "App.tsx").length).toBe(1);
    expect(checkStorageKeys('localStorage.setItem("as_lang", "zh");', "App.tsx")).toEqual([]);
  });

  it("passes cleanly on all Assay frontend sources", () => {
    expect(runAll(SRC_DIR)).toEqual([]);
  });
});
