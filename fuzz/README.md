# Fuzzing (`rlt-fuzz`)

Coverage-guided fuzzing of the trust boundaries and hottest parsing/matching code, via
[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) + libFuzzer. This is a **separate
workspace** (note the empty `[workspace]` table in `Cargo.toml`) so the libFuzzer/sanitizer
dependencies never enter the normal build.

## Setup

```sh
cargo install cargo-fuzz   # one-time; needs a nightly toolchain + a C++ compiler
```

The targets depend on `rlt-ir` / `rlt-core` built with their optional `arbitrary` feature, which
derives `Arbitrary` on the IR and analysis types for structure-aware input generation. That feature
is off in every normal/runtime build.

## Targets

| Target | What it guards | Input |
|---|---|---|
| `ir_rkyv` | **Untrusted input.** The runtime loads the rule blob (`resources/en.rkyv`), in a web build from a URL. Malformed bytes must be rejected by rkyv's validation, never panic or read OOB. Also fuzzes rule **compilation** (regex building, suggestion pre-compile) on valid-but-hostile archives. | seeded: `[lang] text NUL artifact` |
| `confusion_rkyv` | Same trust boundary for the L3 confusion model (`resources/confusion.rkyv`). | seeded: `[lang] text NUL artifact` |
| `ir_match` | The L2 matcher over arbitrary rules + an arbitrary token graph: regex compilation, the backtracking matcher (`min`/`max`/`skip`), antipattern suppression, marker-span resolution, and the byte-offset **suggestion rendering** (`text.get(span)` / token-span slicing) against spans that need not correspond to the text. | `Arbitrary` `{ rules, analysis, text }` |
| `confusion_check` | The L3 checker: bigram / POS-context log-ratio lookups, neighbour selection, the contraction/evidence guards, and recase + span emission. | `Arbitrary` `{ model, analysis, text }` |
| `tagger_load` | **Untrusted input.** The native engine's POS tagger artifact (`resources/tagger.rkyv`), loaded in a web build from a URL — rkyv + embedded-fst validation must reject malformed bytes. | seeded: `[lang] text NUL artifact` |
| `disambig_rkyv` | Same boundary for the native disambiguation artifact (`resources/disambig.rkyv`); also fuzzes rule **compilation** (regex building). | seeded: `[lang] text NUL artifact` |
| `engine_analyze` | The native engine's `analyze` over arbitrary Unicode: segmentation, the word tokenizer, FST tagging, structural tagging (CD/PCT/NNP/SENT_START/SENT_END) and disambiguation. Asserts every token span is in-bounds, on a char boundary, and equals its source text. Loads the real artifacts once (no-ops if absent). | `Arbitrary` `String` |
| `engine_analyze_de` | Same invariants for the **German** engine — additionally exercises the STTS tagset and the **compound splitter**, whose longest-match byte arithmetic runs over multibyte UTF-8 (umlauts). The richest new UB surface for the second language. | `Arbitrary` `String` |
| `morfologik_dict` | **Untrusted input.** The morfologik automaton inside `synth.rkyv` (both CFSA2 and FSA5 readers): loading must fail or give a dictionary whose lookups return, with no panic and no endless walk (the load-time validation and lookup budget in `rlt-morfologik`). | seeded: `[lang] text NUL artifact` |
| `synth_load` | **Untrusted input.** The German synthesis artifact `synth.rkyv`, loaded and asked for forms. | seeded: `[lang] text NUL artifact` |
| `manifest_json` | **Untrusted input.** The artifact manifest the native library parses (`rusty_lang_tool::Manifest::from_json`): a manifest or `ManifestInvalid`, never a panic. | raw `&[u8]` |
| `srx_segment` | `segment.srx` (a downloaded artifact) cut to one language and used to split arbitrary text: sentence ranges stay in the text on character boundaries. | `Arbitrary` `(xml, text, lang)` |
| `library_check` | The public native library's `check` over arbitrary text in every built language: ranges in bounds on character boundaries, planned fixes ordered and disjoint, applying them changes the text only inside their ranges. Loads the real artifacts once (no-op if absent). | `Arbitrary` `(u8, String)` |
| `disambig_apply` | The disambiguation pass over arbitrary rules + an arbitrary token graph: regex compilation, marker resolution, the reused backtracking matcher, and tag-action application (retain/push over tags & lemmas). | `Arbitrary` `{ rules, tokens }` |

The `*_rkyv` + `tagger_load` targets are the security-relevant boundary (deserialising
attacker-controlled bytes). The structure-aware + `engine_analyze` targets exercise the most
error-prone runtime logic — regex/backtracking and byte-offset span arithmetic.

## Running

```sh
cargo fuzz list
cargo fuzz run ir_match -- -max_total_time=60          # bounded run
cargo fuzz run ir_rkyv  -- -max_total_time=60 -max_len=2000000
# or via the workspace task runner:
cargo xtask fuzz                                        # list targets
cargo xtask fuzz ir_match -- -max_total_time=60
```

A finding is written to `fuzz/artifacts/<target>/crash-*`; reproduce it with
`cargo fuzz run <target> fuzz/artifacts/<target>/crash-…`.

## Seeding the artifact corpora

`corpus/` is git-ignored. From random bytes, rkyv validation rejects nearly every input, so a
target without seeds seldom reaches the code that uses what it loaded. `cargo xtask fuzz-seeds`
(or `just fuzz-seeds`, which `just fuzz` runs first) writes seeds for `ir_rkyv`, `disambig_rkyv`,
`confusion_rkyv`, `tagger_load`, `morfologik_dict` and `synth_load`, cut from every language's
built artifacts: ten real grammar or disambiguation rules per seed with LanguageTool's example
sentences for them, confusion models cut to three pairs and their strongest counts, taggers built
from 300 real dictionary entries, and the smaller morfologik dictionaries and synthesis artifacts
whole, with keys read from them. Each seed is one byte selecting the language (its index in
`rlt_lang::LANGUAGES`), the text, a NUL byte and the artifact (`rlt_fuzz::split_seeded`); the text
is analysed by that language's real engine when it is built.

Measured on 2026-11-23 (libFuzzer's `cov:` after loading a corpus, unseeded corpus vs seeds):
`ir_rkyv` 11549 vs 19575, `disambig_rkyv` 8915 vs 15570, `confusion_rkyv` 69 vs 15201,
`tagger_load` 124 vs 366, `morfologik_dict` 164 vs 704, `synth_load` 135 vs 165.

## Per-target flags

`args/<target>` holds extra libFuzzer flags for a target; `just fuzz` and the nightly workflow pass
them. `tagger_load` runs with `-use_cmp=0`: with comparison tracing on, libFuzzer forges the fst's
CRC32 within minutes and then hits panics inside the `fst` crate, which decodes nodes without
bounds checks (fst 0.4.7; its `Fst::new` comment says a malformed fst "will probably panic").
The tagger rejects an fst that fails its checksum, and a crafted fst with a forged one is
kept out by the manifest's SHA-256, so those panics are outside what this target tests.

## Status

Last sweep: all eight targets ran clean — no crashes, panics, or OOMs. The original four
(`ir_match` 0.58M execs, `confusion_check` 2.1M, `ir_rkyv` 1.5M, `confusion_rkyv` 72.8M) plus the
native-engine four (`tagger_load` 6.1M, `disambig_rkyv` 4.1M, `disambig_apply` 0.2M,
`engine_analyze` 52K with the real artifacts — span invariants held).
