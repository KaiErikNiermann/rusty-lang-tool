/**
 * Every number the docs pages quote, looked up by name in the committed results instead of written
 * into the text. A page writes `<Metric of="coverage.en.reproduced" />`; the value comes from the
 * run `metrics/docs.json` pins (or the one named by `run`), and an unknown name or run fails the
 * build.
 *
 * Names:
 * - `coverage.date`, `coverage.commit`, `coverage.languagetool`, `coverage.<lang>.<total>`, where
 *   `<total>` is a field of the snapshot's totals (`positives`, `ours`, …), `reproduced` (ours /
 *   positives, in %), `lt_reproduced` (LanguageTool's grammar.xml rules / positives),
 *   `reproduced_on_lt` (ours on LanguageTool's analysis / positives), `false_positive_rate` (ours on
 *   correct examples / correct examples, in %) or `lt_false_positive_rate`;
 * - `coverage.<lang>.gaps` and `coverage.<lang>.false_positives` (examples in all), and
 *   `coverage.<lang>.gaps.<cause>` for one cause or a whole side (`analysis`, `matcher.no-match`; see
 *   `GAP_CAUSES`), likewise for false positives;
 * - `bench.date`, `bench.commit`, `bench.<lang>.<checker>.<field>` (`ready_ms`, `load_ms`,
 *   `peak_rss_mib`), `bench.<lang>.<checker>.<sentence|paragraph>.<stat>` (`p25` … `max` in ms per
 *   text, `matches`, `texts`, `chars`);
 * - `bench.<lang>.rules.<converted|compiled|compiled_without_example|allow_listed>`, and
 *   `bench.compiled_share`: compiled / converted over every language of the run, in %;
 * - `scaling.<lang>.<checker>.<size>.<time_ms|peak_rss_mib|rss_growth_mib>` (median over the
 *   processes).
 */
import { runs, type Row, type Run } from "#lib/benchmarks/data.ts";
import {
  FALSE_POSITIVE_CAUSES,
  GAP_CAUSES,
  causeCount,
  knownCause,
  snapshots,
  type Snapshot,
} from "./coverage.ts";
import { pin } from "./pin.ts";

export type MetricValue = number | string;

function fail(of: string, why: string): never {
  throw new Error(`metric ${of}: ${why}`);
}

/** Whether `value` is one of `options`, narrowing it to their type. */
function oneOf<const T extends string>(options: readonly T[], value: string | undefined): value is T {
  return value !== undefined && (options as readonly string[]).includes(value);
}

const STAMP = ["date", "commit"] as const;
const BREAKDOWNS = { gaps: GAP_CAUSES, false_positives: FALSE_POSITIVE_CAUSES } as const;
const TOTALS = [
  "positives",
  "negatives",
  "lt_grammar",
  "lt_any",
  "ours",
  "ours_on_lt",
  "ours_not_lt",
  "lt_false_positives",
  "ours_false_positives",
  "ours_on_lt_false_positives",
] as const;
const KINDS = ["sentence", "paragraph"] as const;
const LATENCY = ["p25", "p50", "p75", "p90", "p99", "max"] as const;
const KIND_COUNTS = ["matches", "texts", "chars"] as const;
const ROW_FIELDS = ["ready_ms", "load_ms", "peak_rss_mib"] as const;
const SCALING_FIELDS = ["time_ms", "peak_rss_mib", "rss_growth_mib"] as const;
const RULE_FIELDS = ["converted", "compiled", "compiled_without_example", "allow_listed"] as const;

/** Examples under one cause or side of a snapshot's gaps or false positives. */
function breakdown(of: string, s: Snapshot, list: keyof typeof BREAKDOWNS, cause: readonly string[]): number {
  const entries = s[list] ?? fail(of, `snapshot of ${s.language} at ${s.commit} records no ${list}`);
  const key = cause.join(".");
  return key === "" || knownCause(BREAKDOWNS[list], key)
    ? causeCount(entries, key)
    : fail(of, `no ${list} cause ${key}`);
}

function coverage(of: string, path: readonly string[], run: string): MetricValue {
  const byLang = snapshots.get(run) ?? fail(of, `no coverage snapshot ${run} in metrics/coverage/`);
  const [lang, field, ...rest] = path;
  if (lang === "languagetool" || oneOf(STAMP, lang)) {
    const first = [...byLang.values()][0] ?? fail(of, `snapshot ${run} is empty`);
    return first[lang];
  }
  const s: Snapshot = byLang.get(lang ?? "") ?? fail(of, `snapshot ${run} has no language ${lang}`);
  const t = s.totals;
  switch (field) {
    case "reproduced":
      return (100 * t.ours) / t.positives;
    case "lt_reproduced":
      return (100 * t.lt_grammar) / t.positives;
    case "reproduced_on_lt":
      return (100 * t.ours_on_lt) / t.positives;
    case "false_positive_rate":
      return (100 * t.ours_false_positives) / t.negatives;
    case "lt_false_positive_rate":
      return (100 * t.lt_false_positives) / t.negatives;
    case "gaps":
    case "false_positives":
      return breakdown(of, s, field, rest);
    default:
      return oneOf(TOTALS, field) ? t[field] : fail(of, `no total ${field}`);
  }
}

function benchRun(of: string, id: string): Run {
  return runs.find((r) => r.id === id) ?? fail(of, `no benchmark run ${id} in bench/results/`);
}

function bench(of: string, path: readonly string[], id: string): MetricValue {
  const run = benchRun(of, id);
  const [lang, checker, a, b] = path;
  if (oneOf(STAMP, lang)) return run.build[lang];
  if (lang === "compiled_share") {
    const all = [...run.rules.values()];
    if (all.length === 0) return fail(of, `run ${id} wrote no rules.json`);
    const sum = (k: "compiled" | "converted") => all.reduce((n, r) => n + r[k], 0);
    return (100 * sum("compiled")) / sum("converted");
  }
  if (checker === "rules") {
    const rules = run.rules.get(lang ?? "") ?? fail(of, `run ${id} has no rules.json for ${lang}`);
    return oneOf(RULE_FIELDS, a) ? rules[a] : fail(of, `no rule count ${a}`);
  }
  const row: Row =
    run.rows.find((r) => r.language === lang && r.checker === checker) ??
    fail(of, `run ${id} did not measure ${checker} on ${lang}`);
  if (b === undefined && oneOf(ROW_FIELDS, a)) return row[a];
  if (!oneOf(KINDS, a)) return fail(of, `expected sentence, paragraph or a row field, got ${a}`);
  const kind = row.kinds[a];
  if (oneOf(LATENCY, b)) return kind.latency_ms[b];
  return oneOf(KIND_COUNTS, b) ? kind[b] : fail(of, `no statistic ${b}`);
}

function scaling(of: string, path: readonly string[], id: string): MetricValue {
  const run = benchRun(of, id);
  const [lang, checker, size, field] = path;
  const point =
    run.scaling.find((s) => s.language === lang && s.checker === checker && String(s.size) === size) ??
    fail(of, `run ${id} has no scaling point for ${checker} on ${lang} at ${size} characters`);
  return oneOf(SCALING_FIELDS, field) ? point[field].median : fail(of, `no scaling field ${field}`);
}

/** The value named `of`, from `run` or else the pinned run of its kind. */
export function metric(of: string, run?: string): MetricValue {
  const [source, ...path] = of.split(".");
  switch (source) {
    case "coverage":
      return coverage(of, path, run ?? pin.coverage);
    case "bench":
      return bench(of, path, run ?? pin.bench);
    case "scaling":
      return scaling(of, path, run ?? pin.bench);
    default:
      return fail(of, "expected coverage.*, bench.* or scaling.*");
  }
}

/** `value` divided by `scale` with `digits` decimals; strings pass through. */
export function formatMetric(value: MetricValue, digits = 0, scale = 1): string {
  return typeof value === "string" ? value : (value / scale).toFixed(digits);
}
