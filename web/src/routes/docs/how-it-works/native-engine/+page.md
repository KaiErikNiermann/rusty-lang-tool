<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
  import LtSrc from "#lib/site/LtSrc.svelte";
</script>

The native engine turns text into the tokens every layer reads: sentences, words, and each word's readings. It follows LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/JLanguageTool.java" tag="v6.8" lines="1765-1782">getAnalyzedSentence</LtSrc> step for step, reading the same data files.

## Analysis, step by step

All in <Src path="crates/rlt-native/src/lib.rs" item="NativeEngine::analyze" />, once per sentence.

<Steps label="How the engine analyses a sentence">
<Step title="Split into sentences" tag="segment.srx">

LanguageTool's SRX rules decide where sentences end, as its <LtSrc path="languagetool-core/src/main/java/org/languagetool/tokenizers/SRXSentenceTokenizer.java" tag="v6.8">SRXSentenceTokenizer</LtSrc> does: a position where a break rule matches ends a sentence unless a no-break rule listed before it matches there too. Only the language's own rule sets are kept in memory. <Src path="crates/rlt-native/src/srx.rs" item="Segmenter" />

</Step>
<Step title="Open the sentence" tag="SENT_START">

A zero-width `SENT_START` token goes first, because LanguageTool's rules anchor on it.

</Step>
<Step title="Split into words">

One of three tokenizers, chosen by the language: a port of LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/tokenizers/WordTokenizer.java" tag="v6.8" lines="117-124">WordTokenizer</LtSrc>, a port of its English one, or a plain split on word characters. Elided articles such as French `l'` are split off where the language has them. <Src path="crates/rlt-native/src/lib.rs" item="tokenize_words" />

</Step>
<Step title="Tag" tag="tagger.rkyv">

Look each word up in the POS dictionary for its readings, each a lemma and a tag. German compounds the dictionary lacks take the readings of their last part. <Src path="crates/rlt-native/src/words.rs" item="WordAnalyzer::tag" />

</Step>
<Step title="Chunk" tag="English">

Mark noun and verb phrases with the OpenNLP chunker LanguageTool uses, ported to Rust, before disambiguation as in LanguageTool. <Src path="crates/rlt-native/src/lib.rs" item="add_chunk_tags" />

</Step>
<Step title="Close the sentence" tag="SENT_END">

The last token gets the `SENT_END` tag.

</Step>
<Step title="Disambiguate" tag="disambig.rkyv">

LanguageTool's disambiguation rules remove, narrow or add readings, and mark tokens grammar rules must not touch; the rules run through the grammar matcher ([Matcher](/docs/how-it-works/matcher)). Number and punctuation tags come from these rules or the dictionary, as in LanguageTool, not from the tagger. <Src path="crates/rlt-core/src/matcher/disambiguator.rs" item="Disambiguator::disambiguate" />

</Step>
</Steps>

The result is one flat list of tokens, sentence after sentence (<Src path="crates/rlt-core/src/lib.rs" item="Analysis" />). Each <Src path="crates/rlt-core/src/lib.rs" item="Token" /> has its text, byte span, readings (lemma and tag pairs), chunk tags, and whether grammar rules or the speller must leave it alone.

## Per language

<Src path="crates/rlt-lang/src/lib.rs" item="LangConfig" /> sets everything that differs, so the engine holds no language-specific branches of its own.

| Setting | Chooses |
| --- | --- |
| `word_tokenizer` | the generic, LanguageTool or English word tokenizer |
| `word_tagger` | plain dictionary lookup, or English's, which also tries the lowercase form, an all-caps word capitalized, and `-in'` as `-ing` |
| `normalization` | whether combining marks are stripped before lookup |
| `sentence_start_lowercase` | whether a sentence's first word also gets its lowercase readings (German) |
| `elision` | the clitics split off a word (French, Italian) |
| `compounds` | how unknown compounds are split (German) |
| `global_disambiguation` | whether LanguageTool's disambiguation rules for all languages run after the language's own (en, de, fr, es) |
| `lt_chunker` | whether LanguageTool has a chunker for the language, which decides how `chunk` tests treat a token without chunk tags |
| `synth` | where the synthesis dictionary comes from, if any |

## The dictionaries

| Data | From LanguageTool | Read by |
| --- | --- | --- |
| POS dictionary | morfologik `.dict` and `.info`, rebuilt into an FST with interned lemma and tag tables | <Src path="crates/rlt-native/src/tagger.rs" item="Tagger" /> |
| synthesis dictionary | morfologik `.dict` keyed by lemma and tag, plus the added and removed form lists | <Src path="crates/rlt-native/src/synth.rs" item="DictSynthesizer" /> |
| speller dictionaries (en-US, de-DE) | morfologik and Hunspell files and word lists | <Src path="crates/rlt-spell/src/lib.rs" item="LtSpelling" /> |
| chunker models (English) | OpenNLP 1.9.4 maxent models | <Src path="crates/rlt-chunk/src/english.rs" item="EnglishChunker" /> |

The morfologik formats (CFSA2 and FSA5 automata) are read by <Src path="crates/rlt-morfologik" />, written for this project; LanguageTool's Java reader is not used.

## Synthesis

A suggestion can ask for a word in another form: `<match no="1" postag="VBD"/>` wants the past tense of the first matched token. <Src path="crates/rlt-native/src/synth.rs" item="DictSynthesizer::lookup" /> finds the forms for a lemma and tag, as LanguageTool's `BaseSynthesizer` does, and builds German compounds' forms from their last part. Every form found becomes a suggestion.

## Spelling data

Two different things check spelling:

| | Checks | Used by |
| --- | --- | --- |
| L1 | a word is not in the POS dictionary | every language, the library and the browser ([Overview](/docs/how-it-works/overview)) |
| <Src path="crates/rlt-spell" /> | LanguageTool's own verdict, from its speller dictionaries, for en-US and de-DE | grammar rules' filters that ask whether a word is misspelled, in the CLI |

## The nlprule baseline

<Src path="crates/rlt-engine" /> wraps [nlprule](https://github.com/bminixhofer/nlprule), which runs LanguageTool 5.2's English rules from its own binary files. It was the first engine; it stays as a baseline for differential tests and benchmarks, and as `--engine nlprule` in the CLI. The library does not depend on it, and the web app's WebAssembly build leaves it out (`rlt-wasm` without its default `nlprule` feature).
