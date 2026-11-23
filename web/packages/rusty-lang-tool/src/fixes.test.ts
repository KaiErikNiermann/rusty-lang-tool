import { describe, expect, it } from "vitest";

import { applyEdits, planFixes } from "./fixes.js";
import type { Diagnostic } from "./types.js";

const diag = (start: number, end: number, ...replacements: string[]): Diagnostic => ({
  range: { start, end },
  byteRange: { start, end },
  code: "X",
  message: "",
  source: "Grammar",
  suggestions: replacements.map((replacement) => ({ replacement })),
});

describe("planFixes", () => {
  it("takes each first suggestion in document order and skips diagnostics without one", () => {
    expect(planFixes([diag(6, 8, "b", "c"), diag(0, 3, "a"), diag(4, 5)])).toEqual([
      { start: 0, end: 3, text: "a" },
      { start: 6, end: 8, text: "b" },
    ]);
  });

  it("drops an edit overlapping an earlier one but keeps touching ones", () => {
    expect(planFixes([diag(0, 5, "a"), diag(3, 7, "b"), diag(5, 6, "c")])).toEqual([
      { start: 0, end: 5, text: "a" },
      { start: 5, end: 6, text: "c" },
    ]);
  });
});

describe("applyEdits", () => {
  it("applies edits so earlier offsets stay valid", () => {
    const text = "Your going to recieve it";
    const edits = planFixes([diag(0, 4, "You're"), diag(14, 21, "receive")]);
    expect(applyEdits(text, edits)).toBe("You're going to receive it");
  });
});
