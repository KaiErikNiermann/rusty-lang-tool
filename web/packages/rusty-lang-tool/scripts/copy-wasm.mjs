// Copy the wasm-pack output (`crates/rlt-wasm/pkg`, built with `--target web`) into the package.
//
//   node scripts/copy-wasm.mjs          -> src/wasm/  (so `tsc` resolves the glue and its types)
//   node scripts/copy-wasm.mjs --dist   -> dist/wasm/ (tsc does not copy .js/.wasm inputs)
//
// Build the pkg first with `pnpm --prefix web run wasm` (or `just wasm`).
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const pkgDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const wasmPkg = path.resolve(pkgDir, "../../../crates/rlt-wasm/pkg");
const dest = path.join(pkgDir, process.argv.includes("--dist") ? "dist/wasm" : "src/wasm");
const files = ["rlt_wasm.js", "rlt_wasm.d.ts", "rlt_wasm_bg.wasm", "rlt_wasm_bg.wasm.d.ts"];

const missing = files.filter((f) => !existsSync(path.join(wasmPkg, f)));
if (missing.length > 0) {
  console.error(
    `[copy-wasm] ${wasmPkg} lacks ${missing.join(", ")}.\n` +
      "  Build it first: pnpm --prefix web run wasm",
  );
  process.exit(1);
}
mkdirSync(dest, { recursive: true });
for (const f of files) copyFileSync(path.join(wasmPkg, f), path.join(dest, f));
console.log(`[copy-wasm] ${files.length} files -> ${path.relative(pkgDir, dest)}/`);
