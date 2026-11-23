// Builds the fixture pages with Vite into .out/vite (served by serve.mjs).
import { fileURLToPath } from "node:url";

import { defineConfig } from "vite";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));

export default defineConfig({
  root: here("fixture"),
  base: "./",
  logLevel: "warn",
  build: {
    outDir: here(".out/vite"),
    emptyOutDir: true,
    rollupOptions: { input: { index: here("fixture/index.html"), monaco: here("fixture/monaco.html") } },
  },
  worker: { format: "es" },
});
