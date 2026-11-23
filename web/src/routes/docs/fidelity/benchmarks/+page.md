<script lang="ts">
  import Results from "#lib/benchmarks/Results.svelte";
</script>

How long rusty-lang-tool and LanguageTool take to check the same texts on the same machine, and how much memory each uses. Read the numbers as two checkers doing different amounts of work, not as one implementation being faster than another: the list below says what differs.

## How to read these numbers

- **We run fewer rules.** We compile about 97% of the pattern rules we convert from LanguageTool's English and German rule files, but none of LanguageTool's rules written in Java and none of the pattern rules that need a Java filter. The middle bar, LanguageTool with only the rules we compile (and its speller) switched on, is the closer comparison.
- **We do not find the same things.** Of the errors marked in LanguageTool's rule examples, we reproduce about 85% in German and 68% in English (see [Oracle and coverage](/docs/fidelity/coverage)). The match counts in the table differ for the same reason.
- **LanguageTool does more than check.** It is built for 30+ languages, a server, remote rules and user dictionaries; part of its time and memory probably goes there. This was not measured separately.
- **The JVM sizes its own heap.** LanguageTool's peak memory follows the JVM's default heap limit; the heap in use after a full garbage collection, in the table, is a lower bound for what it needs.
- **The texts are LanguageTool's examples**: short, dense with errors, written to trigger rules. Ordinary prose gives both checkers less to do.

Both run single-threaded, one text per call: the native Rust library (not the WebAssembly build) and LanguageTool's `JLanguageTool.check` in a warmed-up JVM.

<Results />

## Method

The texts are 1000 example sentences from LanguageTool's `grammar.xml` for each language, deduplicated and evenly sampled, checked one at a time, and the same sentences joined ten at a time into 100 paragraphs. Each checker runs in its own process, one after another, and starts only when the machine's CPUs are idle. "Ready" is the time from starting the process to the first check being possible, including loading the language. The harness is `cargo xtask bench-lt` (`bench/README.md` in the repository); every run's raw results and setup are kept in `bench/results/`.
