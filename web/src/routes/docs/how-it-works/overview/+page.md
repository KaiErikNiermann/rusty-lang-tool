<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
  import LtSrc from "#lib/site/LtSrc.svelte";
</script>

A check analyses the text once, runs up to four layers of checks over that analysis, and merges what they report. Every layer reads LanguageTool's own rules and data; only the code that runs them is new.

## A check, step by step

<Steps label="The stages of one check">
<Step title="Analyse" tag="rlt-native">

Split into sentences, then words; tag each word with its readings (lemma and part of speech); narrow the readings with LanguageTool's disambiguation rules. <Src path="crates/rlt-native/src/lib.rs" item="NativeEngine::analyze" />, described in [Native engine](/docs/how-it-works/native-engine).

</Step>
<Step title="L1 spelling" tag="rlt-core" tone="spelling">

A word the tagger's dictionary does not know is flagged, with known words one edit away as suggestions. <Src path="crates/rlt-core/src/spell.rs" item="spelling_diagnostics" />

</Step>
<Step title="L2 grammar rules" tag="rlt-core" tone="grammar">

LanguageTool's pattern rules from `grammar.xml`, compiled to an intermediate form and matched over the tokens. <Src path="crates/rlt-core/src/matcher.rs" item="IrMatcher" />, described in [Rules and IR](/docs/how-it-works/rules-and-ir) and [Matcher](/docs/how-it-works/matcher).

</Step>
<Step title="L3 confusion pairs" tag="rlt-core" tone="statistical">

For a word that belongs to a pair that is easy to confuse (their/there, affect/effect), n-gram counts decide whether the other word fits its context much better. <Src path="crates/rlt-core/src/disambig.rs" item="ConfusionChecker" />

</Step>
<Step title="L4 neural tagger" tag="rlt-tagger" tone="neural">

A small model tags each word with an edit (keep, delete, replace, append, change case or verb form); edits it is confident about become findings. English only, and off unless asked for. <Src path="crates/rlt-tagger/src/lib.rs" item="Tagger" />

</Step>
<Step title="Merge" tag="rlt-core">

Drop suggestions equal to the text they replace, sort by position, and keep one finding where two overlap. <Src path="crates/rlt-core/src/lib.rs" item="Checker::check" />

</Step>
</Steps>

## The layers

| Layer | Finds | Needs | Runs when |
| --- | --- | --- | --- |
| L1 spelling | words the dictionary does not know | `tagger.rkyv` | always |
| L2 grammar | matches of LanguageTool's pattern rules | `grammar.rkyv`; `synth.rkyv` and `compound-rule.txt` where the language has them | always |
| L3 confusion | a real word where its pair fits better | `confusion.rkyv` | the file is present: en, de, fr, es, ru |
| L4 neural | errors the model tags | the model in `l4/` | asked for: English, in the CLI and the WebAssembly build |

Each finding records its layer as `Source::Spelling`, `Grammar`, `Statistical` or `Neural` (<Src path="crates/rlt-core/src/lib.rs" item="Source" />). The files are described in [Artifacts](/docs/how-it-works/artifacts).

## When two findings overlap

Only one is reported, chosen as LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/rules/CleanOverlappingFilter.java" tag="v6.8" lines="46-139">CleanOverlappingFilter</LtSrc> chooses (<Src path="crates/rlt-core/src/overlap.rs" item="clean_overlapping" />):

1. Of overlapping matches of one rule, only the first is kept, as in LanguageTool's `SameRuleGroupFilter`.
2. The finding with the higher priority wins. Priority comes from the rule's category and tags (<Src path="crates/rlt-lang/src/priority.rs" item="rule_priority" />); spelling has priority 0.
3. On a tie, the longer finding wins (measured in UTF-16 units, as LanguageTool measures), then the later one.
4. Findings that only touch are both kept, unless they suggest the same thing.

| | LanguageTool | here |
| --- | --- | --- |
| `picky` rules | run only at its picky level | the same: `Level::Picky` in the libraries, `--level picky` on the command line, the level switch in the demo |
| premium rules | hidden unless enabled | do not exist |

## How the layers are put together

A layer is a type, and a stack of layers is a type built from them; nothing is looked up at run time.

| Type | What it is |
| --- | --- |
| <Src path="crates/rlt-core/src/lib.rs" item="Engine" /> | analyses text and says whether a word is known (L1 asks it) |
| <Src path="crates/rlt-core/src/lib.rs" item="GrammarChecker" /> | turns an analysis into findings (L2, L3 and L4 each are one) |
| <Src path="crates/rlt-core/src/lib.rs" item="Composite" /> | an engine paired with a grammar checker |
| <Src path="crates/rlt-core/src/lib.rs" item="WithGrammar" /> | a stack with one more grammar checker after it |
| <Src path="crates/rlt-core/src/lib.rs" item="Checker" /> | runs a stack, adds L1 and merges |

The library's stack per language is `Checker<WithConfusion<Composite<NativeEngine, IrMatcher>>>` (<Src path="crates/rusty-lang-tool/src/stack.rs" find="type Stack =" />).

## Entry points

| Use | Start at | Layers |
| --- | --- | --- |
| Rust library | <Src path="crates/rusty-lang-tool/src/checker.rs" item="Checker::builder" />, then `load` and `check` | L1–L3 |
| WebAssembly | <Src path="crates/rlt-wasm/src/lib.rs" item="RltChecker" />, built `with_native`, `with_native_confusion` or `with_native_neural` | L1–L4 |
| Command line | `rlt check` (<Src path="crates/rlt-cli/src/main.rs" item="run_check" />) | L1–L4 |

## Crates

| Crate | Holds |
| --- | --- |
| <Src path="crates/rlt-core" /> | the cascade, L1, the L2 matcher, L3, the overlap filter |
| <Src path="crates/rlt-native" /> | sentence and word splitting, tagging, compounds, synthesis |
| <Src path="crates/rlt-ir" /> | the rule types and the artifact formats |
| <Src path="crates/rlt-convert" /> | LanguageTool XML to IR |
| <Src path="crates/rlt-lang" /> | one configuration per language, rule priorities |
| <Src path="crates/rlt-morfologik" /> | reads LanguageTool's morfologik dictionaries; its speller |
| <Src path="crates/rlt-spell" /> | LanguageTool's speller verdicts for en-US and de-DE |
| <Src path="crates/rlt-chunk" /> | the OpenNLP English chunker, ported |
| <Src path="crates/rlt-tagger" /> | L4 |
| <Src path="crates/rlt-engine" /> | the older nlprule engine, kept as a baseline |
| <Src path="crates/rusty-lang-tool" /> | the library: artifact download, checks, fixes |
| <Src path="crates/rlt-wasm" /> | the WebAssembly bindings |
| <Src path="crates/rlt-cli" /> | the `rlt` command |
| <Src path="xtask" /> | fetching LanguageTool, building artifacts, coverage, benchmarks |
