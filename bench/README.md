# Benchmarks against LanguageTool

`cargo xtask bench-lt` (or `just bench-lt`) times rusty-lang-tool's native library and LanguageTool on the same texts on one machine, and writes everything it measured to `results/<date>-<commit>/`.

## What is measured

The texts are LanguageTool's own `<example>` sentences for the language (from its `grammar.xml`), deduplicated and evenly sampled: 1000 sentences by default, each checked on its own, and the same sentences joined ten at a time into 100 paragraphs. Each text is one check call on one thread.

Three workers run one after another, each in its own process:

- `rusty-lang-tool`: the native library (`Checker::from_resources` and `Checker::check`), release build. Spelling, LanguageTool's grammar rules as far as we convert them, and the confusion model.
- `languagetool`: LanguageTool (the version in `build.json`) through `JLanguageTool.check`, with its default rules for the language's default variant (en-US, de-DE), default JVM settings.
- `languagetool-restricted`: the same, with every rule disabled except LanguageTool's spelling rule and the grammar subrules we compile, matched by full id (`ID[n]`). This is the closer comparison: both sides then run about the same rules.

For each worker the harness records the time from process start to ready, the load time inside the process, the first check, the per-text latency (the median over 5 measured passes, after 3 unmeasured warm-up passes), each pass's total, the number of matches, and the peak resident memory (`VmHWM`). For LanguageTool it also records the Java heap in use after a full garbage collection. Workers wait until the machine's CPUs are idle before they start. `build.json` records the commit, Rust toolchain and LanguageTool version, and `machine.json` the machine, kernel and JVM the workers ran on.

## How to read the numbers

The two checkers are not doing the same work, so a ratio between them is not a measure of how fast either implementation is.

- We run fewer rules. We compile about 97% of the pattern rules we convert from LanguageTool 6.8's English and German `grammar.xml` (5204 of 5347 and 4485 of 4618), but none of LanguageTool's rules written in Java and none of the pattern rules that need a Java filter or a construct the converter does not lower. For English, the restricted run turned off 795 of LanguageTool's 5827 active rules. It removes most of the difference; what remains is listed in its result file (`compiled_ids_unknown_to_lt`: rule ids we compile that LanguageTool's rule list does not contain, 210 for English and 3 for German).
- Our output is not LanguageTool's. Of the errors marked in LanguageTool's rule examples we reproduce about 85% in German (5725 of 6708) and 68% in English (5812 of 8531) (the oracle tests, 2026-11-23), so a check that finds less can also be a check that does less.
- LanguageTool is built for 30+ languages, a server, remote rules and user dictionaries; part of the time and memory it uses probably goes to that generality, which we do not have. This was not measured separately.
- The JVM decides its own heap size. Its peak resident memory reflects the default heap limit (a quarter of the machine's memory), not what LanguageTool needs; the heap in use after a full GC is the lower bound.
- The corpus is LanguageTool's examples: short, dense with errors, and written to trigger rules. Ordinary prose has fewer errors and would give both checkers less to do.
- Times are from one machine and one run of each worker; the passes give the spread within a run.

## Running it

```sh
cargo xtask bench-lt                                   # here; refuses to start on a busy machine
cargo xtask bench-lt --remote user@host --java PATH    # on another machine over ssh
```

`--remote` copies the release binaries, the `.rkyv` artifacts, LanguageTool's jars and the corpus to `~/bench-rlt/` on the host with rsync and runs the measuring step there under `pm run --ssh`. The host needs `pm` and a Java 21 runtime, nothing else.
