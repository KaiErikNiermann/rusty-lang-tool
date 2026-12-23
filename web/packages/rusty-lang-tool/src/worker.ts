// Worker entry: runs an `Engine` off the main thread. Wasm instantiation, artifact download and
// verification, the artifact deserialisation in `with_native*` and every check run here, so a page
// never freezes on a 100 MB language or a long text.

import { RltError, toRltError } from "./errors.js";
import { Engine } from "./engine.js";
import type { FromWorker, ToWorker } from "./protocol.js";

/** The parts of `DedicatedWorkerGlobalScope` used here (the WebWorker lib conflicts with DOM's). */
interface WorkerScope {
  postMessage(message: FromWorker): void;
  addEventListener(type: "message", listener: (event: MessageEvent<ToWorker>) => void): void;
}

const scope = globalThis as unknown as WorkerScope;
let engine: Engine | null = null;
/** Abort controllers of in-flight loads, by request id. */
const loads = new Map<number, AbortController>();

const post = (msg: FromWorker) => scope.postMessage(msg);
const fail = (id: number, err: unknown) =>
  post({ type: "error", id, error: toRltError(err, "worker-failed").toJSON() });

function live(): Engine {
  if (!engine) throw new RltError("worker-failed", "the worker was not initialised");
  return engine;
}

async function handle(msg: ToWorker): Promise<void> {
  switch (msg.type) {
    case "init": {
      engine = await Engine.create(msg.config);
      engine.state.subscribe((state) => post({ type: "state", state }));
      engine.events.subscribe((event) => post({ type: "event", event }));
      post({ type: "ok", id: msg.id });
      return;
    }
    case "load": {
      const ctl = new AbortController();
      loads.set(msg.id, ctl);
      try {
        await live().load(msg.language, {
          signal: ctl.signal,
          rebuild: msg.rebuild,
          onLayer: (layer) => post({ type: "layer", id: msg.id, layer }),
          ...(msg.plan && { plan: msg.plan }),
        });
      } finally {
        loads.delete(msg.id);
      }
      post({ type: "ok", id: msg.id });
      return;
    }
    case "check": {
      post({ type: "result", id: msg.id, result: live().check(msg.text, msg.level) });
      return;
    }
    case "clear-cache": {
      await live().clearCache(msg.language);
      post({ type: "ok", id: msg.id });
      return;
    }
    case "cancel": {
      loads.get(msg.target)?.abort();
      return;
    }
  }
}

scope.addEventListener("message", (event) => {
  const msg = event.data;
  handle(msg).catch((err: unknown) => {
    if (msg.type !== "cancel") fail(msg.id, err);
  });
});
