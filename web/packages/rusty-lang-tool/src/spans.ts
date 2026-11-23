// The engine reports spans as UTF-8 byte offsets into the checked text; JavaScript strings and editors
// address UTF-16 code units. Slicing a string with a byte offset returns the wrong text for any
// non-ASCII input, which for a German, Russian or Arabic checker is the normal case. Every engine span
// goes through this module once, in `toDiagnostics`.

import type { Diagnostic, DiagnosticSource, Range, Suggestion } from "./types.js";

/** Bytes a Unicode scalar takes in UTF-8. */
function utf8Len(codePoint: number): number {
  if (codePoint < 0x80) return 1;
  if (codePoint < 0x800) return 2;
  return codePoint < 0x1_00_00 ? 3 : 4;
}

/**
 * A map from UTF-8 byte offsets in `text` to UTF-16 offsets.
 *
 * Build it once per text, then call it for every endpoint. An offset on a character boundary maps
 * exactly; one inside a multi-byte character snaps back to that character's start; one outside the
 * text is clamped to it.
 */
export function byteToUtf16(text: string): (byteOffset: number) => number {
  // Defined only at each character's first byte, plus an end sentinel.
  const table: number[] = [];
  let bytePos = 0;
  let u16Pos = 0;
  for (const ch of text) {
    table[bytePos] = u16Pos;
    const cp = ch.codePointAt(0) ?? 0;
    bytePos += utf8Len(cp);
    u16Pos += cp > 0xff_ff ? 2 : 1;
  }
  table[bytePos] = u16Pos;
  const totalBytes = bytePos;
  return (byteOffset: number): number => {
    let b = Math.min(Math.max(Math.trunc(byteOffset) || 0, 0), totalBytes);
    while (b > 0 && table[b] === undefined) b--;
    return table[b] ?? 0;
  };
}

/** A byte range mapped to UTF-16 with `map`, with `end` never before `start`. */
export function byteRangeToUtf16(map: (byteOffset: number) => number, range: Range): Range {
  const start = map(range.start);
  return { start, end: Math.max(start, map(range.end)) };
}

/** A diagnostic as `RltChecker.check()` returns it (serde-wasm-bindgen of `rlt_core::Diagnostic`). */
export interface EngineDiagnostic {
  span: Range;
  code: string;
  message: string;
  suggestions: Suggestion[];
  source: DiagnosticSource;
}

/** The engine's diagnostics for `text`, with UTF-16 ranges added. */
export function toDiagnostics(text: string, raw: readonly EngineDiagnostic[]): Diagnostic[] {
  const map = byteToUtf16(text);
  return raw.map((d) => ({
    range: byteRangeToUtf16(map, d.span),
    byteRange: { start: d.span.start, end: d.span.end },
    code: d.code,
    message: d.message,
    source: d.source,
    suggestions: d.suggestions.map((s) => ({ replacement: s.replacement })),
  }));
}
