/**
 * Benchmark results for the benchmarks page, read at build time from `bench/results/` (written by
 * `cargo xtask bench-lt`), so the page cannot drift from the files it reports. Each results
 * directory holds `build.json` (what was measured), `machine.json` (where) and `summary.json`.
 */
import * as v from "valibot";
import { pin } from "#lib/metrics/pin.ts";

const Latency = v.object({
  p25: v.number(),
  p50: v.number(),
  p75: v.number(), p90: v.number(),
  p99: v.number(),
  max: v.number(),
});
/** Median and range over repeats, passes or samples (`summary.rs` `spread`). */
const Spread = v.object({ median: v.number(), min: v.number(), max: v.number() });
const Range = v.tuple([v.number(), v.number()]);
const NullableNumber = v.nullable(v.number());

const Kind = v.object({
  texts: v.number(),
  chars: v.number(),
  matches: v.number(),
  latency_ms: Latency,
  chars_per_s: Spread,
  // Absent in runs from before the cold pass was recorded.
  cold_ms_per_text: v.optional(v.nullable(Spread)),
  warm_ms_per_text: v.optional(v.nullable(Spread)),
});
const Row = v.object({
  language: v.string(),
  checker: v.picklist(["rusty-lang-tool", "languagetool", "languagetool-restricted", "harper"]),
  repeats: v.optional(v.number()),
  ready_ms: v.number(),
  ready_ms_range: v.optional(Range),
  load_ms: v.number(),
  first_check_ms: v.union([v.number(), Spread]),
  peak_rss_mib: v.number(),
  peak_rss_mib_range: v.optional(Range),
  ready_rss_mib: v.optional(v.nullable(Spread)),
  heap_used_after_gc_mib: v.optional(NullableNumber),
  kinds: v.object({ sentence: Kind, paragraph: Kind }),
});
const Build = v.object({
  date: v.string(),
  commit: v.string(),
  rustc: v.string(),
  languagetool: v.string(),
});
const Machine = v.object({
  cpu: v.string(),
  logical_cpus: v.number(),
  memory_gib: v.number(),
  kernel: v.string(),
  java: v.string(),
  /** When the run started, ISO 8601 with offset; orders runs measured on the same day. */
  time: v.pipe(v.string(), v.isoTimestamp()),
});

/** One point of the text-size scaling run (`scaling.rs`). */
const ScalingRow = v.object({
  language: v.string(),
  checker: v.picklist(["rusty-lang-tool", "languagetool", "languagetool-restricted", "harper"]),
  size: v.number(),
  repeats: v.number(),
  time_ms: Spread,
  peak_rss_mib: Spread,
  rss_growth_mib: Spread,
});

/** How many of LanguageTool's pattern rules we converted and compiled (`rules.json`, per language). */
const Rules = v.object({
  converted: v.number(),
  compiled: v.number(),
  compiled_without_example: v.number(),
  allow_listed: v.number(),
});

export type Row = v.InferOutput<typeof Row>;
export type Rules = v.InferOutput<typeof Rules>;
export type ScalingRow = v.InferOutput<typeof ScalingRow>;
export type Checker = Row["checker"];
export interface Run {
  readonly id: string;
  readonly build: v.InferOutput<typeof Build>;
  readonly machine: v.InferOutput<typeof Machine>;
  readonly rows: readonly Row[];
  /** Present when the run measured scaling with text size. */
  readonly scaling: readonly ScalingRow[];
  /** Rule counts by language, for runs that wrote `rules.json`. */
  readonly rules: ReadonlyMap<string, Rules>;
}

const files = import.meta.glob<unknown>("../../../../bench/results/*/{build,machine,summary,scaling}.json", {
  eager: true,
  import: "default",
});
const ruleFiles = import.meta.glob<unknown>("../../../../bench/results/*/*/rules.json", {
  eager: true,
  import: "default",
});

/** The `rules.json` of each language under `dir`. */
function rulesOf(dir: string): ReadonlyMap<string, Rules> {
  return new Map(
    Object.entries(ruleFiles)
      .filter(([path]) => path.startsWith(`${dir}/`))
      .map(([path, raw]) => [path.slice(dir.length + 1, -"/rules.json".length), v.parse(Rules, raw)]),
  );
}

/** Every results directory that has all three files, oldest first by start time. */
export const runs: readonly Run[] = Object.keys(files)
  .filter((path) => path.endsWith("/summary.json"))
  .map((summary) => {
    const dir = summary.slice(0, -"/summary.json".length);
    return {
      id: dir.slice(dir.lastIndexOf("/") + 1),
      build: v.parse(Build, files[`${dir}/build.json`]),
      machine: v.parse(Machine, files[`${dir}/machine.json`]),
      rows: v.parse(v.array(Row), files[summary]),
      scaling: v.parse(v.array(ScalingRow), files[`${dir}/scaling.json`] ?? []),
      rules: rulesOf(dir),
    };
  })
  .toSorted((a, b) => Date.parse(a.machine.time) - Date.parse(b.machine.time));

/** The run measured before the matcher prefilter (commits 12c5c82 and 2474abb). */
export const BEFORE_PREFILTER = "2026-11-23-1b4410d";

/** The run `metrics/docs.json` pins, which the page reports as the current numbers. */
export const current: Run =
  runs.find((r) => r.id === pin.bench) ?? fail(`metrics/docs.json pins bench run ${pin.bench}, not in bench/results/`);

/** The scaling run the page reports: the pinned run's, or the newest one before it. */
export const scalingRun: Run | undefined = runs
  .slice(0, runs.indexOf(current) + 1)
  .findLast((r) => r.scaling.length > 0);

function fail(why: string): never {
  throw new Error(why);
}

/** The row of `run` for `language` and `checker`, if measured. */
export function row(run: Run | undefined, language: string, checker: Checker): Row | undefined {
  return run?.rows.find((r) => r.language === language && r.checker === checker);
}
