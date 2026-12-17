import { describe, expect, it } from "vitest";
import { experimentViewedKey, fileViewedKey } from "./viewedState";

describe("viewedState helpers", () => {
  it("builds stable experiment and file viewed keys", () => {
    expect(experimentViewedKey("exp_1", "cand_2")).toBe("exp:exp_1:cand_2");
    expect(experimentViewedKey("exp_1", null)).toBe("exp:exp_1:latest");
    expect(fileViewedKey("exp_1", "cand_2", "app/prompts/rules.md")).toBe(
      "file:exp_1:cand_2:app/prompts/rules.md",
    );
  });
});
