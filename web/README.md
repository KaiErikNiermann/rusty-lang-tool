# rlt web demo and docs site

A fully client-side grammar + spell checker: pick a language, the page fetches that language's compiled
artifacts once (verified + cached locally), and the WASM engine checks your text in a Monaco editor with
inline squiggles and quick-fixes. No login, no server, no telemetry.

## Architecture

The checker itself lives in the `rusty-lang-tool` package (`packages/rusty-lang-tool/`, a pnpm
workspace member); this app is one consumer of it. The package's API, hosting model and error codes
are described on the docs site's web library page (`src/routes/docs/using/web-library/+page.md`).

- **`createChecker`** (package) — fetches and validates the integrity manifest, starts the checker in
  a **Web Worker** and loads the wasm module there. Artifact download, SHA-256 verification against
  the manifest, decompression (gzip natively, brotli in wasm), Cache Storage and every `check()` run
  off the main thread, so the page never freezes on a 100 MB-language load or a large-input check.
- **`attachChecker`** (`rusty-lang-tool/monaco`) — re-checks the editor after edits, sets the
  markers, registers the quick fixes and re-checks as each layer comes online. The findings panel
  uses the same binding (`applySuggestion`, `applyAll`, `reveal`).
- **Ranges** — the engine reports UTF-8 byte offsets; the package converts them to UTF-16 once, in
  the worker, so every diagnostic's `range` indexes the checked text directly.
- **Root of trust** — `web-artifacts.json` (emitted by `cargo xtask web-manifest`) records the
  SHA-256 and sizes of every compressed artifact. It is baked into the deployed site, next to the
  artifacts copied from the GitHub Release.

## The docs site

The app is also the documentation site: the docs pages are mdsvex Markdown under `src/routes/docs/`,
the demo is the page at `/demo`, and the landing page is the docs introduction. Every page is listed
once in `src/lib/nav.ts`, which feeds the sidebar, the previous/next links and the search palette (a
ninja-keys palette over `/search.json`, built at build time from the nav and the pages' headings). A page's
title comes from the nav, so a page's Markdown starts with its body; a nav entry with a `task` is a
stub and shows an under-construction notice naming that task. Styles are Tailwind 4 with the tokens in
`src/styles/tokens.css`; `pnpm run lint` runs ESLint (with `@eslint/css` over `src/styles/`) and
stylelint, and `just web-semgrep` runs the principled-CSS semgrep rules over the docs' own markup.

## Run it locally

The language `.rkyv` artifacts must be built once (they're large + gitignored):

```bash
cargo xtask fetch-lt
for c in $(cargo run -q -p xtask -- lang-codes); do cargo run -p xtask -- build-lang --lang $c; done
```

Then just run the dev server — `predev` wasm-packs the checker **and** stages the artifacts + integrity
manifest into `static/` automatically (no manual copying):

```bash
cd web
pnpm install
pnpm run dev          # http://localhost:5173
```

By default dev stages only **English** (gzipping all 7 languages at best compression takes minutes). To
test other languages, stage them explicitly, then reload:

```bash
pnpm run stage:all                       # all built languages
RLT_WEB_LANGS=en,de,fr pnpm run stage    # or an explicit subset
```

Staging is incremental (an unchanged artifact is not re-gzipped) and idempotent, so re-running is cheap.
For production the Pages build copies the GitHub Release assets into the site's own `artifacts/`
directory (Release downloads send no CORS header) and sets `BASE_PATH` to the Pages sub-path;
`VITE_ARTIFACT_BASE_URL` points the app at another host. When no local `.rkyv` artifacts are present
(e.g. the Pages build, which downloads `web-artifacts.json` from the Release), staging is skipped and
the existing manifest is kept.

> The gzipped artifacts are gzip *content* the app decompresses in JS, so they must reach the browser
> verbatim. A dev/preview Vite middleware (`rawArtifacts` in `vite.config.ts`) serves `/artifacts/*.gz`
> as raw `application/octet-stream` — otherwise the dev server would set `Content-Encoding: gzip`, the
> browser would transparently inflate them, and the SHA-256 would no longer match the manifest.

## Scripts

| command | what |
| --- | --- |
| `pnpm run dev` | dev server (wasm-packs the checker + stages English first) |
| `pnpm run build` | wasm-pack + stage all languages + static build into `build/` |
| `pnpm run stage` / `stage:all` | (re)stage artifacts + manifest into `static/` (English / all) |
| `pnpm run check` | `svelte-check` (strict TS) |
| `pnpm test` | the package's vitest suite (unit tests; wasm integration tests when artifacts are staged) |
| `pnpm run lib` | build the package (`tsc` plus the wasm-pack output) |
| `pnpm run lint` | ESLint over the app, the package and `src/styles/`, then stylelint's token check |

## CI

- `.github/workflows/release-artifacts.yml` — builds every language, gzips + hashes them, publishes the
  `.gz` assets + `web-artifacts.json` to a `artifacts-<ltversion>` Release.
- `.github/workflows/deploy-pages.yml` — bakes that manifest into the site, wasm-packs the checker, builds,
  and deploys to GitHub Pages.
