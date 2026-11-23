// The whole pipeline on this thread, with the real wasm module and the English artifacts staged for
// the demo (`web/static/`, written by `pnpm --prefix web run stage`). Skipped when they are absent.
import { readFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import fc from "fast-check";
import { beforeAll, describe, expect, it } from "vitest";

import { createChecker, type Checker } from "./client.js";
import { inline } from "./inline.js";
import { RltError } from "./errors.js";
import type { Manifest } from "./manifest.js";
import type { CheckerEvent, LayerEvent } from "./types.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const staticDir = path.resolve(here, "../../../static");
const manifestPath = path.join(staticDir, "web-artifacts.json");
const wasmPath = path.join(here, "wasm/rlt_wasm_bg.wasm");
const staged = existsSync(manifestPath) && existsSync(path.join(staticDir, "artifacts/en-tagger.rkyv.gz")) && existsSync(wasmPath);

const HOST = "https://artifacts.test/";

/** Serves `web/static/artifacts/` for HOST, with optional per-asset overrides. */
function fileFetch(override: (asset: string, body: Uint8Array) => Uint8Array | null = (_a, b) => b): typeof fetch {
  return (async (input: RequestInfo | URL) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    const asset = url.pathname.split("/").pop() ?? "";
    const file = path.join(staticDir, "artifacts", asset);
    if (!url.href.startsWith(HOST) || !existsSync(file)) return new Response("missing", { status: 404 });
    const body = override(asset, new Uint8Array(readFileSync(file)));
    return body ? new Response(new Uint8Array(body)) : new Response("gone", { status: 503 });
  }) as typeof fetch;
}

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

  it("returns valid ranges and never throws on random Unicode text", async () => {
    await fc.assert(
      fc.asyncProperty(fc.string({ unit: "grapheme", maxLength: 80 }), async (text) => {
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
