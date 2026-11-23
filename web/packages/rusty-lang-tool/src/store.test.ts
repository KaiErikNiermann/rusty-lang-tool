import { describe, expect, it } from "vitest";

import { RltError } from "./errors.js";
import { Emitter, Store } from "./observable.js";
import { ArtifactStore } from "./store.js";
import { fakeFetch, fakeManifest, type Behaviour } from "./test-support/host.js";
import type { CheckerEvent, LoadState } from "./types.js";

function makeStore(pick: (url: URL) => Behaviour) {
  const sources = ["https://a.test/", "https://b.test/"];
  const attempts = 2;
  const { manifest, bodies } = fakeManifest();
  const { fetch, calls } = fakeFetch(bodies, pick);
  const state = new Store<LoadState>({ kind: "idle" });
  const events = new Emitter<CheckerEvent>();
  const seen: CheckerEvent[] = [];
  events.subscribe((e) => {
    seen.push(e);
  });
  const store = new ArtifactStore({
    manifest,
    sources,
    attempts,
    cacheName: null,
    fetch,
    brotli: undefined,
    state,
    events,
    backoffMs: () => 0,
  });
  return { store, calls, state, seen };
}

const text = (b: Uint8Array) => new TextDecoder().decode(b);

describe("ArtifactStore", () => {
  it("downloads, verifies and inflates every file of a language", async () => {
    const { store, state } = makeStore(() => "ok");
    const b = await store.all("xx", "gzip");
    expect([b.segmentSrx, text(b.tagger), text(b.grammar), b.disambig.length]).toEqual(["<srx/>", "tagger", "grammar", 0]);
    const s = state.get();
    expect(s.kind === "downloading" && s.loaded === s.total && s.pct === 100).toBe(true);
  });

  it("falls back to the next source when the first is down", async () => {
    const { store, calls, seen } = makeStore((u) => (u.host === "a.test" ? "network" : "ok"));
    const b = await store.all("xx", "gzip");
    expect(text(b.tagger)).toBe("tagger");
    expect(calls.filter((c) => c.includes("b.test"))).toHaveLength(3);
    expect(seen.filter((e) => e.type === "source-failed")).toHaveLength(3);
  });

  it("skips a mirror that serves wrong bytes, and does not count them as progress", async () => {
    const { store, state, seen } = makeStore((u) => (u.host === "a.test" ? "corrupt" : "ok"));
    await store.all("xx", "gzip");
    const s = state.get();
    expect(s.kind === "downloading" && s.loaded === s.total).toBe(true);
    expect(seen.some((e) => e.type === "source-failed" && /SHA-256/.test(e.message))).toBe(true);
  });

  it("fails with artifact-unavailable after every round on every source", async () => {
    const { store, calls } = makeStore(() => "404");
    const err = await store.all("xx", "gzip").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(RltError);
    expect((err as RltError).code).toBe("artifact-unavailable");
    expect((err as RltError).retryable).toBe(true);
    // 2 sources x 2 rounds for the file that failed first.
    expect(calls.filter((c) => c.endsWith("/segment.srx.gz"))).toHaveLength(4);
  });

  it("rejects an unknown language", () => {
    const { store } = makeStore(() => "ok");
    expect(() => store.staged("zz", "gzip")).toThrow(RltError);
  });

  it("stops with aborted when the signal fires", async () => {
    const { store } = makeStore(() => "ok");
    const ctl = new AbortController();
    ctl.abort();
    const err = await store.all("xx", "gzip", ctl.signal).catch((e: unknown) => e);
    expect((err as RltError).code).toBe("aborted");
  });
});
