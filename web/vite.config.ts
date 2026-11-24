import adapter from "@sveltejs/adapter-static";
import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

import { sveltekit } from "@sveltejs/kit/vite";
import basicSsl from "@vitejs/plugin-basic-ssl";
import tailwindcss from "@tailwindcss/vite";
import type { Root } from "hast";
import { escapeSvelte, mdsvex, type MdsvexOptions } from "mdsvex";
import rehypeSlug from "rehype-slug";
import { visit } from "unist-util-visit";
import { defineConfig, type Connect, type Plugin } from "vite";

import { highlight } from "./highlight.ts";

const ARTIFACTS_DIR = fileURLToPath(new URL("static/artifacts", import.meta.url));

// The language artifacts are compressed *content* we decompress in JS (gzip via DecompressionStream,
// brotli via our wasm) — they must reach the browser verbatim. But Vite's dev/preview static server
// treats a `.gz`/`.br` file as transport-compressed and sends `Content-Encoding: gzip`/`br`, so the
// browser transparently re-inflates it and the bytes the fetch sees no longer match the manifest's
// SHA-256 (→ "integrity mismatch"). This middleware serves `/artifacts/*.{gz,br}` as raw octet-stream
// with no Content-Encoding. Production is unaffected (the artifacts come from a GitHub Release, which
// already serves them verbatim).
function rawArtifacts(): Plugin {
  const handler: Connect.NextHandleFunction = (req, res, next) => {
    const path = (req.url ?? "").split("?", 1)[0] ?? "";
    const marker = "/artifacts/";
    const at = path.indexOf(marker);
    if (at === -1 || !(path.endsWith(".gz") || path.endsWith(".br"))) return next();
    const name = path.slice(at + marker.length);
    if (name.includes("/")) return next(); // flat dir only; no traversal
    readFile(`${ARTIFACTS_DIR}/${name}`).then(
      (buf) => {
        res.setHeader("Content-Type", "application/octet-stream");
        res.setHeader("Content-Length", buf.length);
        res.end(buf);
      },
      () => next(),
    );
  };
  return {
    name: "rlt-raw-artifacts",
    configureServer: (server) => void server.middlewares.use(handler),
    configurePreviewServer: (server) => void server.middlewares.use(handler),
  };
}

// GitHub Pages serves a project site under /<repo>/. The deploy workflow passes BASE_PATH; locally
// it's empty (root). All asset/fetch URLs route through `resolve` from "$app/paths".
const base: "" | `/${string}` = process.env.BASE_PATH
  ? `/${process.env.BASE_PATH.replace(/^\/+/, "")}`
  : "";

/**
 * Markdown links are written from the site root (`/docs/using/installing`); this puts the base path in
 * front, so they work under `/<repo>/` on Pages. The prerender crawl fails the build on any that break.
 */
function prefixLinks(tree: Root): void {
  visit(tree, "element", (node) => {
    const href = node.properties["href"];
    if (typeof href === "string" && /^\/(?!\/)/.test(href)) {
      node.properties["href"] = `${base}${href}`;
    }
  });
}

/**
 * Puts each table in a box that scrolls sideways on its own, so a table wider than a phone does not
 * make the whole page scroll. The table keeps `display: table` (and its semantics).
 */
function wrapTables(tree: Root): void {
  visit(tree, "element", (node, index, parent) => {
    if (!parent || index === undefined || node.tagName !== "table") return;
    parent.children[index] = {
      type: "element",
      tagName: "div",
      properties: { className: ["table-scroll"] },
      children: [node],
    };
    return "skip";
  });
}

const mdsvexOptions: MdsvexOptions = {
  extensions: [".md"],
  highlight: {
    highlighter: async (code, lang) => `{@html \`${escapeSvelte(await highlight(code, lang))}\`}`,
  },
  rehypePlugins: [rehypeSlug, () => prefixLinks, () => wrapTables],
};

// `DEV_HTTPS=1` serves the dev server over https with a self-signed certificate (`just web-dev-lan`).
// Browsers provide WebCrypto, which the checker needs to verify its downloads, only on https or
// localhost, so a phone opening the dev server by LAN address needs this. The browser warns about
// the certificate once.
const devHttps = process.env.DEV_HTTPS === "1";

export default defineConfig({
  plugins: [
    ...(devHttps ? [basicSsl({ name: "rusty-lang-tool-dev" })] : []),
    rawArtifacts(),
    tailwindcss(),
    sveltekit({
      extensions: [".svelte", ".md"],
      preprocess: [vitePreprocess(), mdsvex(mdsvexOptions)],
      // Fully static (no server). 404 fallback so the SPA route resolves under any path.
      adapter: adapter({ fallback: "404.html", strict: true }),
      paths: { base },
      // The docs are prerendered to real HTML and the crawl fails the build on a broken link or
      // #fragment; the demo route alone is client-only (WASM + Monaco), see routes/demo/+page.ts.
      prerender: { entries: ["*"], handleHttpError: "fail", handleMissingId: "fail" },
    }),
  ],
  // `rusty-lang-tool` is a workspace package, so Vite serves it as source rather than pre-bundling
  // it; that keeps its `new URL("./worker.js" | "./wasm/rlt_wasm_bg.wasm", import.meta.url)`
  // references intact. Excluding it says so explicitly, should it ever come from the registry.
  optimizeDeps: { exclude: ["rusty-lang-tool"] },
  // The workspace package sits outside the paths Vite serves by default; without this its worker
  // script is refused with 403. (A copy installed from the registry lives in node_modules, which is
  // allowed already.)
  // The benchmarks page reads its numbers from ../bench/results at build time (lib/benchmarks).
  server: { fs: { allow: ["packages", "../bench/results"] } },
  // The library's worker dynamically imports the wasm-pack glue (code-splitting), so it must be bundled
  // as an ES module — Vite's default IIFE worker format can't code-split.
  worker: { format: "es" },
});
