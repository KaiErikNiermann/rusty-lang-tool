The `rusty-lang-tool` crate (`crates/rusty-lang-tool`) is the checker as a Rust library: it loads a language's artifacts, verifies them, builds the checking cascade (sentence segmentation and tagging, LanguageTool's grammar rules, real-word confusion, spelling) and checks text. It mirrors the [web library](/docs/using/web-library): the same manifest and artifacts, the same mirror fallback and integrity checks, and the same error kinds, so a page and a desktop program can share one artifact host. A [server](/docs/using/server) speaking LanguageTool's HTTP API and a [C interface](/docs/using/ffi) are planned on top of this crate, not started.

## Getting a checker

From a manifest and artifact sources, as the web package does:

```rust
use rusty_lang_tool::{ArtifactSource, Checker};

let checker = Checker::builder()
    .manifest_path("artifacts/web-artifacts.json")
    .source(ArtifactSource::Dir("artifacts".into()))
    .source(ArtifactSource::url("https://mirror.example.net/rlt/{asset}")?)
    .languages(["en", "de"])
    .build()?;
checker.load("de")?;
let result = checker.check("Ich habe ein Apfel gegessen.")?;
for d in &result.diagnostics {
    println!("{:?}: {} {:?}", &result.text[d.range.clone()], d.message, d.suggestions);
}
```

Or from a `resources/` tree built by `cargo xtask build-lang` (uncompressed `.rkyv` files, nothing downloaded or cached): `Checker::from_resources("resources")`.

Builder options:

| method | default | meaning |
| --- | --- | --- |
| `manifest(m)`, `manifest_path(p)`, `manifest_url(u)` | required | where the manifest comes from; several are tried in the order given |
| `source(s)` | required | an artifact source, tried in the order added, per file: `ArtifactSource::Dir(path)` or `ArtifactSource::url(base_or_template)` |
| `languages([...])` | all in the manifest | allow-list of codes this checker may load |
| `codec(Codec::Brotli)` | `Codec::Gzip` | download brotli encodings where published (about a third smaller) |
| `cache_dir(p)`, `no_cache()` | `<platform cache dir>/rusty-lang-tool/artifacts` | where verified downloads are kept |
| `max_live_languages(n)` | 3 | built languages kept in memory for instant switching |
| `max_text_len(bytes)` | 1 000 000 | longest text `check` accepts, in UTF-8 bytes |
| `attempts(n)` | 3 | rounds over all sources per file |
| `on_event(f)` | none | receives `Loaded`, `SourceFailed` and `CacheUnavailable` events, possibly from download threads |
| `clock(c)` | the system clock (UTC date) | today's date for the rules that depend on it (LanguageTool's date filters); pin it with `FixedClock` for reproducible results; `Checker::with_clock` does the same for `from_resources` |

URL sources and `manifest_url` need the `http` feature (on by default; ureq with rustls). Without it, only directory sources work.

## Hosting and integrity

The manifest is the root of trust: it records the SHA-256 and size of every compressed artifact. Every download is checked against it before it is decoded, cached or given to the engine, and a source answering with more bytes than the manifest records is cut off rather than read to the end. For each file the sources are tried in order, and the round is repeated with backoff up to `attempts` times; a source that is down or serves wrong bytes is reported as a `SourceFailed` event and the next one is tried. Whoever serves the manifest decides which bytes are trusted, so ship it with the program or host it yourself, and treat mirrors as untrusted byte stores.

The disk cache holds the compressed, verified bytes under their hash and hashes them again on every read, so a cache file changed on disk is deleted and fetched again rather than trusted. Files are written to a temporary name and renamed, so a crash never leaves half a file under a valid name. A cache that cannot be written is reported as `CacheUnavailable`, and the verified bytes are used anyway.

## Results

```rust
pub struct CheckResult { pub text: String, pub language: String, pub diagnostics: Vec<Diagnostic> }

pub struct Diagnostic {
    pub range: Range<usize>,   // UTF-8 bytes into `text`, on character boundaries
    pub code: String,          // LanguageTool rule id, or SPELL
    pub message: String,
    pub source: DiagnosticSource, // Spelling, Grammar, Statistical, Neural
    pub suggestions: Vec<String>, // best first; empty if the rule offers no fix
}
```

Ranges are byte offsets, as Rust strings index text, so `&result.text[d.range.clone()]` is the flagged text. The engine's spans are snapped onto character boundaries inside the text, so slicing cannot panic whatever the engine reports. For toolkits that index UTF-16 code units (Windows, Qt, a web view), build a `Utf16Map::new(&text)` once per result and convert each range with `map.range(&d.range)`. A result is valid for its own `text` only.

`plan_fixes(&diagnostics)` turns each diagnostic's first suggestion into a `TextEdit`, in document order with overlapping edits dropped (two rules can flag the same span), and `apply_edits(&text, &edits)` applies them.

`check(text)` runs the rules LanguageTool runs by default. `check_at(text, Level::Picky)` adds the ones it tags picky, mostly typography and style. `Level` parses from `"default"` and `"picky"`, for a setting or a command-line flag.

## Loading, threads and cancellation

`load(code)` reads what is missing (a language's files download in parallel; one failure cancels the rest), builds the cascade and makes it the active language. A build the engine rejects (most often an artifact built for another engine version) evicts the cached files and is retried once from a fresh download before it fails with `ArtifactInvalid`. `load_with(code, &LoadOptions { cancel, on_progress, rebuild })` adds a `CancelToken`, a progress callback (`Progress { language, loaded, total }`, in compressed bytes) and a forced rebuild. A newer load cancels an older one still in progress, which then fails with `Cancelled`.

Every method takes `&self` and `Checker` is `Send + Sync`: keep it in an `Arc`, load on a background thread, and check from any thread; checks run concurrently against the active language. Unlike the web package there is no worker to manage, since a native program already has threads; a UI should still call `load` and `check` off its event loop, as the xilem example below does. For scale, measured in wasm on 2026-11-23: building English took 0.56 s and 200 checks of a one-sentence text 1.28 s. Native timings for loading were not measured; check times are on the [benchmarks](/docs/fidelity/benchmarks) page.

## Errors

Every failure is an `Error` with an `ErrorKind`; `kind.code()` is the npm package's code for the same failure, and `is_retryable()` says whether trying again can help.

| kind | when | retryable |
| --- | --- | --- |
| `InvalidOptions` | no manifest or source, a zero limit, a non-http(s) URL, a `resources/` directory without a built language | no |
| `ManifestUnavailable` | no manifest location could be read | yes |
| `ManifestInvalid` | the manifest does not match the schema | no |
| `UnknownLanguage` | the code is not in the manifest or the allow-list, or this build has no configuration for it | no |
| `ArtifactUnavailable` | every source failed for a file | yes |
| `ArtifactInvalid` | a file matched its hash but did not decode, or the engine rejected it | no |
| `NotLoaded` | `check` before any `load` | no |
| `InputTooLarge` | text longer than `max_text_len` | no |
| `Cancelled` | the caller's token fired, or a newer load replaced this one | no |

The web package's `unsupported`, `wasm-load-failed`, `worker-failed`, `check-failed` and `disposed` have no native counterpart: the engine is linked in, there is no worker, a native check cannot fail on valid UTF-8, and dropping the `Checker` ends it.

## A desktop example in xilem

`examples/xilem-checker` is the native counterpart of the web demo's Monaco page, written with [xilem](https://github.com/linebender/xilem) 0.4: language buttons, load progress, an editor, and a findings panel with one button per suggestion and a "Fix all". Loads and checks run on tokio's blocking pool behind a xilem `worker`, a check starts once typing pauses, and a result for text that has changed since is dropped. Run it with `just example-xilem` (it uses the repository's `resources/`, or `-- --manifest FILE --source DIR_OR_URL`).

Xilem 0.4's text widgets style a whole text at once (masonry's `Label` rejects per-range brushes), so findings are listed beside the editor rather than underlined in it. Squiggles under the flagged words need a custom masonry widget that lays the text out with parley's ranged styles; the library's byte ranges are what such a widget takes.

The example is its own Cargo workspace, so the library's `cargo test --workspace` does not build xilem's GPU stack.

## Not yet done

- Staged loading (spelling first, then grammar, then confusion) as the web package's fast track does; native loads build once every file is in.
- The CLI and the wasm crate still assemble the cascade themselves; both should build it through this crate so there is one construction path.
- Semver checks (cargo-semver-checks) and publishing to crates.io.

## Fuzzing

Every artifact the library loads from a source it does not control (the manifest, `segment.srx`, the tagger, the grammar, disambiguation and confusion blobs, the synthesizer and the morfologik automaton inside it) has a fuzz target in `fuzz/` that loads arbitrary bytes and then uses whatever loads, and `library_check` runs `check` over arbitrary text in every built language, requiring ranges on character boundaries and fixes that change the text only inside their ranges. The artifact targets start from seeds that `just fuzz-seeds` cuts from the real artifacts (a few real rules with LanguageTool's example sentences for them, small taggers and confusion models), so mutations begin from archives that load. `just fuzz [secs] [targets]` writes the seeds and runs the targets locally (nightly Rust and cargo-fuzz); the nightly CI workflow does the same from the English artifacts and runs each target for two minutes. [`fuzz/README.md`](https://github.com/KaiErikNiermann/rusty-lang-tool/blob/master/fuzz/README.md) says what each target checks.
