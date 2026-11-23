// Builds the core fixture page with webpack 5 into .out/webpack (served by serve.mjs), to check that
// the package's `new Worker(new URL(...))` and `new URL("./wasm/...")` references work there too.
import { copyFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const outDir = here(".out/webpack");

export default {
  mode: "production",
  devtool: false,
  entry: here("fixture/core.js"),
  output: { path: outDir, filename: "core.js", publicPath: "auto", clean: true },
  plugins: [
    {
      apply(compiler) {
        compiler.hooks.afterEmit.tap("copy-html", () => {
          mkdirSync(outDir, { recursive: true });
          copyFileSync(here("fixture/index.html"), `${outDir}/index.html`);
        });
      },
    },
  ],
};
