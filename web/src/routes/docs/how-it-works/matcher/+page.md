<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
  import LtSrc from "#lib/site/LtSrc.svelte";
</script>

The matcher runs every compiled rule over the analysed tokens and turns each match into a finding with its message and suggestions. It does the job of LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/rules/patterns/PatternRuleMatcher.java" tag="v6.8" lines="71-106">PatternRuleMatcher.match</LtSrc>, but compiles each rule once, at load.

## Loading: IR to compiled rules

<Src path="crates/rlt-core/src/matcher.rs" item="IrMatcher::from_rkyv_bytes" /> reads `grammar.rkyv` and compiles each rule (<Src path="crates/rlt-core/src/matcher.rs" item="compile_rule" />). A rule is skipped, never half-run, when:

- it holds an unsupported construct (see [Rules and IR](/docs/how-it-works/rules-and-ir))
- its `<filter>` class is not ported
- none of its suggestions can be rendered, and no filter makes them
- a regular expression in it does not compile

An antipattern that cannot be compiled is dropped and the rule kept: losing an antipattern costs precision, losing the rule costs recall.

Regular expressions are Java's: they are translated to Rust's syntax (<Src path="crates/rlt-core/src/java_regex.rs" item="translate" />), lookaround that Rust's `regex` lacks is handled by its own matcher (<Src path="crates/rlt-core/src/lookaround.rs" />), and identical patterns share one compiled regex (<Src path="crates/rlt-core/src/regex_cache.rs" />).

## Checking a text

<Steps label="How the matcher checks a text">
<Step title="Split into sentences" tag="SENT_START">

Each sentence starts with the zero-width `SENT_START` token the engine adds, and rules match within one sentence, as LanguageTool's do. <Src path="crates/rlt-core/src/matcher.rs" item="IrMatcher::diagnostics" />

</Step>
<Step title="Skip rules that cannot match">

A rule whose required words are not all in the sentence is not tried there, like LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/rules/patterns/PatternRule.java" tag="v6.8" lines="213-220">canBeIgnoredFor</LtSrc>. A rule with a word at a fixed place is tried only where that word stands. <Src path="crates/rlt-core/src/matcher.rs" item="TextWords" />

</Step>
<Step title="Match at each position">

Try each remaining rule at each token. Each element takes the first token it can, within what `min`, `max` and `skip` allow, and is not reconsidered if a later element fails, as in LanguageTool's <LtSrc path="languagetool-core/src/main/java/org/languagetool/rules/patterns/AbstractPatternRulePerformer.java" tag="v6.8">AbstractPatternRulePerformer</LtSrc>. <Src path="crates/rlt-core/src/matcher/scan.rs" item="Sentence::match_from" />

</Step>
<Step title="Test antipatterns">

A rule cannot match a token that one of its antipatterns covers. The antipatterns run only once a match depends on them. <Src path="crates/rlt-core/src/matcher/scan.rs" item="Sentence::covered" />

</Step>
<Step title="Run the filter">

A rule's filter keeps, rejects or rewrites the match (date checks, comma insertion, suggestion lookups). <Src path="crates/rlt-core/src/date_filter.rs" item="CompiledFilter::evaluate" />

</Step>
<Step title="Render">

Fill in the message and suggestions from the matched tokens, synthesize inflected forms, apply case, drop duplicates. A match left without a suggestion is still reported, with its message alone, unless the rule's `<message>` has `suppress_misspelled` (or its filter drops it), as in LanguageTool. <Src path="crates/rlt-core/src/matcher.rs" item="render" />

</Step>
</Steps>

The findings are then sorted by position and rule order, and the cascade resolves overlaps with the other layers ([Overview](/docs/how-it-works/overview)).

## What one token test checks

| Attribute | Holds when |
| --- | --- |
| text, `regexp` | the token's text equals it or matches it (case-folded unless the rule is case-sensitive) |
| `postag`, `postag_regexp` | one of the token's readings has that tag |
| `inflected` | the text is compared with the readings' lemmas instead |
| `negate`, `negate_pos` | the text or tag test is inverted |
| `spacebefore` | whitespace before the token is, or is not, present |
| `chunk` | the token's chunk tag matches; a token with no chunk tags passes |
| a back-reference | the token equals an earlier matched token |

A token that a disambiguation rule `immunize`d never matches a grammar rule. The test itself is <Src path="crates/rlt-core/src/matcher.rs" item="TokenMatcher::matches" />.

## Exceptions

| `scope` | Tested against |
| --- | --- |
| current (default) | the token itself |
| `previous` | the token before it |
| `next` | the token after it; when this element skips, every token it skips over |

## Filters ported so far

<Src path="crates/rlt-core/src/date_filter.rs" item="CompiledFilter::compile" /> lists them. A rule whose filter is not on the list does not run.

| Filter | Languages |
| --- | --- |
| `DateCheckFilter` | all seven |
| `NewYearDateFilter` | de, en, es, fr |
| `FutureDateFilter`, `YMDNewYearDateFilter` | de, en |
| `GermanNumberInWordFilter`, `EnglishNumberInWordFilter` | de, en |
| `OrdinalSuffixFilter`, `AdverbFilter`, `FindSuggestionsFilter`, `EnglishSuppressMisspelledSuggestionsFilter` | en |
| `InsertCommaFilter`, `RemoveUnknownCompoundsFilter`, `PotentialCompoundFilter`, `CompoundCheckFilter`, `ValidWordFilter` | de |
| `MultitokenSpellerFilter` | de, en |
| `UnderlineSpacesFilter` | all |
| `RegexAntiPatternFilter`, on `<regexp>` rules | all (<Src path="crates/rlt-core/src/matcher.rs" item="compile_regexp_rule" />) |

## Disambiguation uses the same matcher

Disambiguation rules compile and match through the same code, then change the tokens' readings instead of reporting (<Src path="crates/rlt-core/src/matcher/disambiguator.rs" item="Disambiguator" />):

- rules run in file order, one sentence at a time, each seeing the edits of those before it
- the tokens an action changes are worked out as LanguageTool does, including where an element with `min="0"` was left out (<Src path="crates/rlt-core/src/matcher/scan.rs" item="Target" />)
- `<unify>` checks that readings agree in the features a rule names, and its `unify` action keeps only those that do (<Src path="crates/rlt-core/src/matcher/unify.rs" />)
- `immunize` hides the token from grammar rules, `ignore_spelling` from the speller
