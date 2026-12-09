/**
 * Coverage snapshots, read at build time from `metrics/coverage/<date>-<commit>/<lang>.json`
 * (written by `cargo xtask coverage --lang <code> --record`): the totals of one language's
 * comparison with LanguageTool on its rule examples, and its gaps and false positives by cause.
 */
import * as v from "valibot";

const Totals = v.object({
  /** Examples LanguageTool marks as incorrect. */
  positives: v.number(),
  /** Examples LanguageTool marks as correct. */
  negatives: v.number(),
  /** Positives LanguageTool's own grammar.xml rules flag. */
  lt_grammar: v.number(),
  /** Positives any LanguageTool rule flags. */
  lt_any: v.number(),
  /** Positives we flag. */
  ours: v.number(),
  ours_on_lt: v.number(),
  ours_not_lt: v.number(),
  lt_false_positives: v.number(),
  ours_false_positives: v.number(),
  ours_on_lt_false_positives: v.number(),
});
const RuleCount = v.tuple([v.string(), v.number()]);

/** One cause and the examples it accounts for (xtask/src/coverage.rs, `cause_entries`). */
const CauseEntry = v.object({
  /** A dotted key whose first part is the pipeline side: `analysis.tags`, `not-run.filter`. */
  cause: v.string(),
  /** The coverage tool's own wording. */
  label: v.string(),
  /** The filter class or element a `not-run` cause names. */
  detail: v.nullable(v.string()),
  count: v.number(),
  /** Rule ids with their example counts, largest first (the first ten). */
  rules: v.array(RuleCount),
});
export type CauseEntry = v.InferOutput<typeof CauseEntry>;

const Snapshot = v.object({
  language: v.string(),
  commit: v.string(),
  date: v.string(),
  time: v.string(),
  languagetool: v.string(),
  totals: Totals,
  /** Positives LanguageTool reproduces and we do not; absent in snapshots older than 2026-12-09. */
  gaps: v.optional(v.array(CauseEntry)),
  /** Negatives we flag and LanguageTool does not. */
  false_positives: v.optional(v.array(CauseEntry)),
});
export type Snapshot = v.InferOutput<typeof Snapshot>;

/** The cause keys the coverage tool writes, and their sides (rlt-cli/src/coverage.rs, `Cause`). */
export const GAP_CAUSES = [
  "not-run.compiled",
  "not-run.filter",
  "not-run.unsupported",
  "not-run.no-suggestion",
  "not-run.needs-synthesizer",
  "not-run.uncompilable",
  "matcher.suggestion-case",
  "matcher.suggestion-other",
  "matcher.suggestion-unchanged",
  "matcher.no-match",
  "analysis.tokenization",
  "analysis.tags",
  "analysis.lemmas",
  "overlap",
] as const;
export const FALSE_POSITIVE_CAUSES = ["matcher", "analysis"] as const;

/** Whether `key` names a cause of `known` or a side (a prefix) of one. */
export function knownCause(known: readonly string[], key: string): boolean {
  return known.some((k) => k === key || k.startsWith(`${key}.`));
}

/** Examples under `key`: the cause itself, every cause on that side, or (for "") every cause. */
export function causeCount(list: readonly CauseEntry[], key: string): number {
  return list
    .filter((e) => key === "" || e.cause === key || e.cause.startsWith(`${key}.`))
    .reduce((n, e) => n + e.count, 0);
}

const files = import.meta.glob<unknown>("../../../../metrics/coverage/*/*.json", {
  eager: true,
  import: "default",
});

/** Snapshots by run id, then by language code. */
export const snapshots: ReadonlyMap<string, ReadonlyMap<string, Snapshot>> = (() => {
  const out = new Map<string, Map<string, Snapshot>>();
  for (const [path, raw] of Object.entries(files)) {
    const [run, file] = path.split("/").slice(-2) as [string, string];
    const snapshot = v.parse(Snapshot, raw);
    if (`${snapshot.language}.json` !== file) {
      throw new Error(`${path} holds language ${snapshot.language}`);
    }
    out.set(run, (out.get(run) ?? new Map<string, Snapshot>()).set(snapshot.language, snapshot));
  }
  return out;
})();
