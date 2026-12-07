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
});
