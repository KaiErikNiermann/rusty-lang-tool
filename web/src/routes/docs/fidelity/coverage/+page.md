<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
  import LtSrc from "#lib/site/LtSrc.svelte";
  import Metric from "#lib/metrics/Metric.svelte";
  import CoverageTable from "#lib/coverage/CoverageTable.svelte";
</script>

Every LanguageTool pattern rule ships `<example>` sentences: incorrect ones with the correction LanguageTool expects, and correct ones it must leave alone. They are the reference this project measures itself against, in two ways.

| | Oracle tests | Coverage tool |
|---|---|---|
| Compares | our checker with the corrections the examples expect | our checker with LanguageTool itself, run on the same examples |
| Answers | did a change lose reproductions or add false positives? | which examples does LanguageTool flag that we do not, and why? |
| Runs | in CI, on every change to the engine | locally, when working on fidelity: `just coverage <lang>` |
| Needs | the built artifacts | the built artifacts, Java 21+ and Gradle |
| Output | pass or fail against a floor per language | totals, causes, a verdict per example, and the snapshot on this page |
| Code | <Src path="crates/rlt-cli/tests/oracle.rs" /> | <Src path="xtask/src/coverage.rs" item="run" />, <Src path="crates/rlt-cli/src/coverage.rs" item="compare" /> |

The examples are read from each language's `grammar.xml` by <Src path="crates/rlt-convert/src/lib.rs" item="extract_examples" />, with the same walk the converter uses, so each example knows the rule it belongs to.

## Oracle tests

A test per language scores the checker on the examples and fails when the count of reproduced examples drops below a floor or the count of false positives rises above a cap. The floors and caps are written in the tests and raised by hand.

- An incorrect example counts as reproduced when any finding suggests one of its expected corrections (<Src path="crates/rlt-cli/src/oracle_score.rs" item="count_reproduced" />).
- A correct example counts as a false positive when the rule it belongs to fires on it (<Src path="crates/rlt-cli/src/oracle_score.rs" item="count_false_positives" />).
- The tests are `#[ignore]`d in the plain test suite, since they need the built artifacts. CI's `engine-oracle` job builds the English artifacts and runs them; a language whose artifacts are missing is skipped, not failed.

```bash
just oracle
```

## Coverage tool

The oracle says how many examples we reproduce; the coverage tool says how that compares with LanguageTool, which does not reproduce all of its own examples either, and attributes every difference to a cause.

<Steps label="How the coverage tool compares one language">
<Step title="Resolve LanguageTool" tag="tools/lt-runtime/">

Gradle resolves the pinned LanguageTool release for the language from Maven Central, once per version and language. <Src path="xtask/src/coverage.rs" item="ensure_runtime" />

</Step>
<Step title="Run LanguageTool on every example" tag="lt-probe.jsonl">

A small Java program runs LanguageTool on each example and prints its matches, with their rule ids and suggestions, and its analysis: tokens, readings after disambiguation and chunk tags. The result is cached by a hash of its inputs. <Src path="tools/lt-probe/LtProbe.java" />

</Step>
<Step title="Run our matcher twice" tag="ours, ours on LT">

Once on our own analysis, as the checker would, and once on LanguageTool's analysis, read back from the probe. The second run takes the analysis out of the comparison, so what is left is the converter and the matcher. <Src path="crates/rlt-cli/src/coverage.rs" item="compare" />

</Step>
<Step title="Classify each example" tag="outcomes.jsonl">

Each example gets a verdict for each side; an incorrect example LanguageTool reproduces and we do not gets a gap cause, and a correct example we flag and LanguageTool does not gets a false-positive cause (see [Known gaps](/docs/fidelity/known-gaps)). <Src path="crates/rlt-cli/src/coverage.rs" item="Context::outcome" />

</Step>
<Step title="Write the report" tag="report.json">

Totals and the causes with the rules behind them go to `target/coverage/<lang>/report.json`, one verdict per example to `outcomes.jsonl`, and a summary to the terminal. With `--record`, the totals and causes also go to `metrics/coverage/`, where this page reads them. <Src path="xtask/src/metrics.rs" item="record_coverage" />

</Step>
</Steps>

### What counts

| Side | An incorrect example is reproduced when | A correct example is flagged when |
|---|---|---|
| LanguageTool | one of its `grammar.xml` rules suggests an expected correction; rules written in Java and other rule files are counted apart | the rule the example belongs to fires |
| Ours | one of our findings from grammar rules suggests an expected correction (<Src path="crates/rlt-cli/src/coverage.rs" item="reproduces" />) | the rule the example belongs to fires |

Only grammar findings are compared (<Src path="crates/rlt-cli/src/coverage.rs" item="grammar_only" />): spelling findings are left out on both sides, since the examples test the rules, not the speller.

## Results

Snapshot of <Metric of="coverage.date" /> at commit <code><Metric of="coverage.commit" /></code>, against LanguageTool <Metric of="coverage.languagetool" />, all seven languages the converter builds. LT is LanguageTool; percentages are of the group's count.

<CoverageTable />

| Column | Meaning |
|---|---|
| LT flags, incorrect | incorrect examples LanguageTool's own `grammar.xml` rules reproduce, with its default rule set; LanguageTool does not reproduce all of its own examples in this setup, and the tool does not break down why |
| We flag, incorrect | incorrect examples our checker reproduces |
| On LT's analysis | the same matcher given LanguageTool's tokens, tags and lemmas; the distance to *We flag* is what our analysis costs |
| LT flags, correct | correct examples the owning rule fires on in LanguageTool |
| We flag, correct | correct examples the owning rule fires on in ours |

Our share can pass LanguageTool's. Both sides count a finding from any rule, not only the example's own, and the two rule sets do not reproduce the same examples: in English <Metric of="coverage.en.ours_not_lt" /> incorrect examples are reproduced by us and not by LanguageTool's `grammar.xml` rules, in German <Metric of="coverage.de.ours_not_lt" />.

- English and German are the languages being worked on.
- The other five are built and measured so that a change for one language does not silently cost another. Only English and German load a synthesizer, so in the others a rule whose every suggestion needs an inflected form does not run.

## Per-example differences

`target/coverage/<lang>/outcomes.jsonl` holds one line per example (<Src path="crates/rlt-cli/src/coverage.rs" item="Outcome" />). The fields:

| Field | For an incorrect example | For a correct example |
|---|---|---|
| `full_id` | LanguageTool's id of the owning rule, `ID[n]` within its rule group | the same |
| `lt` | LanguageTool's `grammar.xml` rules reproduce it | the owning rule fires in LanguageTool |
| `lt_any` | any LanguageTool rule reproduces it | — |
| `ours` | we reproduce it | the owning rule fires in ours |
| `ours_on_lt` | we reproduce it on LanguageTool's analysis | the same, on LanguageTool's analysis |
| `dropped_by_overlap` | our matcher reproduces it, but the overlap cleanup drops the match | — |
| `gap` | the cause, when LanguageTool reproduces it and we do not | — |
| `false_positive` | — | the cause, when we fire and LanguageTool does not |

Comparing the file before and after a change shows which examples it moved:

```bash
just coverage de
cp target/coverage/de/outcomes.jsonl before.jsonl
# change something, rebuild the artifacts, then
just coverage de
jq -c '[.idx, .ours, .gap]' before.jsonl > a.jsonl
jq -c '[.idx, .ours, .gap]' target/coverage/de/outcomes.jsonl > b.jsonl
diff a.jsonl b.jsonl
```

Examples only show findings that have a correction. `findings.jsonl` in the same folder compares the findings themselves, by rule and flagged words, and holds the ones only one side reports or only one side has a fix for. <Src path="crates/rlt-cli/src/findings.rs" item="compare" />

`--level picky` runs both sides with LanguageTool's picky rules as well and writes to `target/coverage/<lang>-picky/`. The snapshot on this page is of the default level.

## Updating this page

The numbers on this page and on [Known gaps](/docs/fidelity/known-gaps) are not written in the text: they are read at build time from the snapshot `metrics/docs.json` pins. To move them to a new measurement:

1. Commit the change being measured, so the snapshot can name its commit.
2. Rebuild the artifacts if the converter or the IR changed: `cargo xtask build-lang --lang <code>`.
3. Record each language: `just coverage <code> --record`, which writes `metrics/coverage/<date>-<commit>/<code>.json`.
4. Pin it: `just docs-metrics --coverage latest`.
5. Commit `metrics/`. The pages show the new numbers on the next build, and an older snapshot stays available to a page that names it.

How the converter does on other LanguageTool releases is on [Upstream adaptability](/docs/fidelity/adaptability). LanguageTool checks the same examples in its own test suite, in <LtSrc path="languagetool-core/src/test/java/org/languagetool/rules/patterns/PatternRuleTest.java" tag="v6.8" lines="576-578">testBadSentences</LtSrc> and <LtSrc path="languagetool-core/src/test/java/org/languagetool/rules/patterns/PatternRuleTest.java" tag="v6.8" lines="792-794">testCorrectSentences</LtSrc>.
