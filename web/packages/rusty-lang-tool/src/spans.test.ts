import * as fc from "fast-check";
import { describe, expect, it } from "vitest";

import { byteRangeToUtf16, byteToUtf16, toDiagnostics } from "./spans.js";

const enc = new TextEncoder();
const bytes = (s: string) => enc.encode(s).length;

describe("byteToUtf16", () => {
  it("maps ASCII identically", () => {
    const map = byteToUtf16("hello world");
    expect([0, 6, 11].map((offset) => map(offset))).toEqual([0, 6, 11]);
  });

  it("handles 2-, 3- and 4-byte characters", () => {
    // a (1B,1u) é (2B,1u) € (3B,1u) 😀 (4B,2u) b (1B,1u)
    const map = byteToUtf16("aé€😀b");
    expect([0, 1, 3, 6, 10, 11].map((offset) => map(offset))).toEqual([0, 1, 2, 3, 5, 6]);
  });

  it("snaps an offset inside a character back to its start", () => {
    const map = byteToUtf16("a😀");
    expect([2, 3, 4].map((offset) => map(offset))).toEqual([1, 1, 1]);
  });

  it("clamps offsets outside the text, and non-integers", () => {
    const map = byteToUtf16("hi");
    expect([-5, 999, NaN, 1.7].map((offset) => map(offset))).toEqual([0, 2, 0, 1]);
  });

  it("agrees with TextEncoder at every character boundary of random text", async () => {
    await fc.assert(
      fc.property(fc.string({ unit: "grapheme", maxLength: 40 }), (text) => {
        const map = byteToUtf16(text);
        let u16 = 0;
        let b = 0;
        for (const ch of text) {
          expect(map(b)).toBe(u16);
          b += bytes(ch);
          u16 += ch.length;
        }
        expect(map(b)).toBe(text.length);
      }),
    );
  });
});

describe("toDiagnostics", () => {
  const raw = (start: number, end: number) => ({
    span: { start, end },
    code: "SPELL",
    message: "m",
    suggestions: [{ replacement: "x" }],
    source: "Spelling" as const,
  });

  it("gives ranges that slice the flagged text", () => {
    const text = "Größe 😀 falsch";
    const start = bytes("Größe 😀 ");
    const [d] = toDiagnostics(text, [raw(start, start + bytes("falsch"))]);
    expect(d && text.slice(d.range.start, d.range.end)).toBe("falsch");
    expect(d?.byteRange).toEqual({ start, end: start + 6 });
  });

  it("keeps every range inside the text and ordered, whatever the engine sends", async () => {
    await fc.assert(
      fc.property(fc.string({ unit: "grapheme", maxLength: 30 }), fc.integer(), fc.integer(), (text, a, b) => {
        const [d] = toDiagnostics(text, [raw(a, b)]);
        expect(d).toBeDefined();
        if (!d) return;
        expect(d.range.start).toBeGreaterThanOrEqual(0);
        expect(d.range.start).toBeLessThanOrEqual(d.range.end);
        expect(d.range.end).toBeLessThanOrEqual(text.length);
      }),
    );
  });

  it("maps an astral character to its two code units", () => {
    expect(byteRangeToUtf16(byteToUtf16("x😀y"), { start: 1, end: 5 })).toEqual({ start: 1, end: 3 });
  });
});
