A language touches a dozen places: a `LangConfig`, a sparse-checkout path, a content manifest, a CI matrix, a handful of tests. The failure mode is partial wiring (a CI script that scores 7 languages, a fuzz file that rotates through 6, and a test file that covers 8) with nothing flagging the gap. The coherence system makes that gap impossible for the sites that can share Rust, and loud for the sites that cannot.

## The canonical source

[`rlt_lang::LANGUAGES`](https://github.com/KaiErikNiermann/rusty-lang-tool/blob/master/crates/rlt-lang/src/lib.rs) is the single ordered list of configured languages. Adding a language is appending its `LangConfig` `static` there. Everything that can read a Rust const derives from it, so those sites cannot drift:

| Site | Derives from `LANGUAGES` via |
| --- | --- |
| `config(code)` lookup | `LANGUAGES.iter().find(...)` |
| `known()`, the "unknown language (known: …)" help text | `LANGUAGES.iter().map(...)` over the codes |
| rlt-cli `resolve_lang` error | `rlt_lang::known()` |
| xtask `lang_cfg` error | `rlt_lang::known()` |
| xtask `configured_langs()` (the `lang-status` default set) | `rlt_lang::LANGUAGES` |
| fuzz `codes()` (the `engine_analyze` rotation) | `rlt_lang::LANGUAGES` |
| nightly `oracle` job matrix | `fromJSON(setup.langs)`, where `setup` runs `xtask lang-codes --json` |

There is no second array of codes anywhere. Code that needs `["en", "de", …]` derives it from `LANGUAGES` instead.

### Shell and CI: derive, don't hardcode

CI scripts that need the language set or count derive them too, rather than spelling out a list (a `for l in en de …` loop) or a number ("All seven languages rebuilt") that silently goes stale. `cargo xtask lang-codes` prints the canonical codes, space-separated, straight from `LANGUAGES`:

```bash
codes=$(cargo run -q -p xtask -- lang-codes)   # "en de ru ar fr es it"
for l in $codes; do cargo run -p xtask -- build-lang --lang "$l"; done
echo "All $(echo "$codes" | wc -w) languages rebuilt"
```

The `sync-upstream` workflow uses exactly this: its rebuild loop and its summary count both come from `lang-codes`, so neither can disagree with the engine. The `nightly` workflow does the same for its `oracle` job: a `setup` job emits `lang-codes --json` and the oracle fan-out is `fromJSON`-expanded from it, so there is no `[en, de, …]` matrix to keep in sync. A derived set or count is correct by construction, rather than checked after the fact by grepping prose for "N languages".

## The checker: `cargo xtask lang-coherence`

Some sites can neither share the Rust const nor derive from it at use time: the per-language content manifest is JSON on disk, and the tests are matched by name. For those, `lang-coherence` verifies, per language, that the site includes it, and exits non-zero on any required gap. It runs in the CI `lint` job (no fetched data needed; it only reads committed files).

Required checks (each gates CI):

| Check | Site | What it verifies |
| --- | --- | --- |
| `manifest` | `lang-manifests/<code>.json` | the upstream content-hash manifest exists |
| `sparse-checkout path` | `SPARSE_PATHS` in `xtask/src/main.rs` | `fetch-lt` pulls the language's resources (matches `LangConfig::lt_sparse_path`) |
| `morfologik dict test` | `reads_real_languagetool_<name>_dict` in `rlt-morfologik/src/lib.rs` | the real LanguageTool dictionary reads back |
| `native oracle test` | `<code>_native_reproduces_examples` in `rlt-cli/tests/oracle.rs` | L2 grammar reproduces LanguageTool's `<example>`s (English is covered by the `nlprule_baseline` and `ir_matcher` pair instead) |
| `L3 confusion build` | `confusion_corpus(code)` in `xtask/src/main.rs` | if `sources.confusion`, the L3 model is buildable (English builds through the dedicated Norvig path) |

Recommended check (warns, never fatal):

| Check | Site | Note |
| --- | --- | --- |
| `L3 oracle floor` | `<code>_l3_confusion_precision_recall` in `rlt-cli/tests/oracle.rs` | a language may enable L3 without a scored floor: Russian's corpus is too small for a meaningful precision and recall number |

The checker does not police prose for stale counts: natural-language numbers are ambiguous (a "9" need not be about languages), and a count spelled "seven" or written "7" is easy to miss. Instead, the count is never hardcoded: it is derived (see [Shell and CI](#shell-and-ci-derive-dont-hardcode) above), so it cannot drift in the first place.

## The checklist

`lang-coherence` is the final gate after wiring a new language. Work it until it is green:

1. Add the `LangConfig` `static` and append it to `LANGUAGES` (`crates/rlt-lang/src/lib.rs`), with the `name` field set to the language's lower-cased English name (`english`, `german`, …): the checker keys the morfologik test name off it.
2. Add the sparse-checkout path to `SPARSE_PATHS` (`xtask/src/main.rs`) and run `fetch-lt`.
3. Build artifacts: `cargo xtask build-lang --lang <code>` (plus `build-confusion` if L3).
4. Add the tests the checker looks for: the morfologik dictionary test, the native oracle test, and, if L3, a `confusion_corpus` arm (and ideally the L3 floor test).
5. Pin the upstream content: `cargo xtask lang-manifest --lang <code>`.
6. Run `cargo xtask lang-coherence`: every required check passes and it exits 0. The language is then wired into all systems, not just the ones you remembered.

There is no "add it to the CI matrix" step: the nightly oracle fan-out derives from `LANGUAGES`, so a new entry there is picked up automatically.
