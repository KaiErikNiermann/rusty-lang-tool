import { describe, expect, it } from "vitest";
import { formatMetric, metric } from "./index.ts";

// Numbers about past runs, as the benchmarks page quotes them; those runs' files never change.
const BEFORE = "2026-11-24-9eaffa9";
const AFTER = "2026-11-24-0673dc2";

describe("metric", () => {
  it("reads a past run's latency, scaling time and match count", () => {
    expect(formatMetric(metric("bench.en.rusty-lang-tool.paragraph.p50", BEFORE), 1)).toBe("18.2");
    expect(formatMetric(metric("scaling.de.rusty-lang-tool.64000.time_ms", AFTER), 2, 1000)).toBe("2.49");
    expect(metric("bench.en.rusty-lang-tool.sentence.matches", AFTER)).toBe(1085);
    expect(metric("bench.commit", AFTER)).toBe("0673dc2");
  });

  it("computes coverage shares from the pinned snapshot", () => {
    const share = metric("coverage.en.reproduced");
    expect(typeof share).toBe("number");
    expect(share).toBeGreaterThan(0);
    expect(share).toBeLessThanOrEqual(100);
  });

  it("fails on a name or run that does not exist", () => {
    expect(() => metric("bench.en.rusty-lang-tool.sentence.p51")).toThrow(/no statistic p51/);
    expect(() => metric("coverage.xx.reproduced")).toThrow(/no language xx/);
    expect(() => metric("bench.date", "1999-01-01-nothing")).toThrow(/no benchmark run/);
    expect(() => metric("latency.en")).toThrow(/expected coverage/);
  });

  it("sums coverage causes by cause and by side", () => {
    const gaps = metric("coverage.fr.gaps");
    const sides = ["not-run", "matcher", "analysis", "overlap"].map((side) => metric(`coverage.fr.gaps.${side}`));
    expect(sides.reduce<number>((n, v) => n + Number(v), 0)).toBe(gaps);
    expect(Number(metric("coverage.fr.gaps.not-run.filter"))).toBeLessThanOrEqual(Number(metric("coverage.fr.gaps.not-run")));
    expect(metric("coverage.en.false_positives")).toBe(
      Number(metric("coverage.en.false_positives.matcher")) + Number(metric("coverage.en.false_positives.analysis")),
    );
  });

  it("rejects a cause the coverage tool does not write", () => {
    expect(() => metric("coverage.en.gaps.speller")).toThrow(/no gaps cause speller/);
    expect(() => metric("coverage.en.gaps.not-run.filte")).toThrow(/no gaps cause/);
  });

  it("refuses causes from a snapshot that did not record them", () => {
    expect(() => metric("coverage.en.gaps", "2026-12-07-aa92f9d")).toThrow(/records no gaps/);
  });
});
