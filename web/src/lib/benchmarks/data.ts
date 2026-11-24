/**
 * Benchmark results for the benchmarks page, read at build time from `bench/results/` (written by
 * `cargo xtask bench-lt`), so the page cannot drift from the files it reports. Each results
 * directory holds `build.json` (what was measured), `machine.json` (where) and `summary.json`.
 */
import * as v from "valibot";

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

export type Row = v.InferOutput<typeof Row>;
export type ScalingRow = v.InferOutput<typeof ScalingRow>;
export type Checker = Row["checker"];
export interface Run {
  readonly id: string;
  readonly build: v.InferOutput<typeof Build>;
  readonly machine: v.InferOutput<typeof Machine>;
  readonly rows: readonly Row[];
  /** Present when the run measured scaling with text size. */
  readonly scaling: readonly ScalingRow[];
}

const files = import.meta.glob<unknown>("../../../../bench/results/*/{build,machine,summary,scaling}.json", {
  eager: true,
  import: "default",
});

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
    };
  })
  .toSorted((a, b) => Date.parse(a.machine.time) - Date.parse(b.machine.time));

/** The run measured before the matcher prefilter (commits 12c5c82 and 2474abb). */
export const BEFORE_PREFILTER = "2026-11-23-1b4410d";

/** The newest run, which the page reports as the current numbers. */
export const latest: Run | undefined = runs.at(-1);

/** The row of `run` for `language` and `checker`, if measured. */
export function row(run: Run | undefined, language: string, checker: Checker): Row | undefined {
  return run?.rows.find((r) => r.language === language && r.checker === checker);
}
