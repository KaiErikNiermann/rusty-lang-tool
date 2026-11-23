import type { SerializedError } from "./errors.js";
import type { EngineConfig } from "./engine.js";
import type { CheckResult, CheckerEvent, LayerEvent, LoadPlan, LoadState } from "./types.js";

/** The engine configuration as sent to the worker: without the callbacks a worker cannot receive. */
export type WorkerConfig = Omit<EngineConfig, "fetch" | "backoffMs">;

/** Messages to the worker. `id` pairs a request with its reply. */
export type ToWorker =
  | { type: "init"; id: number; config: WorkerConfig }
  | { type: "load"; id: number; language: string; rebuild: boolean; plan?: LoadPlan }
  | { type: "check"; id: number; text: string }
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
