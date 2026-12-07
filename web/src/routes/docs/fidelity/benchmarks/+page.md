<script lang="ts">
  import Results from "#lib/benchmarks/Results.svelte";
  import Metric from "#lib/metrics/Metric.svelte";
</script>

How long rusty-lang-tool, LanguageTool and Harper take to check the same texts on the same machine, and how much memory each uses. Read the numbers as checkers doing different amounts of work, not as one implementation being faster than another: the list below says what differs.

## How to read these numbers

- *We run fewer rules than LanguageTool.* We compile about <Metric of="bench.compiled_share" />% of the pattern rules we convert from LanguageTool's English and German rule files, but none of LanguageTool's rules written in Java, and of the pattern rules that need a Java filter only those whose filter we have ported. The hatched bar, LanguageTool with only the rules we compile (and its speller) switched on, is the closer comparison.
- *We do not find the same things.* Of the errors marked in LanguageTool's rule examples, we reproduce about <Metric of="coverage.de.reproduced" />% in German and <Metric of="coverage.en.reproduced" />% in English (<Metric of="coverage.date" />) (see [Oracle and coverage](/docs/fidelity/coverage)). The match counts in the table differ for the same reason.
- *LanguageTool does more than check.* It is built for 30+ languages, a server, remote rules and user dictionaries; part of its time and memory probably goes there. This was not measured separately.
- *Harper is a different checker, not another implementation of the same rules.* It is English only, with its own rule set (American English, its curated dictionary and default rules, spelling included). Its numbers say what a checker of its design costs on these texts; its matches are not comparable with LanguageTool's one for one.
- *The JVM sizes its own heap.* LanguageTool's peak memory follows the JVM's default heap limit; the heap in use after a full garbage collection, in the table, is a lower bound for what it needs.
- *The texts are LanguageTool's examples*: short, dense with errors, written to trigger rules. Ordinary prose gives every checker less to do.

All run single-threaded, one text per call: the native Rust libraries (not the WebAssembly build) and LanguageTool's `JLanguageTool.check` in a JVM.

## Cold and warm

LanguageTool runs on the JVM, which interprets its code at first and compiles the busy parts while it runs, so its first checks are slower than later ones. The main charts report the warmed-up state: 3 unmeasured passes over the corpus come first. The first-pass chart shows what a short-lived process pays instead, and the start-up chart the time before the first check can run (for LanguageTool including the JVM's own start). Our library and Harper are compiled ahead of time; their first pass is slower only by what their caches have not seen yet.

<Results />

## Method

The texts are 1000 example sentences from LanguageTool's `grammar.xml` for each language, deduplicated and evenly sampled, checked one at a time, and the same sentences joined ten at a time into 100 paragraphs. Each checker runs in its own process, three processes per checker interleaved, one process at a time, each starting only when the machine's CPUs are idle. "Ready" is the time from starting the process to the first check being possible, including loading the language. The scaling run uses texts of 250 to 64 000 characters built from the same sentences, one size per process. The harness is `cargo xtask bench-lt` (`bench/README.md` in the repository); every run's raw results and setup are kept in `bench/results/`.

The scaling run found a fault of ours: we searched for each match's exceptions (LanguageTool's antipatterns) from the start of the text, so long texts took time growing with the square of their length (4.3 s for 64 000 characters). It now searches only the positions an exception could reach (a090e5b); the run above is from after the fix.

Long texts also paid for rules that cannot match: a rule was skipped only when a word it needs was missing from the whole text, and a long text holds most words somewhere. Rules are now skipped sentence by sentence (0673dc2), which changed no match in the coverage examples. Ten-sentence paragraphs took <Metric of="bench.en.rusty-lang-tool.paragraph.p50" run="2026-11-24-9eaffa9" digits={1} /> ms in English and <Metric of="bench.de.rusty-lang-tool.paragraph.p50" run="2026-11-24-9eaffa9" digits={1} /> ms in German before (at 9eaffa9) and <Metric of="bench.en.rusty-lang-tool.paragraph.p50" run="2026-11-24-0673dc2" digits={1} /> ms and <Metric of="bench.de.rusty-lang-tool.paragraph.p50" run="2026-11-24-0673dc2" digits={1} /> ms after; texts of 64 000 characters went from <Metric of="scaling.en.rusty-lang-tool.64000.time_ms" run="2026-11-24-9eaffa9" digits={2} scale={1000} /> s to <Metric of="scaling.en.rusty-lang-tool.64000.time_ms" run="2026-11-24-0673dc2" digits={2} scale={1000} /> s in English and from <Metric of="scaling.de.rusty-lang-tool.64000.time_ms" run="2026-11-24-9eaffa9" digits={2} scale={1000} /> s to <Metric of="scaling.de.rusty-lang-tool.64000.time_ms" run="2026-11-24-0673dc2" digits={2} scale={1000} /> s in German; single sentences stayed at <Metric of="bench.en.rusty-lang-tool.sentence.p50" run="2026-11-24-0673dc2" digits={1} /> and <Metric of="bench.de.rusty-lang-tool.sentence.p50" run="2026-11-24-0673dc2" digits={1} /> ms. The English match count rose from <Metric of="bench.en.rusty-lang-tool.sentence.matches" run="2026-11-24-9eaffa9" /> to <Metric of="bench.en.rusty-lang-tool.sentence.matches" run="2026-11-24-0673dc2" /> in the same interval because of English filters ported in between (date checks, ordinal suffixes and adverbs: 6ea773e, 1c48db3), not because of the prefilter.
