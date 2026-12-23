# rusty-lang-tool (`rlt`)

> [!WARNING]
> **Work in progress.** rlt is under active development — expect rough edges and bugs, especially in
> rule conversion (some LanguageTool rules don't yet lower faithfully) and the web demo.
> [Issues](https://github.com/KaiErikNiermann/rusty-lang-tool/issues) and feedback are very welcome.

A **fully local, web-native grammar and spell checker** that reuses
[LanguageTool](https://github.com/languagetool-org/languagetool)'s open rule corpus but runs
entirely client-side (native or WebAssembly).

## Acknowledgements

This project stands entirely on the shoulders of others:

- **[LanguageTool](https://github.com/languagetool-org/languagetool)** and its contributors — for ~20
  years of hand-authored, open multilingual grammar rules, dictionaries, and the `<example>` corpus
  that this tool reuses and is differentially tested against. rlt is a reuse of their data, not a
  replacement for their work; please support the upstream project.
- **[nlprule](https://github.com/bminixhofer/nlprule)** by Benjamin Minixhofer — the original Rust
  reuse of LanguageTool's rule engine, which inspired this project's approach (and whose analysis
  engine is vendored behind the baseline backend).
- The POS-dictionary maintainers whose morfologik data the taggers build on — including
  [Softcatalà](https://github.com/Softcatala) (Spanish/French dictionaries) and the LanguageTool
  language-module authors.
- **[rten](https://github.com/robertknight/rten)** — the pure-Rust ONNX runtime powering the L4 neural
  tagger, and the [GECToR](https://github.com/grammarly/gector) line of work it derives from.

## Architecture 

Each layer slots in additively behind clean traits (`Engine` / `GrammarChecker`, composed by
`WithGrammar`); a new layer never overrides the ones below it.

| Layer | What | Status |
|---|---|---|
| L0 | Segmentation (wtpsplit/SaT ONNX) | planned |
| **L1** | **Spelling (`is_known` + Norvig edit-1, via the engine lexicon)** | **done** |
| **L2** | **LT rule grammar — nlprule baseline + IR matcher over converted v6.8 rules** | **done** |
| **L3** | **Confusion-pair real-word errors (bigram + POS likelihood ratio over pruned n-grams)** | **done** |
| **L4** | **Neural GECToR edit-tagger (int8 ONNX via pure-Rust `rten`), iterative, `Source::Neural`** | **done (native + wasm; F0.5 0.545)** |

## Workspace

| Crate | Role |
|---|---|
| `rlt-ir` | Sealed IR for LT constructs (`Opaque` tail = computed coverage metric) |
| `rlt-convert` | Offline LT XML → IR → rkyv artifact converter (the heart) |
| `rlt-engine` | Vendored nlprule analysis engine behind `rlt-core::Engine` |
| `rlt-core` | Runtime: `Engine`/`GrammarChecker` seams, `Diagnostic` types, L1–L4 cascade composition |
| `rlt-tagger` | L4 neural edit-tagger: GECToR decoder + `rten` int8 inference + RoBERTa tokenizer |
| `rlt-cli` | `rlt check <file> [--matcher nlprule\|ir] [--level default\|picky]` / `rlt convert` / `rlt tokens` |
| `rlt-wasm` | `wasm-bindgen` surface for the browser/Node |
| `pipeline/` | Offline L4 model pipeline (uv + Python): export + int8-quantize the GECToR tagger |
| `xtask` | `fetch-lt` / `gen-schema` / `fetch-engine` / `build-blob` / `build-l4` / `build-wasm` / `run-oracle` |

## Quick start

```sh
cargo xtask fetch-engine    # nlprule tokenizer + rules binaries (resumable)
cargo xtask fetch-lt        # pinned LT English resources + schemas (for the IR matcher)
cargo xtask build-blob      # compile LT v6.8 grammar -> resources/en/grammar.rkyv
cargo run -p rlt-cli -- check path/to/file.txt                # nlprule backend (default)
cargo run -p rlt-cli -- check --matcher ir path/to/file.txt   # our IR matcher
cargo xtask build-l4        # export + int8-quantize the L4 neural tagger (uv + Python 3.12)
cargo xtask build-wasm      # wasm-pack build + Node smoke test
cargo xtask run-oracle      # score both backends against LT's example corpus
```

L4 is automatic when `resources/l4/` is present (after `build-l4`); otherwise the CLI runs L1–L3.

## Web demo

A client-side [Svelte](web/) demo (**[live here](https://kaierikniermann.github.io/rusty-lang-tool/)**)
lets you pick a language, fetch its compiled artifacts once (verified and cached in the browser), and
check text in a Monaco editor with inline squiggles and quick-fixes — no server, no telemetry.
`cargo xtask web-manifest` packages the per-language `with_native` artifacts (gzipped) plus a SHA-256
integrity manifest; the artifacts are hosted on a GitHub Release and the site is deployed to GitHub
Pages by `.github/workflows/{release-artifacts,deploy-pages}.yml`. See [`web/README.md`](web/README.md)
to run it locally.

## Licensing

Code is `Apache-2.0 OR MIT`. LanguageTool-derived data artifacts (`en.rkyv`, `confusion.rkyv`) are
`LGPL-2.1` and not committed. The optional **L4 model** is derived from a non-commercial GECToR
checkpoint, so **any distribution that bundles L4 is non-commercial** (PolyForm Noncommercial); the
Rust code stays permissive and L4 is opt-in/separable (without `resources/l4/`, the checker is
L1–L3 only). See [`LICENSES.md`](LICENSES.md) and [`NOTICE`](NOTICE).
