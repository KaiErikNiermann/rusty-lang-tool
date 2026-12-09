import { describe, expect, it } from "vitest";
import { causeRows, coverageRun } from "./data.ts";

describe("causeRows", () => {
  it("merges the per-class entries of one cause and sums their rules", () => {
    const rows = causeRows([
      { cause: "not-run.filter", label: "rule not run: filter A", detail: "A", count: 3, rules: [["R1", 2], ["R2", 1]] },
      { cause: "analysis.tags", label: "analysis: tags differ", detail: null, count: 4, rules: [["R3", 4]] },
      { cause: "not-run.filter", label: "rule not run: filter B", detail: "B", count: 2, rules: [["R2", 2]] },
    ]);
    expect(rows.map((r) => [r.cause, r.count])).toEqual([
      ["not-run.filter", 5],
      ["analysis.tags", 4],
    ]);
    expect(rows[0]?.details).toEqual(["A", "B"]);
    expect(rows[0]?.rules).toEqual([
      ["R2", 3],
      ["R1", 2],
    ]);
    expect(rows[0]?.side).toBe("not-run");
  });
});

describe("coverageRun", () => {
  it("lists English and German first", () => {
    expect(coverageRun().slice(0, 2).map((s) => s.language)).toEqual(["en", "de"]);
  });
});
