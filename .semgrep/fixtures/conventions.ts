// Planted cases for the TypeScript rules in conventions.yml (`just semgrep-test`).
declare const text: string;
declare const d: { range: { start: number; end: number }; byteRange: { start: number; end: number }; span: { start: number; end: number } };
declare const model: { getPositionAt(offset: number): unknown };

// ruleid: raw-engine-byte-offset-in-js
text.slice(d.byteRange.start, d.byteRange.end);
// ruleid: raw-engine-byte-offset-in-js
text.substring(d.span.start, d.span.end);
// ruleid: raw-engine-byte-offset-in-js
model.getPositionAt(d.byteRange.end);
// ok: raw-engine-byte-offset-in-js
text.slice(d.range.start, d.range.end);
// ok: raw-engine-byte-offset-in-js
model.getPositionAt(d.range.start);
