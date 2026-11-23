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
const Kind = v.object({
  texts: v.number(),
  chars: v.number(),
  matches: v.number(),
  latency_ms: Latency,
  chars_per_s: v.object({ median: v.number(), min: v.number(), max: v.number() }),
});
const Row = v.object({
  language: v.string(),
  checker: v.picklist(["rusty-lang-tool", "languagetool", "languagetool-restricted"]),
  ready_ms: v.number(),
  load_ms: v.number(),
  first_check_ms: v.number(),
  peak_rss_mib: v.number(),
  heap_used_after_gc_mib: v.nullable(v.number()),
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
});

export type Row = v.InferOutput<typeof Row>;
export type Checker = Row["checker"];
export interface Run {
  readonly id: string;
  readonly build: v.InferOutput<typeof Build>;
  readonly machine: v.InferOutput<typeof Machine>;
  readonly rows: readonly Row[];
}

const files = import.meta.glob<unknown>("../../../../bench/results/*/{build,machine,summary}.json", {
  eager: true,
  import: "default",
});

/** Every results directory that has all three files, oldest first (ids start with the date). */
export const runs: readonly Run[] = Object.keys(files)
  .filter((path) => path.endsWith("/summary.json"))
  .map((summary) => {
    const dir = summary.slice(0, -"/summary.json".length);
    return {
      id: dir.slice(dir.lastIndexOf("/") + 1),
      build: v.parse(Build, files[`${dir}/build.json`]),
      machine: v.parse(Machine, files[`${dir}/machine.json`]),
      rows: v.parse(v.array(Row), files[summary]),
    };
  })
  .toSorted((a, b) => a.id.localeCompare(b.id));

/** The run measured before the matcher prefilter (commits 12c5c82 and 2474abb). */
export const BEFORE_PREFILTER = "2026-11-23-1b4410d";

/** The newest run, which the page reports as the current numbers. */
export const latest: Run | undefined = runs.at(-1);

/** The row of `run` for `language` and `checker`, if measured. */
export function row(run: Run | undefined, language: string, checker: Checker): Row | undefined {
  return run?.rows.find((r) => r.language === language && r.checker === checker);
}
