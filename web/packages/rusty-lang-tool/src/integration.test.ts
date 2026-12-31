// The whole pipeline on this thread, with the real wasm module and the English artifacts staged for
// the demo (`web/static/`, written by `pnpm --prefix web run stage`). Skipped when they are absent.
import { readFileSync, existsSync } from "node:fs";
import path from "node:path";

import * as fc from "fast-check";
import { beforeAll, describe, expect, it } from "vitest";

import { createChecker, type Checker } from "./client.js";
import { inline } from "./inline.js";
import { RltError } from "./errors.js";
import type { Manifest } from "./manifest.js";
import type { CheckerEvent, LayerEvent } from "./types.js";
import { HOST, STATIC_DIR, stagedFetch, WASM_PATH } from "./test-support/staged.js";

const staticDir = STATIC_DIR;
const manifestPath = path.join(staticDir, "web-artifacts.json");
const wasmPath = WASM_PATH;
const staged = existsSync(manifestPath) && existsSync(path.join(staticDir, "artifacts/en-tagger.rkyv.gz")) && existsSync(wasmPath);

const fileFetch = (override?: (asset: string, body: Uint8Array) => Uint8Array | null) => stagedFetch(HOST, override);

const manifest = (): Manifest => JSON.parse(readFileSync(manifestPath, "utf8")) as Manifest;

function start(extra: Partial<Parameters<typeof createChecker>[0]> = {}): Promise<Checker> {
  return createChecker({
    manifest: manifest(),
    sources: [HOST],
    worker: inline,
    cache: false,
    wasm: readFileSync(wasmPath),
    fetch: fileFetch(),
    languages: ["en"],
    ...extra,
  });
}

async function failure(p: Promise<unknown>): Promise<RltError> {
  const err = await p.then(
    () => null,
    (e: unknown) => e,
  );
  if (!(err instanceof RltError)) throw new Error(`expected an RltError, got ${String(err)}`);
  return err;
}

/** The code of the `RltError` that `p` rejects with. */
async function failureCode(p: Promise<unknown>): Promise<string> {
  const err = await failure(p);
  return err.code;
}

describe.skipIf(!staged)("checker on the staged English artifacts", () => {
  let checker: Checker;

  beforeAll(async () => {
    checker = await start();
    await checker.load("en");
  }, 60_000);

  it("flags the demo sentence with ranges that slice the flagged words", async () => {
    const text = "Your going to recieve to many msgs.";
    const result = await checker.check(text);
    expect(result.language).toBe("en");
    const flagged = result.diagnostics.map((d) => text.slice(d.range.start, d.range.end));
    expect(flagged).toContain("recieve");
    const spell = result.diagnostics.find((d) => d.code.includes("SPELL") || d.source === "Spelling");
    expect(spell?.suggestions.length).toBeGreaterThan(0);
  });

  it("runs LanguageTool's picky rules only at the picky level", async () => {
    const text = "Well -- yes.";
    const codes = async (options?: { level: "default" | "picky" }) => {
      const { diagnostics } = await checker.check(text, options);
      return diagnostics.map((d) => d.code);
    };
    expect(await codes()).not.toContain("TWO_HYPHENS");
    expect(await codes({ level: "default" })).not.toContain("TWO_HYPHENS");
    expect(await codes({ level: "picky" })).toContain("TWO_HYPHENS");
    expect(await failureCode(checker.check(text, { level: "strict" as "picky" }))).toBe("invalid-options");
  });

  it("reports a problem LanguageTool offers no fix for", async () => {
    const text = "Who's the and why?";
    const { diagnostics } = await checker.check(text);
    const found = diagnostics.filter((d) => d.suggestions.length === 0);
    expect(found.map((d) => d.code)).toContain("THE_CC");
    expect(found.every((d) => d.message !== "")).toBe(true);
  });

  it("returns valid ranges and never throws on random Unicode text", async () => {
    await fc.assert(
      fc.property(fc.string({ unit: "grapheme", maxLength: 80 }), async (text) => {
        const result = await checker.check(text);
        for (const d of result.diagnostics) {
          expect(0 <= d.range.start && d.range.start <= d.range.end && d.range.end <= text.length).toBe(true);
          expect(new TextEncoder().encode(text.slice(0, d.range.start))).toHaveLength(d.byteRange.start);
        }
      }),
      { numRuns: 200 },
    );
  });

  it("rejects text over the limit and languages outside the allow-list", async () => {
    const small = await start({ maxTextLength: 10 });
    const tooLong = "x".repeat(11);
    expect(await failureCode(small.check(tooLong))).toBe("input-too-large");
    expect(await failureCode(small.load("de"))).toBe("unknown-language");
    small.dispose();
    expect(await failureCode(small.check("x"))).toBe("disposed");
  });

  it("builds spelling, grammar and confusion in turn on the fast track", async () => {
    const c = await start({ track: "fast" });
    const layers: LayerEvent[] = [];
    await c.load("en", { onLayer: (l) => {
      layers.push(l);
    } });
    expect(layers).toEqual(["spelling", "grammar", "confusion"]);
    c.dispose();
  }, 60_000);
});

describe.skipIf(!staged)("failures on the staged English artifacts", () => {
  it("rejects check() before any load", async () => {
    const c = await start();
    expect(await failureCode(c.check("text"))).toBe("not-loaded");
    c.dispose();
  });

  it("uses a mirror when the first host serves corrupt bytes", async () => {
    const events: CheckerEvent[] = [];
    const good = fileFetch();
    const garbage = new Uint8Array([1, 2, 3]);
    const mirrorFetch = (async (input: RequestInfo | URL) => {
      const url = String(input instanceof Request ? input.url : input);
      return url.startsWith("https://broken.test/") ? new Response(garbage) : good(input);
    }) as typeof fetch;
    const c = await start({ sources: ["https://broken.test/", HOST], fetch: mirrorFetch });
    c.events.subscribe((e) => {
      events.push(e);
    });
    await c.load("en");
    expect(events.filter((e) => e.type === "source-failed").length).toBeGreaterThan(0);
    const result = await c.check("recieve");
    expect(result.diagnostics.length).toBeGreaterThan(0);
    c.dispose();
  }, 60_000);

  it("fails with artifact-unavailable when no source has a file", async () => {
    const c = await start({ attempts: 1, fetch: fileFetch((asset, body) => (asset.startsWith("en-grammar") ? null : body)) });
    const err = await failure(c.load("en"));
    expect([err.code, err.retryable]).toEqual(["artifact-unavailable", true]);
    expect(c.state.get().kind).toBe("error");
    c.dispose();
  }, 60_000);

  it("fails loudly with artifact-invalid when a file matches its hash but is the wrong artifact", async () => {
    // A manifest whose grammar entry points at the tagger's file: hash and size match, the engine
    // rejects the bytes. This is what an artifact built for another engine version looks like.
    const m = manifest();
    const en = m.languages.en;
    if (!en) throw new Error("staged manifest has no en");
    en.files["grammar.rkyv"] = en.files["tagger.rkyv"];
    const c = await start({ manifest: m });
    const err = await failure(c.load("en"));
    expect(err.code).toBe("artifact-invalid");
    c.dispose();
  }, 60_000);

  it("rejects a malformed manifest", async () => {
    expect(await failureCode(start({ manifest: { schemaVersion: 2 } }))).toBe("manifest-invalid");
  });

  it("reports an unreachable manifest after trying every URL", async () => {
    const err = await failure(start({ manifest: ["https://nowhere.test/a.json", "https://nowhere.test/b.json"] }));
    expect(err.code).toBe("manifest-unavailable");
    expect(err.message).toContain("b.json");
  });

  it("rejects a custom fetch with a worker", async () => {
    expect(await failureCode(start({ worker: "auto" }))).toBe("invalid-options");
  });
});

/** Languages whose artifacts are all staged, so they can be loaded here. */
function stagedLanguages(): string[] {
  if (!staged) return [];
  const m = manifest();
  return Object.entries(m.languages)
    .filter(([, l]) =>
      Object.values(l.files).every((f) => existsSync(path.join(staticDir, "artifacts", f.gzip.asset))),
    )
    .map(([code]) => code);
}

describe.skipIf(!staged).each(stagedLanguages())("random text in %s", (code) => {
  it("checks every input without throwing and returns ranges valid for it", async () => {
    const c = await start({ languages: [code] });
    await c.load(code);
    const enc = new TextEncoder();
    await fc.assert(
      fc.property(fc.string({ unit: "grapheme", maxLength: 120 }), async (text) => {
        // Any throw here is a bug: valid text under the limit must always check.
        const result = await c.check(text);
        for (const d of result.diagnostics) {
          expect(d.range.start).toBeGreaterThanOrEqual(0);
          expect(d.range.start).toBeLessThanOrEqual(d.range.end);
          expect(d.range.end).toBeLessThanOrEqual(text.length);
          const before = enc.encode(text.slice(0, d.range.start)).length;
          const inside = enc.encode(text.slice(d.range.start, d.range.end)).length;
          expect(d.byteRange).toEqual({ start: before, end: before + inside });
        }
      }),
      { numRuns: 200 },
    );
    c.dispose();
  }, 120_000);
});

describe.skipIf(!staged)("input validation", () => {
  it.each([
    ["an empty source list", { sources: [] }],
    ["a zero maxLiveCheckers", { maxLiveCheckers: 0 }],
    ["a fractional attempts", { attempts: 1.5 }],
    ["a negative maxTextLength", { maxTextLength: -1 }],
    ["an unknown track", { track: "slow" as "fast" }],
    ["an unparseable source", { sources: ["http://[bad"] }],
    ["a custom fetch with a worker", { worker: "auto" as const }],
    ["an empty manifest URL list", { manifest: [] }],
  ])("rejects %s with invalid-options", async (_name, extra) => {
    expect(await failureCode(start(extra))).toBe("invalid-options");
  });

  it("rejects an allow-list naming a language the manifest lacks", async () => {
    expect(await failureCode(start({ languages: ["en", "xx"] }))).toBe("unknown-language");
  });

  it("rejects a non-string text", async () => {
    const c = await start();
    expect(await failureCode(c.check(42 as unknown as string))).toBe("check-failed");
    c.dispose();
  });
});

/** A file fetch that waits `ms` per request, honouring the request's abort signal, and logs requests. */
function slowFetch(ms: number, log: string[]): typeof fetch {
  const inner = fileFetch();
  return (async (input: RequestInfo | URL, init?: RequestInit) => {
    log.push(String(input instanceof Request ? input.url : input));
    await new Promise<void>((resolve, reject) => {
      const t = setTimeout(resolve, ms);
      init?.signal?.addEventListener("abort", () => {
        clearTimeout(t);
        reject(new DOMException("aborted", "AbortError"));
      });
    });
    return inner(input, init);
  }) as typeof fetch;
}

describe.skipIf(!staged)("cancellation and lifecycle", () => {
  it("rejects an aborted load with aborted and stops requesting files", async () => {
    const log: string[] = [];
    const c = await start({ fetch: slowFetch(200, log) });
    const ctl = new AbortController();
    const load = c.load("en", { signal: ctl.signal });
    setTimeout(() => ctl.abort(), 50);
    expect(await failureCode(load)).toBe("aborted");
    const seen = log.length;
    await new Promise((r) => setTimeout(r, 500));
    expect(log).toHaveLength(seen);
    expect(c.state.get().kind).not.toBe("error");
    c.dispose();
  });

  it("lets a newer load replace an older one", async () => {
    const log: string[] = [];
    const c = await start({ fetch: slowFetch(100, log) });
    const first = c.load("en");
    const second = c.load("en");
    expect(await failureCode(first)).toBe("aborted");
    await second;
    expect(c.language).toBe("en");
    c.dispose();
  }, 60_000);

  it("does not reuse a staged load that stopped partway as a finished one", async () => {
    const c = await start({ track: "fast" });
    const ctl = new AbortController();
    const layers: string[] = [];
    const partial = c.load("en", {
      signal: ctl.signal,
      onLayer: (l) => {
        layers.push(l);
        if (l === "spelling") ctl.abort();
      },
    });
    expect(await failureCode(partial)).toBe("aborted");
    expect(layers).toEqual(["spelling"]);
    const again: string[] = [];
    await c.load("en", { onLayer: (l) => void again.push(l) });
    expect(again).toEqual(["spelling", "grammar", "confusion"]);
    // Now complete, so a third load comes from the pool.
    const pooled: string[] = [];
    await c.load("en", { onLayer: (l) => void pooled.push(l) });
    expect(pooled).toEqual(["all"]);
    c.dispose();
  }, 60_000);

  it("rejects a load in progress with disposed, and later calls too", async () => {
    const c = await start({ fetch: slowFetch(100, []) });
    const load = c.load("en");
    c.dispose();
    expect(await failureCode(load)).toBe("disposed");
    expect(await failureCode(c.load("en"))).toBe("disposed");
  });

  it("evicts and downloads again once before giving up on an artifact the engine rejects", async () => {
    const m = manifest();
    const en = m.languages.en;
    if (!en) throw new Error("staged manifest has no en");
    en.files["grammar.rkyv"] = en.files["tagger.rkyv"];
    const log: string[] = [];
    const c = await start({ manifest: m, fetch: slowFetch(0, log) });
    expect(await failureCode(c.load("en"))).toBe("artifact-invalid");
    // segment.srx is fetched once per build: the first build and the one retry.
    expect(log.filter((u) => u.endsWith("/segment.srx.gz"))).toHaveLength(2);
    c.dispose();
  }, 60_000);
});
