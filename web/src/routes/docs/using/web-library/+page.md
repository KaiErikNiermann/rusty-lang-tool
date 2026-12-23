The `rusty-lang-tool` npm package runs the checker in a browser: it fetches and verifies the language artifacts, loads the wasm module, runs it in a Web Worker, maps the engine's spans to string positions, and can wire the result into Monaco. A page embeds the checker without knowing about wasm, artifact manifests or byte offsets. The [web demo](/demo) is one consumer of the package.

## Scope

The package relays what the engine produces. It adds no rules, no ranking and no UI widgets of its own. It has three entry points:

- `rusty-lang-tool` is the programmatic side: artifact loading, the worker, `check()`, typed errors, and small editor-independent primitives (span mapping, fix planning).
- `rusty-lang-tool/inline` runs the engine on the calling thread instead of in a worker. It is a separate entry so that a page using the worker never references the engine, and its bundler does not emit a second copy of the `.wasm` for the main thread.
- `rusty-lang-tool/monaco` binds those primitives to a Monaco editor: markers, quick fixes and a debounced re-check. Monaco is an optional peer dependency and is passed in by the caller, so the core entry never imports it.

Other editors (CodeMirror, a plain `<textarea>`) are served by the core primitives; adapters for them can be added later as further subpath exports.

## Creating a checker

```ts
import { createChecker } from "rusty-lang-tool";

const checker = await createChecker({
  manifest: "https://example.org/rlt/web-artifacts.json",
  sources: ["https://example.org/rlt/artifacts/", "https://mirror.example.net/rlt/{asset}"],
  languages: ["en", "de"],
  track: "reliable",
});
await checker.load("de", { onLayer: (layer) => console.log(layer) });
const result = await checker.check("Ich habe ein Apfel gegessen.");
```

`createChecker` checks the environment, starts the worker, loads the wasm module and fetches the manifest, and fails with a typed error if any of these does not work, so a page learns at start-up, not on the first keystroke, that the checker is unusable.

Options:

| option | default | meaning |
| --- | --- | --- |
| `manifest` | required | URL of `web-artifacts.json`, a list of URLs tried in order, or the parsed manifest object itself |
| `sources` | required | where the artifacts live, tried in order per file: a base URL (the asset name is appended) or a template containing `{asset}` |
| `languages` | all in the manifest | allow-list of language codes this checker may load |
| `track` | `"reliable"` | `"reliable"` (gzip, one build once every file is in), `"fast"` (brotli decoded in wasm, layers built as they arrive), or an explicit `{ codec, staged }` |
| `wasm` | the bundled `.wasm` | URL or bytes of `rlt_wasm_bg.wasm`, for pages that host it elsewhere |
| `worker` | `"auto"` | `"auto"` runs in a Web Worker (and fails with `unsupported` where there is none); a function returns a `Worker` the caller built (for bundlers that need their own worker syntax); `inline` from `rusty-lang-tool/inline` runs on the calling thread (Node, tests) |
| `cache` | on | Cache Storage name for verified artifacts, or `false` to keep nothing between visits |
| `persistStorage` | `false` | ask the browser to make the cache persistent (`navigator.storage.persist()`); some browsers ask the user first |
| `maxLiveCheckers` | `3` | how many built languages stay in memory for instant switching |
| `maxTextLength` | `1_000_000` | longest text `check()` accepts, in UTF-16 code units |
| `attempts` | `3` | rounds over all sources per artifact before giving up |

Everything in the options must be structured-cloneable, because the worker receives them; that is why sources are strings and templates rather than callbacks. A custom `fetch` is only accepted with `worker: inline`.

## Hosting and fallback

The manifest is the root of trust: it carries the SHA-256 of every compressed artifact, and each download is verified against it before it is decompressed or cached. Since the artifacts are content-addressed, any mirror can serve them: a mirror that returns wrong bytes is skipped like one that is down. For each artifact the store tries every source in order, and repeats the round with backoff up to `attempts` times. A failure on one source is reported as a `source-failed` event and does not fail the load while another source can still deliver. The manifest is different: whoever serves it decides which bytes are trusted, so pages should serve it themselves or pass it in as an object.

There is no built-in default host. The artifacts and their manifest are published on the repository's GitHub releases (`artifacts-*`), but GitHub Release downloads send no `Access-Control-Allow-Origin` header, so a page on another origin cannot fetch them; the demo copies the release assets onto its own Pages site for that reason. The artifacts must also match the engine version in the package; versioning the artifact format is planned.

## Results

```ts
interface CheckResult {
  text: string; // the exact text that was checked
  language: string;
  diagnostics: Diagnostic[];
}

interface Diagnostic {
  range: { start: number; end: number }; // UTF-16 code units into `text`, half-open
  byteRange: { start: number; end: number }; // UTF-8 bytes, as the engine reports them
  code: string; // LanguageTool rule id, or SPELL
  message: string;
  source: "Spelling" | "Grammar" | "Statistical" | "Neural";
  suggestions: { replacement: string }[]; // best first
}
```

The engine reports UTF-8 byte offsets; JavaScript strings and editors index UTF-16 code units. The package converts once, inside the worker, and clamps every range to the checked text, so `text.slice(range.start, range.end)` is always the flagged text. A result is valid only for its own `text`; after an edit, ranges are stale until the next check.

## Loading, layers and cancellation

`load(language, { signal, onLayer, rebuild })` downloads what is missing, builds the checker and makes it the active language. On the fast track `onLayer` fires with `"spelling"`, `"grammar"` and (where the language has a model) `"confusion"` as each becomes usable; on the reliable track it fires once with `"all"`. `check()` always runs the most capable layer built so far. A second `load` aborts the first one. `check(text, { signal })` can be cancelled too; since a check runs synchronously in wasm, cancelling discards the result rather than stopping the work.

Progress is exposed as `checker.state`, an observable whose `subscribe` follows the Svelte store contract (called at once with the current value, returns an unsubscribe function), so Svelte pages can read it as `$state` and other frameworks can subscribe by hand. `checker.events` carries `layer`, `source-failed` and `cache-unavailable` events.

## Levels and findings without a fix

`check(text, { level })` takes LanguageTool's levels:

| level | rules that run |
| --- | --- |
| `"default"` | all but the ones LanguageTool tags picky |
| `"picky"` | those too: mostly typography (curly quotes, dashes) and style |

Any other value fails with `invalid-options`. Some rules point out a problem without offering a replacement; their diagnostics have an empty `suggestions`, so show the `message` and leave out the fix button.

## Errors

Every failure is an `RltError` with a `code` and a `retryable` flag:

| code | when | retryable |
| --- | --- | --- |
| `unsupported` | the environment lacks WebAssembly, Web Crypto (an insecure `http:` page) or `DecompressionStream` | no |
| `wasm-load-failed` | the `.wasm` could not be fetched or instantiated | yes |
| `worker-failed` | the worker could not start or died | yes |
| `invalid-options` | the options are malformed | no |
| `manifest-unavailable` | no manifest URL answered | yes |
| `manifest-invalid` | the manifest does not match the schema | no |
| `unknown-language` | the code is not in the manifest or not in `languages` | no |
| `artifact-unavailable` | every source failed for a file | yes |
| `artifact-invalid` | a file passed its hash but the engine rejected it (format mismatch) | no |
| `not-loaded` | `check()` before any `load()` | no |
| `input-too-large` | text longer than `maxTextLength` | no |
| `check-failed` | the engine threw during a check | no |
| `aborted` | the caller's signal fired, or a newer `load` replaced this one | no |
| `disposed` | the checker was disposed | no |

An `artifact-invalid` build failure evicts the language's cached files and retries once with a fresh download before it is reported.

## Editor primitives

The core entry exports what any editor binding needs:

- `byteToUtf16(text)`: the byte-to-UTF-16 offset map the package itself uses.
- `planFixes(diagnostics)`: each diagnostic's first suggestion as a list of `{ start, end, text }` edits in document order, with overlapping edits dropped (two rules can flag the same span, and most editors reject overlapping edits).
- `applyEdits(text, edits)`: applies such a list to a string.

`rusty-lang-tool/monaco` builds on them:

- `attachChecker(monaco, editor, checker, options)` re-checks on edits (debounced), sets markers, registers quick fixes for that editor's model, re-checks when a new layer comes online, and returns a binding with `results` (an observable of the latest `CheckResult`), `applySuggestion(diagnostic, index)`, `applyAll()`, `reveal(diagnostic)`, `checkNow()`, `setLevel(level)` and `dispose()`. `options.level` sets the first level.
- `toRange(model, range)` and `toMarkers(monaco, model, result)` for pages that want the pieces without the binding.

```ts
import * as monaco from "monaco-editor";
import { attachChecker } from "rusty-lang-tool/monaco";

const editor = monaco.editor.create(element, { language: "plaintext" });
const binding = attachChecker(monaco, editor, checker);
binding.results.subscribe((r) => console.log(r?.diagnostics.length ?? 0, "issues"));
```

## Without a worker

In Node or in tests, run the engine on the calling thread:

```ts
import { inline } from "rusty-lang-tool/inline";

const checker = await createChecker({ manifest, sources, worker: inline, wasm: wasmBytes });
```

## Bundlers

The package is plain TypeScript compiled by `tsc` to ES modules with declarations, not bundled, so its `new URL("./worker.js", import.meta.url)` and `new URL("./wasm/rlt_wasm_bg.wasm", import.meta.url)` references stay intact. Vite and webpack 5 both resolve them to emitted assets: the package's browser tests build a fixture page with each and run it in Chromium, Firefox and WebKit. With Vite, set `worker.format: "es"` and add the package to `optimizeDeps.exclude`, so the pre-bundler does not rewrite those URLs. A Vite dev server serving the package from a workspace needs its directory in `server.fs.allow`, or the worker script is refused with 403. Where none of this works, pass `worker: () => new Worker(...)` and `wasm: url` yourself.

## Package layout

The package lives in `web/packages/rusty-lang-tool/`, a pnpm workspace member next to the demo, which depends on it with `workspace:*`. Relative imports carry `.js` extensions (`NodeNext` resolution), which webpack and Node need for ES modules. The wasm-pack output (`--target web`) is copied into the package at build time and shipped in it.
