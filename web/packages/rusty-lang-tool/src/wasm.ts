import { RltError, messageOf } from "./errors.js";
import type * as Glue from "./wasm/rlt_wasm.js";

/** Where to load `rlt_wasm_bg.wasm` from: a URL, or its bytes / compiled module. */
export type WasmInput = string | URL | BufferSource | WebAssembly.Module;

export type WasmModule = typeof Glue;

let loaded: Promise<WasmModule> | null = null;

/**
 * Load and instantiate the wasm module once per thread.
 *
 * Without `input`, the `.wasm` shipped next to this file is used; writing the `new URL(…,
 * import.meta.url)` here is what lets bundlers find and emit it.
 *
 * @throws {RltError} `wasm-load-failed` when the module cannot be fetched or instantiated.
 */
export function loadWasm(input?: WasmInput): Promise<WasmModule> {
  loaded ??= (async () => {
    try {
      const glue = await import("./wasm/rlt_wasm.js");
      await glue.default({ module_or_path: input ?? new URL("./wasm/rlt_wasm_bg.wasm", import.meta.url) });
      return glue;
    } catch (err) {
      loaded = null; // let a later call try again
      throw new RltError("wasm-load-failed", `could not load the checker's WebAssembly module: ${messageOf(err)}`, {
        cause: err,
      });
    }
  })();
  return loaded;
}
