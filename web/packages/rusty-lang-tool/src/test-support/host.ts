// An in-memory artifact host for tests: real gzip and SHA-256, so the store's checks run unmodified.
import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";

import type { Artifact, Manifest } from "../manifest.js";

export interface FakeFile {
  asset: string;
  raw: Uint8Array;
}

/** A gzip artifact entry for `raw`, plus the compressed bytes to serve. */
export function gzArtifact(asset: string, raw: Uint8Array): { ref: Artifact; body: Uint8Array } {
  const body = new Uint8Array(gzipSync(raw));
  const sha256 = createHash("sha256").update(body).digest("hex");
  return { ref: { gzip: { asset, sha256, bytes: body.length }, rawBytes: raw.length }, body };
}

/** A one-language manifest (`xx`) whose files are small byte strings, and the bodies to serve. */
export function fakeManifest(): { manifest: Manifest; bodies: Map<string, Uint8Array> } {
  const enc = new TextEncoder();
  const bodies = new Map<string, Uint8Array>();
  const make = (asset: string, text: string) => {
    const { ref, body } = gzArtifact(asset, enc.encode(text));
    bodies.set(asset, body);
    return ref;
  };
  const manifest: Manifest = {
    schemaVersion: 2,
    ltVersion: "test",
    shared: { "segment.srx": make("segment.srx.gz", "<srx/>") },
    languages: {
      xx: {
        label: "Test",
        totalBytes: 0,
        files: { "tagger.rkyv": make("xx-tagger.rkyv.gz", "tagger"), "grammar.rkyv": make("xx-grammar.rkyv.gz", "grammar") },
      },
    },
  };
  return { manifest, bodies };
}

/** How a fake host answers one asset request. */
export type Behaviour = "ok" | "404" | "corrupt" | "network";

/** A `fetch` that serves `bodies` from any URL whose host decides behaviour via `pick`. */
export function fakeFetch(bodies: Map<string, Uint8Array>, pick: (url: URL) => Behaviour): { fetch: typeof fetch; calls: string[] } {
  const calls: string[] = [];
  const f = async (input: RequestInfo | URL): Promise<Response> => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    calls.push(url.href);
    const body = bodies.get(decodeURIComponent(url.pathname.split("/").pop() ?? ""));
    const b = pick(url);
    if (b === "network") throw new TypeError("network error");
    if (b === "404" || !body) return new Response("missing", { status: 404 });
    if (b === "corrupt") return new Response(body.map((x) => x ^ 0xff));
    return new Response(new Uint8Array(body));
  };
  return { fetch: f as typeof fetch, calls };
}
