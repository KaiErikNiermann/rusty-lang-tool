// The demo's staged artifacts (`web/static/`, written by `pnpm --prefix web run stage`) served from
// disk, for the wasm integration tests and the leak test. Node's `fetch` cannot read `file:` URLs.
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

/** `web/static/`, where the demo stages `web-artifacts.json` and `artifacts/`. */
export const STATIC_DIR = path.resolve(here, "../../../../static");
/** The package's copy of the wasm module (`pnpm run wasm`). */
export const WASM_PATH = path.resolve(here, "../wasm/rlt_wasm_bg.wasm");
/** The made-up host the staged files are served under. */
export const HOST = "https://artifacts.test/";

/** A `fetch` serving `STATIC_DIR/artifacts/` under `host`, with optional per-asset overrides (`null`: 503). */
export function stagedFetch(
  host: string = HOST,
  override: (asset: string, body: Uint8Array) => Uint8Array | null = (_a, b) => b,
): typeof fetch {
  return (async (input: RequestInfo | URL) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    const asset = url.pathname.split("/").pop() ?? "";
    const file = path.join(STATIC_DIR, "artifacts", asset);
    if (!url.href.startsWith(host) || !existsSync(file)) return new Response("missing", { status: 404 });
    const body = override(asset, new Uint8Array(readFileSync(file)));
    return body ? new Response(new Uint8Array(body)) : new Response("gone", { status: 503 });
  }) as typeof fetch;
}
