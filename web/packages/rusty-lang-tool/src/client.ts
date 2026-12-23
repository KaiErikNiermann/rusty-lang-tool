// `createChecker`: the package's entry point. Validates options, fetches the manifest, and starts the
// engine in a worker (or on this thread), behind one `Checker` interface.

import { assertCheckable, RltError, isAbort, levelOf, messageOf, throwIfAborted, toRltError } from "./errors.js";
import { languagesOf, parseManifest, type LanguageInfo, type Manifest } from "./manifest.js";
import { Emitter, Store, type EventSource, type Readable } from "./observable.js";
import type { FromWorker, InlineRunner, ToWorker, Transport, WorkerConfig } from "./protocol.js";
import { absolute, normalizeSources, type ArtifactSource } from "./sources.js";
import { detectSupport, type Feature } from "./support.js";
import { TRACKS, type CheckResult, type CheckerEvent, type LayerEvent, type Level, type LoadPlan, type LoadState, type Track } from "./types.js";
import type { WasmInput } from "./wasm.js";

/** Options of {@link createChecker}. The docs site's web library page has the full table. */
export interface CheckerOptions {
  /** URL of `web-artifacts.json`, URLs tried in order, or the parsed manifest. */
  manifest: string | URL | readonly (string | URL)[] | object;
  /** Artifact hosts, tried in order per file: base URLs, or templates containing `{asset}`. */
  sources: readonly ArtifactSource[];
  /** Language codes this checker may load; default every language in the manifest. */
  languages?: readonly string[];
  /** Download plan; default `"reliable"`. */
  track?: Track | LoadPlan;
  /** Where to load `rlt_wasm_bg.wasm` from; default the copy shipped in the package. */
  wasm?: WasmInput;
  /**
   * Where the engine runs. `"auto"` (default): a Web Worker. A function: the worker it returns (for
   * bundlers that need their own worker syntax). `inline` from `rusty-lang-tool/inline`: this thread,
   * e.g. in Node or tests.
   */
  worker?: "auto" | (() => Worker) | InlineRunner;
  /** Cache Storage name, or `false` to cache nothing; default `"rlt-artifacts-v1"`. */
  cache?: string | false;
  /** Ask the browser to keep the cache under storage pressure; default `false`. */
  persistStorage?: boolean;
  /** Built languages kept in memory; default 3. */
  maxLiveCheckers?: number;
  /** Longest text `check()` takes, in UTF-16 code units; default 1 000 000. */
  maxTextLength?: number;
  /** Rounds over all sources per artifact; default 3. */
  attempts?: number;
  /** Custom `fetch` for manifest and artifacts. Only with `worker: inline`. */
  fetch?: typeof fetch;
}

export interface LoadOptions {
  signal?: AbortSignal;
  /** Called as each layer becomes usable: once with `"all"`, or `"spelling"`, `"grammar"`, `"confusion"`. */
  onLayer?: (layer: LayerEvent) => void;
  /** Build again even if the language is in memory (e.g. after changing `track`). */
  rebuild?: boolean;
  /** Use another download plan for this load. */
  track?: Track | LoadPlan;
}

export interface CheckOptions {
  /** Which rules run; default `"default"`. */
  level?: Level;
  /** Aborting discards the result; the engine finishes the check it started. */
  signal?: AbortSignal;
}

/** A running checker. */
export interface Checker {
  readonly manifest: Manifest;
  /** The languages this checker may load, lightest first. */
  readonly languages: readonly LanguageInfo[];
  /** Progress of the current load. */
  readonly state: Readable<LoadState>;
  /** Layers coming online, failed sources, cache problems. */
  readonly events: EventSource<CheckerEvent>;
  /** The language `check()` uses: set when a load's first layer is usable. */
  readonly language: string | null;
  /** Download and build `language` and make it the active one. A newer `load` aborts this one. */
  load(language: string, options?: LoadOptions): Promise<void>;
  /** Check `text` with the active language. */
  check(text: string, options?: CheckOptions): Promise<CheckResult>;
  /** Drop cached artifacts of `language`, or of every language. */
  clearCache(language?: string): Promise<void>;
  /** Stop the worker and free every built language. Pending calls reject with `disposed`. */
  dispose(): void;
}

const DEFAULTS = { cache: "rlt-artifacts-v1", maxLiveCheckers: 3, maxTextLength: 1_000_000, attempts: 3 };


function planOf(track: Track | LoadPlan | undefined): LoadPlan | undefined {
  if (track === undefined) return undefined;
  if (typeof track === "string") {
    if (!Object.hasOwn(TRACKS, track)) throw new RltError("invalid-options", `unknown track ${JSON.stringify(track)}`);
    return TRACKS[track];
  }
  return track;
}

function positiveInt(name: string, value: number | undefined, fallback: number): number {
  if (value === undefined) return fallback;
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new RltError("invalid-options", `\`${name}\` must be a positive integer, got ${String(value)}`);
  }
  return value;
}

/** Reject an abortable promise with `aborted` once `signal` fires. */
function abortable<T>(p: Promise<T>, signal: AbortSignal | undefined): Promise<T> {
  if (!signal) return p;
  throwIfAborted(signal);
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new RltError("aborted", "the operation was aborted"));
    signal.addEventListener("abort", onAbort, { once: true });
    p.then(resolve, reject).finally(() => signal.removeEventListener("abort", onAbort));
  });
}

async function resolveManifest(spec: CheckerOptions["manifest"], base: string | undefined, f: typeof fetch): Promise<Manifest> {
  if (typeof spec !== "string" && !(spec instanceof URL) && !Array.isArray(spec)) return parseManifest(spec);
  const urls = (Array.isArray(spec) ? spec : [spec]) as readonly (string | URL)[];
  if (urls.length === 0) throw new RltError("invalid-options", "`manifest` needs at least one URL");
  const failures: string[] = [];
  for (const u of urls) {
    const url = absolute(String(u), base, "manifest");
    let body: unknown;
    try {
      const res = await f(url, { cache: "no-cache" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      body = await res.json();
    } catch (err) {
      failures.push(`${url}: ${messageOf(err)}`);
      continue;
    }
    return parseManifest(body);
  }
  throw new RltError("manifest-unavailable", `could not load the artifact manifest (${failures.join("; ")})`);
}

interface Pending {
  resolve: (value: CheckResult | undefined) => void;
  reject: (err: RltError) => void;
  onLayer?: (layer: LayerEvent) => void;
}

/** Runs the engine in a Web Worker. */
class WorkerTransport implements Transport {
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  private dead: RltError | null = null;

  constructor(
    private readonly worker: Worker,
    private readonly config: WorkerConfig,
    private readonly state: Store<LoadState>,
    private readonly events: Emitter<CheckerEvent>,
  ) {
    worker.addEventListener("message", (e: MessageEvent<FromWorker>) => this.receive(e.data));
    worker.addEventListener("error", (e: ErrorEvent) => {
      e.preventDefault();
      this.fail(new RltError("worker-failed", `the checker worker failed: ${e.message || "script error"}`));
    });
    worker.addEventListener("messageerror", () => this.fail(new RltError("worker-failed", "the checker worker sent an unreadable message")));
  }

  /** Reject everything pending and refuse later calls. */
  fail(err: RltError): void {
    this.dead ??= err;
    for (const p of this.pending.values()) p.reject(err);
    this.pending.clear();
  }

  private receive(msg: FromWorker): void {
    switch (msg.type) {
      case "state":
        this.state.set(msg.state);
        return;
      case "event":
        this.events.emit(msg.event);
        return;
      case "layer":
        this.pending.get(msg.id)?.onLayer?.(msg.layer);
        return;
      case "ok":
      case "result":
      case "error": {
        const p = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.type === "error") p?.reject(RltError.fromJSON(msg.error));
        else p?.resolve(msg.type === "result" ? msg.result : undefined);
      }
    }
  }

  private request<T>(build: (id: number) => ToWorker, onLayer?: (l: LayerEvent) => void): { id: number; done: Promise<T> } {
    const id = this.nextId++;
    if (this.dead) return { id, done: Promise.reject(this.dead) };
    const done = new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: CheckResult | undefined) => void, reject, ...(onLayer && { onLayer }) });
    });
    this.worker.postMessage(build(id));
    return { id, done };
  }

  init(): Promise<void> {
    return this.request<void>((id) => ({ type: "init", id, config: this.config })).done;
  }

  load(language: string, plan: LoadPlan | undefined, rebuild: boolean, onLayer: (l: LayerEvent) => void, signal?: AbortSignal): Promise<void> {
    throwIfAborted(signal);
    const { id, done } = this.request<void>(
      (i) => ({ type: "load", id: i, language, rebuild, ...(plan && { plan }) }),
      onLayer,
    );
    signal?.addEventListener("abort", () => this.worker.postMessage({ type: "cancel", target: id } satisfies ToWorker), { once: true });
    return done;
  }

  check(text: string, level: Level, signal?: AbortSignal): Promise<CheckResult> {
    throwIfAborted(signal);
    return abortable(this.request<CheckResult>((id) => ({ type: "check", id, text, level })).done, signal);
  }

  clearCache(language?: string): Promise<void> {
    return this.request<void>((id) => ({ type: "clear-cache", id, ...(language !== undefined && { language }) })).done;
  }

  dispose(): void {
    this.fail(new RltError("disposed", "the checker has been disposed"));
    this.worker.terminate();
  }
}

function isInline(option: CheckerOptions["worker"]): option is InlineRunner {
  return typeof option === "object";
}

/** Start the engine where `option` says; validated before anything is fetched. */
function startTransport(
  option: CheckerOptions["worker"],
  config: WorkerConfig,
  customFetch: typeof fetch | undefined,
  state: Store<LoadState>,
  events: Emitter<CheckerEvent>,
): Transport {
  if (isInline(option)) return option.start({ ...config, ...(customFetch && { fetch: customFetch }) }, state, events);
  let worker: Worker;
  try {
    worker =
      typeof option === "function"
        ? option()
        : new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
  } catch (err) {
    throw new RltError("worker-failed", `could not start the checker worker: ${messageOf(err)}`, { cause: err });
  }
  return new WorkerTransport(worker, config, state, events);
}

function validateLanguages(manifest: Manifest, languages: readonly string[] | undefined): readonly string[] | null {
  if (languages === undefined) return null;
  const unknown = languages.filter((c) => !Object.hasOwn(manifest.languages, c));
  if (unknown.length > 0) {
    throw new RltError("unknown-language", `not in the manifest: ${unknown.map((c) => JSON.stringify(c)).join(", ")}`);
  }
  return [...languages];
}

/**
 * Why the checker cannot start. Browsers hide WebCrypto outside a secure context (a page on plain
 * `http:` from anywhere but localhost), the usual cause when only it is missing, so say so.
 */
function unsupportedMessage(missing: readonly Feature[]): string {
  const lacks = `this environment lacks ${missing.join(", ")}`;
  // `typeof` first: Node and some worker hosts do not define `isSecureContext` at all.
  const insecure = typeof isSecureContext === "boolean" && !isSecureContext;
  return insecure && missing.includes("WebCrypto")
    ? `${lacks}: browsers only provide it on pages served over https or from localhost`
    : lacks;
}

/**
 * Start a checker: check the environment, fetch and validate the manifest, start the worker and
 * load the wasm module.
 *
 * @throws {RltError} `unsupported`, `invalid-options`, `manifest-unavailable`, `manifest-invalid`,
 *   `unknown-language`, `worker-failed` or `wasm-load-failed`.
 */
export async function createChecker(options: CheckerOptions): Promise<Checker> {
  const support = detectSupport();
  if (!support.supported) {
    throw new RltError("unsupported", unsupportedMessage(support.missing));
  }
  const runner = options.worker ?? "auto";
  if (options.fetch && !isInline(runner)) {
    throw new RltError("invalid-options", "a custom `fetch` only works with `worker: inline`");
  }
  if (runner === "auto" && typeof Worker === "undefined") {
    throw new RltError(
      "unsupported",
      "this environment has no Web Worker; pass `worker: inline` from `rusty-lang-tool/inline` to run on this thread",
    );
  }
  const base = (globalThis as { location?: { href: string } }).location?.href;
  const f = options.fetch ?? fetch.bind(globalThis);
  const sources = normalizeSources(options.sources, base);
  const plan = planOf(options.track) ?? TRACKS.reliable;
  const wasm = typeof options.wasm === "string" || options.wasm instanceof URL ? absolute(String(options.wasm), base, "wasm") : options.wasm;
  const manifest = await resolveManifest(options.manifest, base, f);
  const config: WorkerConfig = {
    manifest,
    sources,
    languages: validateLanguages(manifest, options.languages),
    plan,
    wasm,
    cacheName: options.cache === false ? null : (options.cache ?? DEFAULTS.cache),
    maxLiveCheckers: positiveInt("maxLiveCheckers", options.maxLiveCheckers, DEFAULTS.maxLiveCheckers),
    maxTextLength: positiveInt("maxTextLength", options.maxTextLength, DEFAULTS.maxTextLength),
    attempts: positiveInt("attempts", options.attempts, DEFAULTS.attempts),
  };

  const state = new Store<LoadState>({ kind: "idle" });
  const events = new Emitter<CheckerEvent>();
  const transport = startTransport(runner, config, options.fetch, state, events);
  try {
    await transport.init();
  } catch (err) {
    transport.dispose();
    throw toRltError(err, "worker-failed");
  }

  if (options.persistStorage) {
    // Window-only API: a worker cannot ask. Best-effort; a refusal only means the cache may be evicted.
    void navigator.storage?.persist?.().catch(() => false);
  }

  return new CheckerHandle(manifest, config, transport, state, events);
}

class CheckerHandle implements Checker {
  readonly languages: readonly LanguageInfo[];
  private active: string | null = null;
  private disposed = false;

  constructor(
    readonly manifest: Manifest,
    private readonly config: WorkerConfig,
    private readonly transport: Transport,
    readonly state: Store<LoadState>,
    readonly events: Emitter<CheckerEvent>,
  ) {
    const allowed = config.languages;
    this.languages = languagesOf(manifest).filter((l) => !allowed || allowed.includes(l.code));
  }

  get language(): string | null {
    return this.active;
  }

  private ensureLive(): void {
    if (this.disposed) throw new RltError("disposed", "the checker has been disposed");
  }

  async load(language: string, options: LoadOptions = {}): Promise<void> {
    this.ensureLive();
    if (this.languages.every((l) => l.code !== language)) {
      throw new RltError("unknown-language", `language ${JSON.stringify(language)} is not available here`);
    }
    let first = true;
    const onLayer = (layer: LayerEvent) => {
      if (first) {
        first = false;
        this.active = language;
      }
      options.onLayer?.(layer);
    };
    try {
      await this.transport.load(language, planOf(options.track), options.rebuild ?? false, onLayer, options.signal);
    } catch (err) {
      throw toRltError(err, "artifact-unavailable");
    }
  }

  async check(text: string, options: CheckOptions = {}): Promise<CheckResult> {
    this.ensureLive();
    assertCheckable(text, this.config.maxTextLength);
    const level = levelOf(options.level);
    try {
      return await this.transport.check(text, level, options.signal);
    } catch (err) {
      throw toRltError(err, isAbort(err) ? "aborted" : "check-failed");
    }
  }

  clearCache(language?: string): Promise<void> {
    this.ensureLive();
    return this.transport.clearCache(language);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.transport.dispose();
    this.events.clear();
  }
}
