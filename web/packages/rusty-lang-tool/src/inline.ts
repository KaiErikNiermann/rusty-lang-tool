// `rusty-lang-tool/inline`: run the engine on the calling thread, as `createChecker({ worker: inline })`.
//
// A separate entry so that a page using the worker never references the engine, and its bundler never
// emits a second copy of the `.wasm` for the main thread. Use it in Node, tests, or a worker of your own.

import { Engine, type EngineConfig } from "./engine.js";
import { RltError, throwIfAborted } from "./errors.js";
import type { Emitter, Store } from "./observable.js";
import type { InlineRunner, Transport } from "./protocol.js";
import type { CheckResult, CheckerEvent, LayerEvent, Level, LoadPlan, LoadState } from "./types.js";

/** Runs the engine on this thread. */
class InlineTransport implements Transport {
  private engine: Engine | null = null;

  constructor(
    private readonly config: EngineConfig,
    private readonly state: Store<LoadState>,
    private readonly events: Emitter<CheckerEvent>,
  ) {}

  private get live(): Engine {
    if (!this.engine) throw new RltError("disposed", "the checker has been disposed");
    return this.engine;
  }

  async init(): Promise<void> {
    this.engine = await Engine.create(this.config);
    this.engine.state.subscribe((s) => this.state.set(s));
    this.engine.events.subscribe((e) => this.events.emit(e));
  }

  load(language: string, plan: LoadPlan | undefined, rebuild: boolean, onLayer: (l: LayerEvent) => void, signal?: AbortSignal): Promise<void> {
    return this.live.load(language, { rebuild, onLayer, ...(signal && { signal }), ...(plan && { plan }) });
  }

  async check(text: string, level: Level, signal?: AbortSignal): Promise<CheckResult> {
    throwIfAborted(signal);
    return this.live.check(text, level);
  }

  clearCache(language?: string): Promise<void> {
    return this.live.clearCache(language);
  }

  dispose(): void {
    this.engine?.dispose();
    this.engine = null;
  }
}

/** Pass as `worker` to {@link createChecker} to run the engine on this thread. */
export const inline: InlineRunner = {
  kind: "inline",
  start: (config, state, events) => new InlineTransport(config, state, events),
};
