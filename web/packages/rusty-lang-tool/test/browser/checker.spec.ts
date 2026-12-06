// The built package in real browsers, through its Web Worker, as bundled by Vite and by webpack.
// The fixture pages (fixture/) put the package's exports on `globalThis.rlt`; each test drives it with
// `page.evaluate`, so what runs is the bundled code, not the test's.
import { expect, test, type Page } from "@playwright/test";

/** What the fixture pages expose; typed loosely, since it is only used inside `page.evaluate`. */
interface Fixture {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any -- the fixture is untyped page JS
  rlt: any;
}

const TEXT = "Your going to recieve to many msgs.";

/** A per-test id: artifact URLs carry it, so the server can tell this test's requests apart. */
function testId(): string {
  return test.info().testId.replaceAll(/[^\w-]/g, "-");
}

async function open(page: Page, file = "index.html"): Promise<void> {
  await page.goto(`/${file}`);
  await page.waitForFunction(() => (globalThis as { rltReady?: boolean }).rltReady === true);
}

/** Artifact requests this test made, by asset name. */
async function requests(page: Page): Promise<string[]> {
  const res = await page.request.get(`/__requests?id=${testId()}`);
  return (await res.json()) as string[];
}

/** createChecker + load("en") + check(TEXT) in the page; returns the flagged substrings. */
async function loadAndCheck(page: Page, id: string): Promise<string[]> {
  return page.evaluate(
    async ({ id, text }) => {
      const { rlt } = globalThis as unknown as Fixture;
      const c = await rlt.createChecker({ manifest: "/web-artifacts.json", sources: [`/t/${id}/artifacts/`] });
      await c.load("en");
      const r = await c.check(text);
      c.dispose();
      return r.diagnostics.map((d: { range: { start: number; end: number } }) => text.slice(d.range.start, d.range.end));
    },
    { id, text: TEXT },
  );
}

/** The error code createChecker / load rejects with, under `opts`. */
async function failureCode(page: Page, opts: Record<string, unknown>, code: string): Promise<string> {
  return page.evaluate(
    async ({ opts, code }) => {
      const { rlt } = globalThis as unknown as Fixture;
      // `worker` cannot cross into the page as a function; the tests name what they want.
      const worker = opts.brokenWorker ? () => new Worker("/no-such-worker.js", { type: "module" }) : undefined;
      try {
        const c = await rlt.createChecker({
          manifest: "/web-artifacts.json",
          sources: ["/t/x/artifacts/"],
          ...(worker && { worker }),
          ...(typeof opts.wasm === "string" && { wasm: opts.wasm }),
        });
        await c.load("en");
        c.dispose();
        return "no error";
      } catch (err) {
        return err instanceof rlt.RltError ? (err as { code: string }).code : `not an RltError: ${String(err)} (wanted ${code})`;
      }
    },
    { opts, code },
  );
}

test("loads English in the worker and flags a misspelling with a usable range", async ({ page }) => {
  await open(page);
  expect(await loadAndCheck(page, testId())).toContain("recieve");
});

test("builds layers in turn on the fast track", async ({ page }) => {
  await open(page);
  const layers = await page.evaluate(async (id) => {
    const { rlt } = globalThis as unknown as Fixture;
    const c = await rlt.createChecker({ manifest: "/web-artifacts.json", sources: [`/t/${id}/artifacts/`], track: "fast" });
    const seen: string[] = [];
    await c.load("en", { onLayer: (l: string) => void seen.push(l) });
    c.dispose();
    return seen;
  }, testId());
  expect(layers).toEqual(["spelling", "grammar", "confusion"]);
});

for (const track of ["fast", "reliable"] as const) {
  test(`runs the compound rule from its staged lists (${track} track)`, async ({ page }) => {
    await open(page);
    const found = await page.evaluate(
      async ({ id, track }) => {
        const { rlt } = globalThis as unknown as Fixture;
        const c = await rlt.createChecker({ manifest: "/web-artifacts.json", sources: [`/t/${id}/artifacts/`], track });
        await c.load("en");
        const text = "I now have a part time job.";
        const r = await c.check(text);
        c.dispose();
        return r.diagnostics.map((d: { code: string; range: { start: number; end: number } }) => [
          d.code,
          text.slice(d.range.start, d.range.end),
        ]);
      },
      { id: testId(), track },
    );
    expect(found).toContainEqual(["EN_COMPOUNDS_PART_TIME", "part time"]);
  });
}

test("serves a second load from Cache Storage and refetches a truncated entry", async ({ playwright, browserName, baseURL }, info) => {
  // A persistent profile: in Playwright's default (ephemeral) WebKit context a worker's Cache Storage
  // writes are invisible to the page and to later workers, which a real profile does not do (see
  // .upstream-issues/playwright-webkit-worker-cache-storage-not-shared-2026-11-23.md).
  const context = await playwright[browserName].launchPersistentContext(info.outputPath("profile"), {
    ...(baseURL && { baseURL }),
  });
  const page = await context.newPage();
  await open(page);
  const id = testId();
  await loadAndCheck(page, id);
  const first = await requests(page);
  expect(first.length).toBeGreaterThan(0);

  await loadAndCheck(page, id);
  expect(await requests(page)).toEqual(first);

  // Truncate the cached tagger: the next load must notice the size and download it again.
  const asset = await page.evaluate(async () => {
    const res = await fetch("/web-artifacts.json");
    const m = await res.json();
    const tagger = m.languages.en.files["tagger.rkyv"].gzip;
    const cache = await caches.open("rlt-artifacts-v1");
    await cache.put(new Request(`https://rlt.invalid/artifact/${tagger.sha256}`), new Response(new Uint8Array(10)));
    return tagger.asset as string;
  });
  expect(await loadAndCheck(page, id)).toContain("recieve");
  const after = await requests(page);
  expect(after.slice(first.length)).toEqual([asset]);
  await context.close();
});

test("reports an unreachable worker script as worker-failed", async ({ page }) => {
  await open(page);
  expect(await failureCode(page, { brokenWorker: true }, "worker-failed")).toBe("worker-failed");
});

test("reports an unreachable wasm module as wasm-load-failed", async ({ page }) => {
  await open(page);
  expect(await failureCode(page, { wasm: "/no-such-module.wasm" }, "wasm-load-failed")).toBe("wasm-load-failed");
});

test("reports a page without Web Crypto as unsupported", async ({ page }) => {
  // What an `http:` page on another host looks like: `crypto.subtle` is undefined there.
  await page.addInitScript(() => Object.defineProperty(crypto, "subtle", { value: undefined }));
  await open(page);
  expect(await failureCode(page, {}, "unsupported")).toBe("unsupported");
});

test.describe("Monaco binding", () => {
  // The webpack fixture has no Monaco page, so only the Vite projects run this.
  test.skip(() => test.info().project.metadata.bundler !== "vite", "the Monaco fixture is built with Vite only");

  test("sets markers, applies a quick fix and re-checks", async ({ page }) => {
    await open(page, "monaco.html");
    await page.evaluate(
      async ({ id, text }) => {
        const g = globalThis as unknown as Fixture & { binding: unknown };
        const { rlt } = g;
        const c = await rlt.createChecker({ manifest: "/web-artifacts.json", sources: [`/t/${id}/artifacts/`] });
        await c.load("en");
        g.binding = rlt.attachChecker(rlt.monaco, rlt.editor, c, { debounceMs: 50 });
        rlt.editor.getModel().setValue(text);
      },
      { id: testId(), text: TEXT },
    );

    const markers = () =>
      page.evaluate(() => {
        const { rlt } = globalThis as unknown as Fixture;
        return rlt.monaco.editor.getModelMarkers({ owner: "rlt" }).length as number;
      });
    await expect.poll(markers, { timeout: 20_000 }).toBeGreaterThan(0);
    const before = await markers();

    const applied = await page.evaluate(() => {
      const g = globalThis as unknown as Fixture & {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any -- untyped page JS
        binding: any;
      };
      const r = g.binding.results.get();
      const d = r.diagnostics.find((x: { range: { start: number; end: number } }) => r.text.slice(x.range.start, x.range.end) === "recieve");
      return g.binding.applySuggestion(d, d.suggestions.findIndex((s: { replacement: string }) => s.replacement === "receive"));
    });
    expect(applied).toBe(true);

    const value = () => page.evaluate(() => (globalThis as unknown as Fixture).rlt.editor.getModel().getValue() as string);
    expect(await value()).toContain("receive");
    await expect.poll(markers, { timeout: 20_000 }).toBe(before - 1);
  });
});
