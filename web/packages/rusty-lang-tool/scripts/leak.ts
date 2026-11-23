// Memory-leak test for the package, on this thread with the real wasm and the staged English
// artifacts. A leak (a checker or result not freed) shows as memory that keeps growing; a healthy run
// grows while the wasm allocator warms up and then stays flat.
//
//   node --expose-gc scripts/leak.ts      (after `pnpm run build` and `pnpm --prefix web run stage`)
//
// Two phases:
//   1. load/dispose: CYCLES times create a checker, load English, check a few texts, dispose.
//   2. checks: one checker, BATCHES x PER_BATCH checks over mixed ASCII and non-ASCII text.
// Each phase passes when memory grew less than LIMIT_MB over its second half (warm-up excluded).
import { readFileSync } from "node:fs";

import { createChecker } from "../dist/index.js";
import { inline } from "../dist/inline.js";
import { HOST, STATIC_DIR, stagedFetch, WASM_PATH } from "../src/test-support/staged.ts";

const CYCLES = 40;
const BATCHES = 20;
const PER_BATCH = 1000;
const LIMIT_MB = 8;
const TEXTS = [
  "I should of went their yesterday. She go to school. In 2023, they recieve teh msg.",
  "Größe, café, naïve — 😀 emoji and Ελληνικά next to a misspeling.",
];

const mb = (n: number) => n / 1_048_576;

/** The wasm module's linear memory: the package loads the same module instance, so this is its memory. */
let memory: WebAssembly.Memory | undefined;
async function wasmMemory(): Promise<WebAssembly.Memory> {
  // The glue's init returns the already-initialised exports on a second call.
  const glue = (await import("../dist/wasm/rlt_wasm.js")) as { default: () => Promise<{ memory: WebAssembly.Memory }> };
  const exports = await glue.default();
  memory ??= exports.memory;
  return memory;
}

async function sample(): Promise<{ rss: number; wasm: number }> {
  const gc = (globalThis as { gc?: () => void }).gc;
  if (!gc) throw new Error("run with node --expose-gc");
  gc();
  // The linear memory only ever grows, so a leak shows as growth that does not stop.
  const linear = await wasmMemory();
  return { rss: mb(process.memoryUsage().rss), wasm: mb(linear.buffer.byteLength) };
}

const options = {
  manifest: JSON.parse(readFileSync(`${STATIC_DIR}/web-artifacts.json`, "utf8")) as object,
  sources: [HOST],
  worker: inline,
  cache: false as const,
  wasm: readFileSync(WASM_PATH),
  fetch: stagedFetch(),
  languages: ["en"],
};

/** Growth over the second half of `xs`, in MB. */
function lateGrowth(xs: readonly { rss: number; wasm: number }[]): { rss: number; wasm: number } {
  const mid = xs[Math.floor(xs.length / 2)];
  const last = xs.at(-1);
  if (!mid || !last) throw new Error("no samples");
  return { rss: last.rss - mid.rss, wasm: last.wasm - mid.wasm };
}

function report(name: string, xs: readonly { rss: number; wasm: number }[]): boolean {
  const first = xs[0];
  const last = xs.at(-1);
  if (!first || !last) throw new Error("no samples");
  const late = lateGrowth(xs);
  const ok = late.rss < LIMIT_MB && late.wasm < LIMIT_MB;
  process.stdout.write(
    `${name}: rss ${first.rss.toFixed(1)} -> ${last.rss.toFixed(1)} MB, wasm memory ` +
      `${first.wasm.toFixed(1)} -> ${last.wasm.toFixed(1)} MB; second-half growth rss ` +
      `${late.rss.toFixed(2)} MB, wasm ${late.wasm.toFixed(2)} MB (limit ${LIMIT_MB}) ${ok ? "OK" : "FAIL"}\n`,
  );
  return ok;
}

const cycles: { rss: number; wasm: number }[] = [];
for (let i = 0; i < CYCLES; i++) {
  const c = await createChecker(options);
  await c.load("en");
  for (const t of TEXTS) await c.check(t);
  c.dispose();
  cycles.push(await sample());
}

const c = await createChecker(options);
await c.load("en");
const batches: { rss: number; wasm: number }[] = [];
for (let b = 0; b < BATCHES; b++) {
  for (let i = 0; i < PER_BATCH; i++) await c.check(TEXTS[i % TEXTS.length] ?? "");
  batches.push(await sample());
}
c.dispose();

const ok = [report(`load/dispose x${CYCLES}`, cycles), report(`checks x${BATCHES * PER_BATCH}`, batches)].every(Boolean);
process.exitCode = ok ? 0 : 1;
