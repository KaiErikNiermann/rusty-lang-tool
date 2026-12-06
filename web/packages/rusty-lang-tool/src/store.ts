// Downloads, verifies, decompresses and caches the artifacts one language needs.

import { RltError, isAbort, messageOf, throwIfAborted, toRltError } from "./errors.js";
import type { Artifact, LanguageEntry, Manifest, Variant } from "./manifest.js";
import type { Emitter, Store } from "./observable.js";
import { assetUrl, type ArtifactSource } from "./sources.js";
import type { CheckerEvent, LoadState } from "./types.js";

/** Which compressed encoding to download. */
export type Codec = "gzip" | "brotli";

/** Inflates one artifact's compressed bytes. */
export type Decoder = (bytes: Uint8Array) => Promise<Uint8Array>;

/** What the store needs from its owner. */
export interface StoreConfig {
  manifest: Manifest;
  sources: readonly ArtifactSource[];
  /** Rounds over every source per artifact. */
  attempts: number;
  /** Cache Storage name, or `null` to cache nothing. */
  cacheName: string | null;
  fetch: typeof fetch;
  brotli: Decoder | undefined;
  state: Store<LoadState>;
  events: Emitter<CheckerEvent>;
  /** Backoff before round `n` (2, 3, …), in ms. Tests set it to zero. */
  backoffMs?: (round: number) => number;
}

/** The raw bytes `RltChecker.with_native*` consumes for one language. */
export interface LanguageBytes {
  segmentSrx: string;
  tagger: Uint8Array;
  /** Empty when the language ships no disambiguation. */
  disambig: Uint8Array;
  grammar: Uint8Array;
  /** Empty when the language ships no word-form synthesizer. */
  synth: Uint8Array;
  /** The compound rule's lists; empty when the language has no compound rule. */
  compoundRule: string;
  /** Empty when the language has no confusion model. */
  confusion: Uint8Array;
}

/** One language's downloads, started in priority order; each promise settles independently. */
export interface StagedBytes {
  srx: Promise<string>;
  tagger: Promise<Uint8Array>;
  disambig: Promise<Uint8Array>;
  grammar: Promise<Uint8Array>;
  synth: Promise<Uint8Array>;
  compoundRule: Promise<string>;
  confusion: Promise<Uint8Array>;
}

const EMPTY = new Uint8Array();

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Inflate gzip with the platform's `DecompressionStream`. */
async function gunzip(bytes: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([bytes as BlobPart]).stream().pipeThrough(new DecompressionStream("gzip"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

function sleep(ms: number, signal: AbortSignal | undefined): Promise<void> {
  return new Promise((resolve, reject) => {
    const onAbort = () => {
      clearTimeout(t);
      reject(new RltError("aborted", "the operation was aborted"));
    };
    const t = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

/** Exponential backoff with jitter, so concurrent retries spread out. */
function defaultBackoff(round: number): number {
  // Jitter only spreads retries; it needs no unpredictability.
  // eslint-disable-next-line sonarjs/pseudo-random
  return 250 * 2 ** round + Math.floor(Math.random() * 200);
}

/** Download progress for one language load, summed over its files. */
class Progress {
  private loaded = 0;

  constructor(
    private readonly state: Store<LoadState>,
    private readonly language: string,
    private readonly label: string,
    private readonly total: number,
  ) {
    this.publish();
  }

  /** Count `delta` bytes (negative to take back a failed attempt's bytes). */
  add(delta: number): void {
    this.loaded = Math.max(0, this.loaded + delta);
    this.publish();
  }

  private publish(): void {
    const loaded = Math.min(this.loaded, this.total);
    this.state.set({
      kind: "downloading",
      language: this.language,
      label: this.label,
      loaded,
      total: this.total,
      pct: this.total > 0 ? Math.round((loaded / this.total) * 100) : 0,
    });
  }
}

/**
 * Fetches the artifacts of one manifest.
 *
 * Every download is checked against the manifest's SHA-256 before it is decompressed or cached, so a
 * cache hit is trusted by construction. The cache is keyed by that hash: a new artifact or another
 * codec is a new key. A source that fails or serves wrong bytes is skipped for the next one.
 */
export class ArtifactStore {
  private readonly cfg: StoreConfig;
  private cacheBroken = false;

  constructor(cfg: StoreConfig) {
    this.cfg = cfg;
  }

  get manifest(): Manifest {
    return this.cfg.manifest;
  }

  private entry(code: string): LanguageEntry {
    const lang = this.cfg.manifest.languages[code];
    if (!lang) throw new RltError("unknown-language", `language ${JSON.stringify(code)} is not in the manifest`);
    return lang;
  }

  private variantFor(ref: Artifact, codec: Codec): { variant: Variant; decode: Decoder } {
    return codec === "brotli" && ref.brotli && this.cfg.brotli
      ? { variant: ref.brotli, decode: this.cfg.brotli }
      : { variant: ref.gzip, decode: gunzip };
  }

  // --- Cache ------------------------------------------------------------------------------------

  private cacheKey(sha256: string): Request {
    return new Request(`https://rlt.invalid/artifact/${sha256}`);
  }

  private async openCache(): Promise<Cache | null> {
    if (this.cfg.cacheName === null || this.cacheBroken) return null;
    try {
      return await caches.open(this.cfg.cacheName);
    } catch (err) {
      // No Cache Storage here (Node, some private modes, an insecure page): run without it.
      this.cacheBroken = true;
      this.cfg.events.emit({ type: "cache-unavailable", message: messageOf(err) });
      return null;
    }
  }

  private async fromCache(sha256: string): Promise<Uint8Array | null> {
    const cache = await this.openCache();
    const hit = await cache?.match(this.cacheKey(sha256));
    return hit ? new Uint8Array(await hit.arrayBuffer()) : null;
  }

  private async toCache(variant: Variant, raw: Uint8Array): Promise<void> {
    const cache = await this.openCache();
    try {
      await cache?.put(this.cacheKey(variant.sha256), new Response(raw as BodyInit));
    } catch (err) {
      // A full quota disables caching for this file; the verified bytes are still used.
      this.cfg.events.emit({ type: "cache-unavailable", message: `${variant.asset}: ${messageOf(err)}` });
    }
  }

  private async evictHash(sha256: string): Promise<void> {
    const cache = await this.openCache();
    await cache?.delete(this.cacheKey(sha256));
  }

  /** Every artifact `code` needs, shared ones included. */
  private refsFor(code: string): Artifact[] {
    const files = this.entry(code).files;
    return [
      this.cfg.manifest.shared["segment.srx"],
      files["tagger.rkyv"],
      files["grammar.rkyv"],
      ...[files["disambig.rkyv"], files["confusion.rkyv"], files["synth.rkyv"], files["compound-rule.txt"]].filter(
        (r) => r !== undefined,
      ),
    ];
  }

  /** Drop every cached file of `code` (both encodings). */
  async evictLanguage(code: string): Promise<void> {
    await Promise.all(
      this.refsFor(code).flatMap((r) => [r.gzip, ...(r.brotli ? [r.brotli] : [])]).map((x) => this.evictHash(x.sha256)),
    );
  }

  /** Remove cache entries that the manifest no longer references. */
  async collectGarbage(): Promise<void> {
    const cache = await this.openCache();
    if (!cache) return;
    const live = new Set<string>();
    const all = [
      this.cfg.manifest.shared["segment.srx"],
      ...Object.values(this.cfg.manifest.languages).flatMap((l) => Object.values(l.files)),
    ];
    for (const r of all) {
      live.add(r.gzip.sha256);
      if (r.brotli) live.add(r.brotli.sha256);
    }
    const requests = await cache.keys();
    for (const req of requests) {
      if (!live.has(req.url.split("/").pop() ?? "")) await cache.delete(req);
    }
  }

  // --- Download ---------------------------------------------------------------------------------

  /** Stream `url` into memory, counting bytes into `progress`. */
  private async download(url: string, progress: Progress, signal: AbortSignal | null = null): Promise<Uint8Array> {
    const res = await this.cfg.fetch(url, { signal, cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const reader = res.body?.getReader();
    if (!reader) throw new Error("no response body");
    const chunks: Uint8Array[] = [];
    let total = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        chunks.push(value);
        total += value.length;
        progress.add(value.length);
      }
    } catch (err) {
      progress.add(-total);
      throw err;
    }
    const out = new Uint8Array(total);
    let off = 0;
    for (const c of chunks) {
      out.set(c, off);
      off += c.length;
    }
    return out;
  }

  /** One attempt on one source: download and check the hash. */
  private async tryOne(
    variant: Variant,
    source: ArtifactSource,
    progress: Progress,
    signal: AbortSignal | undefined,
  ): Promise<Uint8Array> {
    const bytes = await this.download(assetUrl(source, variant.asset), progress, signal);
    if ((await sha256Hex(bytes)) !== variant.sha256) {
      progress.add(-bytes.length);
      throw new Error("SHA-256 does not match the manifest");
    }
    return bytes;
  }

  /** The verified compressed bytes of `variant`, from the first source that delivers them. */
  private async fetchVerified(variant: Variant, progress: Progress, signal: AbortSignal | undefined): Promise<Uint8Array> {
    const failures: string[] = [];
    for (let round = 1; round <= this.cfg.attempts; round++) {
      if (round > 1) await sleep((this.cfg.backoffMs ?? defaultBackoff)(round), signal);
      for (const source of this.cfg.sources) {
        throwIfAborted(signal);
        try {
          return await this.tryOne(variant, source, progress, signal);
        } catch (err) {
          if (isAbort(err)) throw toRltError(err, "aborted");
          const message = messageOf(err);
          failures.push(`${source}: ${message}`);
          this.cfg.events.emit({ type: "source-failed", asset: variant.asset, source, message });
        }
      }
    }
    throw new RltError(
      "artifact-unavailable",
      `could not download ${variant.asset} from any source (${failures.slice(-this.cfg.sources.length).join("; ")})`,
    );
  }

  /** The decompressed bytes of one artifact: from cache, else downloaded, verified, decoded and cached. */
  private async artifact(
    ref: Artifact,
    codec: Codec,
    progress: Progress,
    signal: AbortSignal | undefined,
  ): Promise<Uint8Array> {
    const { variant, decode } = this.variantFor(ref, codec);
    const cached = await this.fromCache(variant.sha256);
    if (cached?.length === ref.rawBytes) {
      progress.add(variant.bytes);
      return cached;
    }
    const compressed = await this.fetchVerified(variant, progress, signal);
    let raw: Uint8Array;
    try {
      raw = await decode(compressed);
    } catch (err) {
      // The bytes match the manifest, so the manifest itself names a broken file.
      throw new RltError("artifact-invalid", `${variant.asset} does not decompress: ${messageOf(err)}`, { cause: err });
    }
    if (raw.length !== ref.rawBytes) {
      throw new RltError("artifact-invalid", `${variant.asset} decompressed to ${raw.length} bytes, the manifest says ${ref.rawBytes}`);
    }
    await this.toCache(variant, raw);
    return raw;
  }

  /** Start a load of `code`: returns a getter for single artifacts that feeds one progress bar. */
  private begin(code: string, codec: Codec, signal: AbortSignal | undefined) {
    const lang = this.entry(code);
    const total = this.refsFor(code).reduce((n, r) => n + this.variantFor(r, codec).variant.bytes, 0);
    const progress = new Progress(this.cfg.state, code, lang.label, total);
    const get = (ref: Artifact | undefined): Promise<Uint8Array> =>
      ref ? this.artifact(ref, codec, progress, signal) : Promise.resolve(EMPTY);
    const text = (ref: Artifact | undefined): Promise<string> => get(ref).then((b) => new TextDecoder().decode(b));
    const srx = (): Promise<string> => text(this.cfg.manifest.shared["segment.srx"]);
    return { files: lang.files, get, srx, text };
  }

  /** Every artifact of `code`, downloaded in parallel and returned together. */
  async all(code: string, codec: Codec, signal?: AbortSignal): Promise<LanguageBytes> {
    // One failed file fails the load: stop the other downloads instead of finishing them for nothing.
    const siblings = new AbortController();
    const { files, get, srx, text } = this.begin(
      code,
      codec,
      signal ? AbortSignal.any([signal, siblings.signal]) : siblings.signal,
    );
    try {
      const [segmentSrx, tagger, grammar, disambig, synth, compoundRule, confusion] = await Promise.all([
        srx(),
        get(files["tagger.rkyv"]),
        get(files["grammar.rkyv"]),
        get(files["disambig.rkyv"]),
        get(files["synth.rkyv"]),
        text(files["compound-rule.txt"]),
        get(files["confusion.rkyv"]),
      ]);
      return { segmentSrx, tagger, grammar, disambig, synth, compoundRule, confusion };
    } catch (err) {
      siblings.abort();
      throw err;
    }
  }

  /**
   * Every artifact of `code`, in priority order: what spelling needs (tagger, segmentation rules,
   * disambiguation) first, then grammar, synthesizer, compound rule and confusion in parallel once that is in, so
   * the later files do not take bandwidth from the first layer.
   */
  staged(code: string, codec: Codec, signal?: AbortSignal): StagedBytes {
    const { files, get, srx, text } = this.begin(code, codec, signal);
    const first = { srx: srx(), tagger: get(files["tagger.rkyv"]), disambig: get(files["disambig.rkyv"]) };
    const firstDone = Promise.all([first.srx, first.tagger, first.disambig]);
    const after = (ref: Artifact | undefined) => firstDone.then(() => get(ref));
    const out: StagedBytes = {
      ...first,
      grammar: after(files["grammar.rkyv"]),
      synth: after(files["synth.rkyv"]),
      compoundRule: firstDone.then(() => text(files["compound-rule.txt"])),
      confusion: after(files["confusion.rkyv"]),
    };
    // The caller awaits these one by one and may stop at the first error, which it then reports.
    // Observing them all here keeps the rejections it never reaches from being reported as
    // unhandled; the errors themselves still reach the caller through the promises it awaits.
    void Promise.allSettled(Object.values(out));
    return out;
  }
}
