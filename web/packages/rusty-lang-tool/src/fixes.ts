import type { Diagnostic } from "./types.js";

/** Replace UTF-16 `[start, end)` of a text with `text`. */
export interface TextEdit {
  start: number;
  end: number;
  text: string;
}

/**
 * Each diagnostic's first suggestion as an edit, in document order, without overlaps.
 *
 * Two rules can flag the same or touching spans; applying both would give overlapping edits, which
 * most editors reject. Edits are sorted by start and kept greedily, so the earliest one wins.
 */
export function planFixes(diagnostics: readonly Diagnostic[]): TextEdit[] {
  const edits: TextEdit[] = [];
  for (const d of diagnostics) {
    const first = d.suggestions[0];
    if (first) edits.push({ start: d.range.start, end: d.range.end, text: first.replacement });
  }
  const ranked = edits.toSorted((a, b) => a.start - b.start || a.end - b.end);
  const kept: TextEdit[] = [];
  for (const e of ranked) {
    const prev = kept.at(-1);
    if (!prev || prev.end <= e.start) kept.push(e);
  }
  return kept;
}

/** `text` with non-overlapping `edits` (as from {@link planFixes}) applied. */
export function applyEdits(text: string, edits: readonly TextEdit[]): string {
  let out = text;
  // From the end, so earlier offsets stay valid.
  const fromEnd = edits.toSorted((a, b) => b.start - a.start);
  for (const e of fromEnd) {
    out = out.slice(0, e.start) + e.text + out.slice(e.end);
  }
  return out;
}
