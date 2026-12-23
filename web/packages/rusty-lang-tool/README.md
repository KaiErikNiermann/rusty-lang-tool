# rusty-lang-tool

LanguageTool's spelling and grammar rules, compiled to WebAssembly and run in a Web Worker. The package downloads a language's artifacts, checks each file against a SHA-256 manifest, caches it, and gives back diagnostics with ranges that index JavaScript strings directly.

## Use

```ts
import { createChecker } from "rusty-lang-tool";

const checker = await createChecker({
  manifest: "/rlt/web-artifacts.json",
  sources: ["/rlt/artifacts/", "https://mirror.example.net/rlt/{asset}"],
  languages: ["en", "de"],
});
await checker.load("en");
const { text, diagnostics } = await checker.check("I should of checked there email.");
for (const d of diagnostics) {
  console.log(text.slice(d.range.start, d.range.end), d.message, d.suggestions[0]?.replacement);
}
```

`check(text, { level: "picky" })` also runs the rules LanguageTool tags picky, mostly typography and style. Some rules offer no replacement, so `suggestions` can be empty.

`manifest` and `sources` are required: the package has no built-in host. The artifacts and their manifest are published on this repository's GitHub releases (`artifacts-*`); GitHub release downloads send no CORS header, so serve the files from your own origin or a mirror. Sources are tried in order for every file, and a source that serves bytes not matching the manifest is skipped like one that is down.

Every failure is an `RltError` with a `code` (`unsupported`, `manifest-unavailable`, `artifact-unavailable`, `artifact-invalid`, `input-too-large`, …) and a `retryable` flag.

## Monaco

```ts
import * as monaco from "monaco-editor";
import { attachChecker } from "rusty-lang-tool/monaco";

const editor = monaco.editor.create(element, { language: "plaintext" });
const binding = attachChecker(monaco, editor, checker);
binding.results.subscribe((r) => console.log(r?.diagnostics.length ?? 0, "issues"));
```

The binding checks after edits, shows markers, offers each suggestion as a quick fix, and re-checks when a new layer or language comes online. For other editors, `planFixes` and `applyEdits` from the main entry turn diagnostics into non-overlapping text edits.

## Without a worker

In Node or in tests, run the engine on the calling thread:

```ts
import { inline } from "rusty-lang-tool/inline";

const checker = await createChecker({ manifest, sources, worker: inline, wasm: wasmBytes });
```

## Bundlers

The package ships ES modules that start their worker with `new Worker(new URL("./worker.js", import.meta.url))` and load `./wasm/rlt_wasm_bg.wasm` the same way. Vite and webpack 5 resolve both to emitted assets; the package's browser tests build with each and run in Chromium, Firefox and WebKit. With Vite, set `worker.format: "es"` and add the package to `optimizeDeps.exclude`, so the pre-bundler does not rewrite those URLs. Where that does not work, pass `worker: () => new Worker(...)` and `wasm: url` yourself.

The full option table and the error codes are on the [web library page](https://kaierikniermann.github.io/rusty-lang-tool/docs/using/web-library) of the documentation.

## License

MIT or Apache-2.0. The artifacts are built from LanguageTool data, licensed LGPL-2.1 (see `LICENSES.md` in the repository).
