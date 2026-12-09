<script lang="ts">
  import Src from "#lib/site/Src.svelte";
  import Metric from "#lib/metrics/Metric.svelte";
  import GapSummary from "#lib/coverage/GapSummary.svelte";
  import CauseTable from "#lib/coverage/CauseTable.svelte";
</script>

Where our output still differs from LanguageTool's on its own rule examples, grouped by cause. Every count on this page comes from the coverage snapshot of <Metric of="coverage.date" /> at commit <code><Metric of="coverage.commit" /></code>, against LanguageTool <Metric of="coverage.languagetool" />; [Oracle and coverage](/docs/fidelity/coverage) says how it is measured and how to update it.

Two kinds of difference are counted:

- a gap: an incorrect example LanguageTool's `grammar.xml` rules reproduce and we do not;
- a false positive: a correct example whose rule fires in ours and not in LanguageTool.

Examples LanguageTool itself misses are not gaps, and neither are the examples we reproduce and LanguageTool does not.

## Causes

The coverage tool gives each gap one cause, the first of these checks that applies (<Src path="crates/rlt-cli/src/coverage.rs" item="Context::gap_cause" />). The side says which part of the pipeline a fix belongs in.

| Side | Cause | What happened |
|---|---|---|
| rule not run | filter not ported | the rule has a `<filter>`, a Java class, that the matcher does not implement |
| rule not run | construct not lowered | the rule uses an element the converter does not lower, such as `<unify>` |
| rule not run | needs a synthesizer | every suggestion needs an inflected form, and no synthesizer is loaded for the language |
| rule not run | no suggestion, regex not compiled | no suggestion survived lowering, or a regular expression in the rule does not compile in Rust |
| overlap | dropped for an overlapping match | our matcher reproduces it, but the overlap cleanup keeps another match that LanguageTool does not keep |
| analysis | tokenization, tags, lemmas | the matcher reproduces it on LanguageTool's analysis but not on ours; our tokens differ, or the same tokens carry other tags, or other lemmas |
| matcher | no match | not even on LanguageTool's analysis does the rule match the error |
| matcher | right place, other suggestion | on LanguageTool's analysis the rule matches the error but suggests something else: the text unchanged, the right word in another letter case, or another word |

A false positive is put on the matcher side when the rule also fires on LanguageTool's analysis, and on the analysis side when it fires only on ours (<Src path="crates/rlt-cli/src/coverage.rs" item="FalsePositiveCause" />).

## By language

Gaps, by the side of the pipeline that causes them:

<GapSummary list="gaps" />

False positives:

<GapSummary list="false_positives" />

English and German load a synthesizer (<Src path="crates/rlt-cli/src/oracle_score.rs" item="load_synthesizer" />); the other languages do not, so in them a rule whose every suggestion needs an inflected form does not run.

## English

<Metric of="coverage.en.gaps" /> gaps out of <Metric of="coverage.en.lt_grammar" /> examples LanguageTool reproduces.

<CauseTable lang="en" list="gaps" />

False positives:

<CauseTable lang="en" list="false_positives" />

## German

<Metric of="coverage.de.gaps" /> gaps out of <Metric of="coverage.de.lt_grammar" /> examples LanguageTool reproduces.

<CauseTable lang="de" list="gaps" />

False positives:

<CauseTable lang="de" list="false_positives" />

## Other languages

These are built and measured so that a change for English or German does not silently cost them; their coverage is not being worked on yet. Each table lists the gaps of one language.

### French

<Metric of="coverage.fr.gaps" /> gaps out of <Metric of="coverage.fr.lt_grammar" />; <Metric of="coverage.fr.false_positives" /> false positives.

<CauseTable lang="fr" list="gaps" />

### Spanish

<Metric of="coverage.es.gaps" /> gaps out of <Metric of="coverage.es.lt_grammar" />; <Metric of="coverage.es.false_positives" /> false positives.

<CauseTable lang="es" list="gaps" />

### Russian

<Metric of="coverage.ru.gaps" /> gaps out of <Metric of="coverage.ru.lt_grammar" />; <Metric of="coverage.ru.false_positives" /> false positives.

<CauseTable lang="ru" list="gaps" />

### Italian

<Metric of="coverage.it.gaps" /> gaps out of <Metric of="coverage.it.lt_grammar" />; <Metric of="coverage.it.false_positives" /> false positives. Italian's `grammar.xml` is small: <Metric of="coverage.it.positives" /> incorrect examples in all.

<CauseTable lang="it" list="gaps" />

### Arabic

<Metric of="coverage.ar.gaps" /> gaps out of <Metric of="coverage.ar.lt_grammar" />; <Metric of="coverage.ar.false_positives" /> false positives. LanguageTool's `grammar.xml` rules reproduce only <Metric of="coverage.ar.lt_grammar" /> of the <Metric of="coverage.ar.positives" /> incorrect Arabic examples, while any of its rules reproduce <Metric of="coverage.ar.lt_any" />, so the gap count says little here; we reproduce <Metric of="coverage.ar.ours" />.

<CauseTable lang="ar" list="gaps" />
