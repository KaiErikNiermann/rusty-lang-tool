/**
 * The pinned coverage snapshot shaped for the coverage and known-gaps pages: languages in a fixed
 * order, and each cause list merged by key (a `not-run.filter` row per filter class becomes one row
 * naming the classes).
 */
import { snapshots, type CauseEntry, type Snapshot } from "#lib/metrics/coverage.ts";
import { pin } from "#lib/metrics/pin.ts";

/** Display order and names; a language not listed here still shows, by its code, after these. */
const NAMES: Readonly<Record<string, string>> = {
  en: "English",
  de: "German",
  fr: "French",
  es: "Spanish",
  ru: "Russian",
  it: "Italian",
  ar: "Arabic",
};

export function languageName(code: string): string {
  return NAMES[code] ?? code;
}

/** The snapshot `run` (default: the pinned one), language by language in display order. */
export function coverageRun(run: string = pin.coverage): Snapshot[] {
  const byLang = snapshots.get(run);
  if (byLang === undefined) throw new Error(`no coverage snapshot ${run} in metrics/coverage/`);
  const order = Object.keys(NAMES);
  const rank = (code: string) => (order.includes(code) ? order.indexOf(code) : order.length);
  return [...byLang.values()].toSorted((a, b) => rank(a.language) - rank(b.language));
}

/** One snapshot of `run` (default: the pinned one). */
export function coverageOf(lang: string, run: string = pin.coverage): Snapshot {
  const s = coverageRun(run).find((x) => x.language === lang);
  if (s === undefined) throw new Error(`coverage snapshot ${run} has no language ${lang}`);
  return s;
}

/** How the pages name each cause; the tool's own label is used for a key missing here. */
const CAUSE_LABELS: Readonly<Record<string, string>> = {
  "not-run.filter": "the rule's filter is not ported",
  "not-run.unsupported": "the rule uses a construct the converter does not lower",
  "not-run.no-suggestion": "no suggestion survives lowering",
  "not-run.needs-synthesizer": "every suggestion needs inflected forms, and no synthesizer is loaded",
  "not-run.uncompilable": "a regular expression the matcher cannot compile",
  "matcher.suggestion-case": "right place, suggestion in another letter case",
  "matcher.suggestion-other": "right place, another suggestion",
  "matcher.suggestion-unchanged": "right place, but it suggests the text unchanged",
  "matcher.no-match": "no match, even on LanguageTool's analysis",
  "analysis.tokenization": "our words are split differently",
  "analysis.tags": "same words, different tags",
  "analysis.lemmas": "same words and tags, different lemmas",
  overlap: "matched, then dropped for an overlapping match",
  // False positives.
  matcher: "also fires on LanguageTool's analysis",
  analysis: "fires only on our analysis",
};

/** How the pages name each side. */
export const SIDES: Readonly<Record<string, string>> = {
  "not-run": "rule not run",
  matcher: "matcher",
  analysis: "analysis",
  overlap: "overlap",
};

export interface CauseRow {
  readonly cause: string;
  /** The first part of the key: `not-run`, `matcher`, `analysis` or `overlap`. */
  readonly side: string;
  readonly label: string;
  /** The filter classes or elements merged into this row. */
  readonly details: readonly string[];
  readonly count: number;
  readonly rules: readonly (readonly [string, number])[];
}

/** `list` merged by cause key, largest first. */
export function causeRows(list: readonly CauseEntry[]): CauseRow[] {
  const byKey = new Map<string, CauseEntry[]>();
  for (const e of list) byKey.set(e.cause, [...(byKey.get(e.cause) ?? []), e]);
  const rows = [...byKey].map(([cause, entries]): CauseRow => {
    const rules = new Map<string, number>();
    for (const e of entries) for (const [id, n] of e.rules) rules.set(id, (rules.get(id) ?? 0) + n);
    return {
      cause,
      side: cause.split(".", 1)[0] ?? cause,
      label: CAUSE_LABELS[cause] ?? entries[0]?.label ?? cause,
      details: entries.flatMap((e) => (e.detail === null ? [] : [e.detail])),
      count: entries.reduce((n, e) => n + e.count, 0),
      rules: [...rules].toSorted((a, b) => b[1] - a[1]),
    };
  });
  return rows.toSorted((a, b) => b.count - a.count);
}
