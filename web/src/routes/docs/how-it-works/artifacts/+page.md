<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
</script>

Everything a language needs at run time is built ahead of time from LanguageTool's data into a few files per language. The engine loads them as they are: no XML parsing and no dictionary compilation at start-up.

## Per language

In `resources/<lang>/`, at the paths <Src path="crates/rlt-lang/src/lib.rs" item="LangConfig" /> gives.

| File | Holds | Built by | Loaded by | Needed |
| --- | --- | --- | --- | --- |
| `tagger.rkyv` | the POS dictionary: an FST from word to entries, with lemma and tag tables | `build-tagger` | <Src path="crates/rlt-native/src/tagger.rs" item="Tagger::from_bytes" /> | yes |
| `grammar.rkyv` | the grammar rules as IR, plus their chunk constraints | `build-blob` | <Src path="crates/rlt-core/src/matcher.rs" item="IrMatcher::from_rkyv_bytes" /> | yes |
| `disambig.rkyv` | the disambiguation rules as IR | `build-disambig` | <Src path="crates/rlt-core/src/matcher/disambiguator.rs" item="Disambiguator::from_rkyv_bytes" /> | no: without it, words keep every reading the dictionary gives |
| `confusion.rkyv` | L3's word and tag n-gram counts for the confusion pairs | `build-confusion` | <Src path="crates/rlt-core/src/disambig.rs" item="ConfusionChecker" /> | no: without it, L3 finds nothing |
| `synth.rkyv` | the synthesis dictionary, its tag list and, for English, the "a"/"an" exception lists | `build-synth` | <Src path="crates/rlt-native/src/synth.rs" item="DictSynthesizer::from_bytes" /> | where the language has synthesis |
| `compound-rule.txt` | the word lists of LanguageTool's compound rule | `build-compound-rule` | <Src path="crates/rlt-native/src/lib.rs" item="compound_rule" /> | where the language has that rule |
| `chunker.rkyv` | the English chunker's three models | `build-chunker` | <Src path="crates/rlt-chunk/src/english.rs" item="EnglishChunker::from_bytes" /> | no; English, CLI only |
| `spell.rkyv` | LanguageTool's speller data | `build-spell` | <Src path="crates/rlt-spell/src/lib.rs" item="LtSpelling::from_bytes" /> | no; en and de, CLI only |
| `l4/` | the L4 model, tokenizer and labels (ONNX and JSON) | `build-l4` | <Src path="crates/rlt-tagger/src/infer.rs" item="from_dir" /> | no; English |

Shared by all languages: `resources/segment.srx`, LanguageTool's sentence-splitting rules, copied by `fetch-lt`.

Every task is `cargo xtask <task> --lang <code>`, and `cargo xtask build-lang --lang <code>` runs the ones the language uses (<Src path="xtask/src/main.rs" item="build_lang" />).

## Formats

- `.rkyv` files are [rkyv](https://rkyv.org) archives: loading checks the bytes against the types and then reads them in place, without parsing.
- They carry no format version of their own, except `chunker.rkyv` and `spell.rkyv`. A file written by older types is caught only if its layout no longer validates, so any change to <Src path="crates/rlt-ir" /> or <Src path="crates/rlt-convert" /> therefore means rebuilding the files and cutting a new release.
- `confusion.rkyv` is not rkyv despite its name: a columnar format of its own with a magic number and a version (<Src path="crates/rlt-ir/src/lib.rs" item="serialize_confusion" />).

## Which LanguageTool data went in

`lang-manifests/<code>.json` records the SHA-256 and size of each LanguageTool file a language's artifacts are built from, and which artifact it feeds. `cargo xtask lang-status` compares them with the checkout and fails on any difference, so a LanguageTool update shows up as a changed manifest (<Src path="xtask/src/main.rs" item="lang_status" />).

## Shipping to the browser and the library

<Steps label="From built files to a verified download">
<Step title="Compress and hash" tag="xtask web-manifest">

Each file is compressed with gzip and brotli and hashed with SHA-256; the list goes into `web-artifacts.json` with the LanguageTool version. Chunker, speller and L4 files are not shipped. <Src path="xtask/src/main.rs" item="web_manifest" />

</Step>
<Step title="Release" tag="GitHub Releases">

A workflow builds every language and uploads the files and the manifest to a release named `artifacts-<LanguageTool version>`. It runs when LanguageTool's data changes, when the IR or the converter changes, or by hand. <Src path=".github/workflows/release-artifacts.yml" />

</Step>
<Step title="Pin the manifest" tag="the site">

The site is built with that release's manifest inside it, so the manifest comes from the same origin as the code that trusts it. <Src path=".github/workflows/deploy-pages.yml" />

</Step>
<Step title="Check the manifest" tag="rusty-lang-tool">

On load, the manifest is rejected unless each language has `tagger.rkyv` and `grammar.rkyv`, every other file is one the engine knows, names are plain file names and every hash is 64 hex digits. <Src path="crates/rusty-lang-tool/src/manifest.rs" item="Manifest::from_json" />

</Step>
<Step title="Download and verify" tag="rusty-lang-tool">

Each file is fetched from the configured sources in turn, with retries, and accepted only if its SHA-256 matches the manifest's. The hash is also the cache key. <Src path="crates/rusty-lang-tool/src/store.rs" item="Store::fetch_verified" />

</Step>
</Steps>

What this protects against, and what it does not, is in [Security and distribution](/docs/security-and-distribution).
