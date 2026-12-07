/**
 * Coverage snapshots, read at build time from `metrics/coverage/<date>-<commit>/<lang>.json`
 * (written by `cargo xtask coverage --lang <code> --record`): the totals of one language's
 * comparison with LanguageTool on its rule examples.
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
const Snapshot = v.object({
  language: v.string(),
  commit: v.string(),
  date: v.string(),
  time: v.string(),
  languagetool: v.string(),
  totals: Totals,
});
export type Snapshot = v.InferOutput<typeof Snapshot>;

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
