// The checker itself, on whichever thread runs it: owns the wasm module, the artifact store and a
// small pool of built checkers. The worker wraps one of these; `worker: false` uses one directly.

import { assertCheckable, RltError, messageOf, throwIfAborted, toRltError } from "./errors.js";
import type { LanguageEntry, Manifest } from "./manifest.js";
import { Emitter, Store } from "./observable.js";
import { toDiagnostics, type EngineDiagnostic } from "./spans.js";
import { ArtifactStore, type LanguageBytes } from "./store.js";
import type { ArtifactSource } from "./sources.js";
import type { CheckResult, CheckerEvent, LayerEvent, Level, LoadPlan, LoadState } from "./types.js";
import { loadWasm, type WasmInput, type WasmModule } from "./wasm.js";

import type { RltChecker } from "./wasm/rlt_wasm.js";

/** Everything the engine is configured with; structured-cloneable apart from `fetch`. */
export interface EngineConfig {
  manifest: Manifest;
  sources: readonly ArtifactSource[];
  /** Allowed language codes, or `null` for every language in the manifest. */
  languages: readonly string[] | null;
  plan: LoadPlan;
  wasm: WasmInput | undefined;
  cacheName: string | null;
  maxLiveCheckers: number;
  maxTextLength: number;
  attempts: number;
  /** Only on the calling thread; a worker always uses its global `fetch`. */
  fetch?: typeof fetch;
  backoffMs?: (round: number) => number;
}

/** Options of one load. */
export interface LoadRequest {
  signal?: AbortSignal;
  onLayer?: (layer: LayerEvent) => void;
  /** Build again even if the language is already in the pool (after a track change). */
  rebuild?: boolean;
  /** Override the configured plan for this load. */
  plan?: LoadPlan;
}

/** Build-time failures of `with_native*` (a JS string from wasm-bindgen) become `artifact-invalid`. */
function build<T>(code: string, f: () => T): T {
  try {
    return f();
  } catch (err) {
    throw new RltError("artifact-invalid", `the ${code} artifacts were rejected by the engine: ${messageOf(err)}`, {
      cause: err,
    });
  }
}

export class Engine {
  readonly state = new Store<LoadState>({ kind: "idle" });
  readonly events = new Emitter<CheckerEvent>();
  private readonly store: ArtifactStore;
  /** Insertion order is least-recently-used first. `complete` is false while a staged load is partway. */
  private readonly pool = new Map<string, { checker: RltChecker; complete: boolean }>();
  private active: string | null = null;
  private current: AbortController | null = null;
  private disposed = false;

  private constructor(
    private readonly cfg: EngineConfig,
    private readonly wasm: WasmModule,
  ) {
    const brotli = async (bytes: Uint8Array) => wasm.brotli_decompress(bytes);
    this.store = new ArtifactStore({
      manifest: cfg.manifest,
      sources: cfg.sources,
      attempts: cfg.attempts,
      cacheName: cfg.cacheName,
      fetch: cfg.fetch ?? fetch.bind(globalThis),
      brotli,
      state: this.state,
      events: this.events,
      ...(cfg.backoffMs && { backoffMs: cfg.backoffMs }),
    });
  }

  /** Load the wasm module and set up the store. */
  static async create(cfg: EngineConfig): Promise<Engine> {
    const engine = new Engine(cfg, await loadWasm(cfg.wasm));
    // Best-effort: a cache that cannot be cleaned only wastes space, so report it and go on.
    engine.store.collectGarbage().catch((err: unknown) => {
      engine.events.emit({ type: "cache-unavailable", message: `cleaning the cache failed: ${messageOf(err)}` });
    });
    return engine;
  }

  get language(): string | null {
    return this.active;
  }

  private entry(code: string): LanguageEntry {
    const lang = this.cfg.manifest.languages[code];
    if (!lang || (this.cfg.languages && !this.cfg.languages.includes(code))) {
      throw new RltError("unknown-language", `language ${JSON.stringify(code)} is not available here`);
    }
    return lang;
  }

  private ensureLive(): void {
    if (this.disposed) throw new RltError("disposed", "the checker has been disposed");
  }

  /**
   * Download and build `code`, and make it the active language. A newer call aborts this one. A
   * build the engine rejects evicts the cached files and is tried once more from a fresh download.
   */
  async load(code: string, req: LoadRequest = {}): Promise<void> {
    this.ensureLive();
    const lang = this.entry(code);
    this.current?.abort();
    const ctl = new AbortController();
    this.current = ctl;
    const signal = req.signal ? AbortSignal.any([req.signal, ctl.signal]) : ctl.signal;
    const onLayer = (layer: LayerEvent) => {
      req.onLayer?.(layer);
      this.events.emit({ type: "layer", language: code, layer });
    };

    const pooled = this.pool.get(code);
    if (pooled?.complete && !req.rebuild) {
      this.pool.delete(code);
      this.pool.set(code, pooled);
      this.active = code;
      this.state.set({ kind: "ready", language: code, label: lang.label });
      onLayer("all");
      return;
    }

    const plan = req.plan ?? this.cfg.plan;
    try {
      try {
        await this.build(code, lang, plan, signal, onLayer);
      } catch (err) {
        if (!(err instanceof RltError && err.code === "artifact-invalid")) throw err;
        await this.store.evictLanguage(code);
        await this.build(code, lang, plan, signal, onLayer);
      }
      throwIfAborted(signal);
      const built = this.pool.get(code);
      if (built) built.complete = true;
      this.state.set({ kind: "ready", language: code, label: lang.label });
    } catch (err) {
      ctl.abort(); // stop downloads a staged load still has running
      const e = this.disposed
        ? new RltError("disposed", "the checker was disposed during the load")
        : toRltError(err, "artifact-unavailable");
      if (e.code !== "aborted" && e.code !== "disposed") {
        this.state.set({ kind: "error", language: code, code: e.code, message: e.message, retryable: e.retryable });
      }
      throw e;
    } finally {
      if (this.current === ctl) this.current = null;
    }
  }

  private async build(
    code: string,
    lang: LanguageEntry,
    plan: LoadPlan,
    signal: AbortSignal,
    onLayer: (layer: LayerEvent) => void,
  ): Promise<void> {
    const W = this.wasm.RltChecker;
    const building = () => this.state.set({ kind: "building", language: code, label: lang.label });
    if (!plan.staged) {
      const b: LanguageBytes = await this.store.all(code, plan.codec, signal);
      throwIfAborted(signal);
      building();
      this.install(
        code,
        build(code, () =>
          b.confusion.length > 0
            ? W.with_native_confusion(
                code,
                b.segmentSrx,
                b.tagger,
                b.disambig,
                b.grammar,
                b.synth,
                b.compoundRule,
                b.confusion,
              )
            : W.with_native(code, b.segmentSrx, b.tagger, b.disambig, b.grammar, b.synth, b.compoundRule),
        ),
      );
      onLayer("all");
      return;
    }

    const f = this.store.staged(code, plan.codec, signal);
    const [srx, tagger, disambig] = await Promise.all([f.srx, f.tagger, f.disambig]);
    throwIfAborted(signal);
    this.install(code, build(code, () => W.with_native_spelling(code, srx, tagger, disambig)));
    onLayer("spelling");

    const [grammar, synth, compoundRule] = await Promise.all([f.grammar, f.synth, f.compoundRule]);
    throwIfAborted(signal);
    this.install(code, build(code, () => W.with_native(code, srx, tagger, disambig, grammar, synth, compoundRule)));
    onLayer("grammar");

    if (!lang.files["confusion.rkyv"]) return;
    const confusion = await f.confusion;
    throwIfAborted(signal);
    this.install(
      code,
      build(code, () => W.with_native_confusion(code, srx, tagger, disambig, grammar, synth, compoundRule, confusion)),
    );
    onLayer("confusion");
  }

  /** Pool `checker` as the active one, free what it replaces, and trim the pool. */
  private install(code: string, checker: RltChecker): void {
    const prev = this.pool.get(code)?.checker;
    this.pool.delete(code);
    this.pool.set(code, { checker, complete: false });
    this.active = code;
    if (prev && prev !== checker) prev.free();
    while (this.pool.size > this.cfg.maxLiveCheckers) {
      const oldest = this.pool.keys().next().value;
      if (oldest === undefined || oldest === code) break;
      this.pool.get(oldest)?.checker.free();
      this.pool.delete(oldest);
    }
  }

  /** Check `text` with the active language at `level`. */
  check(text: string, level: Level): CheckResult {
    this.ensureLive();
    assertCheckable(text, this.cfg.maxTextLength);
    const checker = this.active ? this.pool.get(this.active)?.checker : undefined;
    if (!checker || !this.active) throw new RltError("not-loaded", "load a language before checking");
    let raw: EngineDiagnostic[];
    try {
      raw = checker.check(text, level === "picky") as EngineDiagnostic[];
    } catch (err) {
      throw new RltError("check-failed", `the engine failed on this text: ${messageOf(err)}`, { cause: err });
    }
    return { text, language: this.active, diagnostics: toDiagnostics(text, raw) };
  }

  /** Drop the cached files of `code`, or of every language. */
  async clearCache(code?: string): Promise<void> {
    if (code !== undefined) this.entry(code);
    const codes = code === undefined ? Object.keys(this.cfg.manifest.languages) : [code];
    await Promise.all(codes.map((c) => this.store.evictLanguage(c)));
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.current?.abort();
    for (const { checker } of this.pool.values()) checker.free();
    this.pool.clear();
    this.active = null;
    this.events.clear();
  }
}

