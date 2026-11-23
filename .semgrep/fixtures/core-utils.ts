// Planted cases for the TypeScript rules in core-utils.yml (`just semgrep-test`).
declare function byteToUtf16(text: string): (b: number) => number;
declare const d: { range: { start: number; end: number } };

// ruleid: use-diagnostic-utf16-range
const map = byteToUtf16("text");
// ok: use-diagnostic-utf16-range
const start = d.range.start;
export { map, start };
