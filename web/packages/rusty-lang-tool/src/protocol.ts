import type { SerializedError } from "./errors.js";
import type { EngineConfig } from "./engine.js";
import type { Emitter, Store } from "./observable.js";
import type { CheckResult, CheckerEvent, LayerEvent, Level, LoadPlan, LoadState } from "./types.js";

/** The engine configuration as sent to the worker: without the callbacks a worker cannot receive. */
export type WorkerConfig = Omit<EngineConfig, "fetch" | "backoffMs">;

/** Messages to the worker. `id` pairs a request with its reply. */
export type ToWorker =
  | { type: "init"; id: number; config: WorkerConfig }
  | { type: "load"; id: number; language: string; rebuild: boolean; plan?: LoadPlan }
  | { type: "check"; id: number; text: string; level: Level }
  | { type: "clear-cache"; id: number; language?: string }
  | { type: "cancel"; target: number };

/** Messages from the worker. */
export type FromWorker =
  | { type: "ok"; id: number }
  | { type: "result"; id: number; result: CheckResult }
  | { type: "error"; id: number; error: SerializedError }
  | { type: "layer"; id: number; layer: LayerEvent }
  | { type: "state"; state: LoadState }
  | { type: "event"; event: CheckerEvent };

/** What the public `Checker` drives: the engine behind a worker, or on this thread. */
export interface Transport {
  init(): Promise<void>;
  load(
    language: string,
    plan: LoadPlan | undefined,
    rebuild: boolean,
    onLayer: (l: LayerEvent) => void,
    signal?: AbortSignal,
  ): Promise<void>;
  check(text: string, level: Level, signal?: AbortSignal): Promise<CheckResult>;
  clearCache(language?: string): Promise<void>;
  dispose(): void;
}

/** Runs the engine on the calling thread; the one instance is `inline` from `rusty-lang-tool/inline`. */
export interface InlineRunner {
  readonly kind: "inline";
  start(config: EngineConfig, state: Store<LoadState>, events: Emitter<CheckerEvent>): Transport;
}
