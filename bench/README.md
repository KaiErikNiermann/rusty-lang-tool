# Benchmarks against LanguageTool

`cargo xtask bench-lt` (or `just bench-lt`) times rusty-lang-tool's native library and LanguageTool on the same texts on one machine, and writes everything it measured to `results/<date>-<commit>/`.

## What is measured

The texts are LanguageTool's own `<example>` sentences for the language (from its `grammar.xml`), deduplicated and evenly sampled: 1000 sentences by default, each checked on its own, and the same sentences joined ten at a time into 100 paragraphs. Each text is one check call on one thread.

Up to four workers run one after another, each in its own process, three processes per checker by default (`--repeats`), interleaved so drift over a run hits every checker alike:

- `rusty-lang-tool`: the native library (`Checker::from_resources` and `Checker::check`), release build. Spelling, LanguageTool's grammar rules as far as we convert them, and the confusion model.
- `languagetool`: LanguageTool (the version in `build.json`) through `JLanguageTool.check`, with its default rules for the language's default variant (en-US, de-DE), default JVM settings.
- `languagetool-restricted`: the same, with every rule disabled except LanguageTool's spelling rule and the grammar subrules we compile, matched by full id (`ID[n]`). This is the closer comparison: both sides then run about the same rules.
- `harper` (English only, when `bench/harper-worker` is built): Harper (`harper-core`, version pinned in its `Cargo.toml`) with its curated dictionary and default rules for American English, plain-text parsing. A different checker with its own rules, for scale rather than like-for-like comparison.

For each worker the harness records the time from process start to ready, the load time inside the process, the first check, the per-text latency (the median over 5 measured passes, after 3 unmeasured warm-up passes), every pass's total including the warm-up passes (the first of them is the cold pass: for LanguageTool, before the JVM has compiled its busy code), the number of matches, the resident memory at ready (`VmRSS`) and the peak (`VmHWM`). For LanguageTool it also records the Java heap in use after a full garbage collection. The summary gives figures measured once per process as the median and range over the processes.

With `--scaling`, it also checks texts of 250 to 64 000 characters (three per size, built from the same sentences), one size per process so the peak memory belongs to that size, and writes `scaling.json`: time per check, peak memory and its growth from ready, per checker, language and size. Workers wait until the machine's CPUs are idle before they start. `build.json` records the commit, Rust toolchain and LanguageTool version, and `machine.json` the machine, kernel and JVM the workers ran on.

## How to read the numbers

The two checkers are not doing the same work, so a ratio between them is not a measure of how fast either implementation is.

- We run fewer rules. We compile most of the pattern rules we convert from LanguageTool's English and German `grammar.xml` (each run's `<lang>/rules.json` has the counts), but none of LanguageTool's rules written in Java and none of the pattern rules that need a Java filter we have not ported or a construct the converter does not lower. The restricted run turns off every other rule (`active_rules_before` and `active_rules_after` in its result files); what remains of the difference is listed there too (`compiled_ids_unknown_to_lt`: rule ids we compile that LanguageTool's rule list does not contain).
- Our output is not LanguageTool's. We reproduce only part of the errors marked in LanguageTool's rule examples (`cargo xtask coverage --lang <code> --record` writes the counts to `metrics/coverage/`; the docs' benchmarks page quotes the current ones), so a check that finds less can also be a check that does less.
- LanguageTool is built for 30+ languages, a server, remote rules and user dictionaries; part of the time and memory it uses probably goes to that generality, which we do not have. This was not measured separately.
- The JVM decides its own heap size. Its peak resident memory reflects the default heap limit (a quarter of the machine's memory), not what LanguageTool needs; the heap in use after a full GC is the lower bound.
- The corpus is LanguageTool's examples: short, dense with errors, and written to trigger rules. Ordinary prose has fewer errors and would give both checkers less to do.
- Times are from one machine; the ranges come from three processes per checker and the passes within each, so they show the variation of that machine, not of other hardware.

## Running it

```sh
cargo xtask bench-lt --scaling                         # here; waits for idle CPUs before each worker
cargo xtask bench-lt --remote user@host --java PATH    # on another machine over ssh
```

`--remote` copies the release binaries (Harper's worker too, when built), the `.rkyv` artifacts, LanguageTool's jars and the corpus to `~/bench-rlt/` on the host with rsync and runs the measuring step there under `pm run --ssh`. The host needs `pm` and a Java 21 runtime, nothing else.

## Quoting a run in the docs

The docs site reads every number it quotes from committed results instead of from its text: `metrics/docs.json` names the benchmark run in `bench/results/` and the coverage snapshot in `metrics/coverage/` that its pages report, and `just docs-metrics --bench <id|latest> --coverage <id|latest>` changes it. A page quotes a number with `<Metric of="…" />` (`web/src/lib/metrics/index.ts` lists the names); an unknown name or run fails the build.
