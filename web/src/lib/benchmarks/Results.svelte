<!--
  The benchmark charts and the full table, from the newest run in bench/results (see data.ts), plus
  the before/after comparison of our checker against the run before the matcher prefilter.
-->
<script lang="ts">
  import BarChart, { type Group, type Series } from "./BarChart.svelte";
  import { BEFORE_PREFILTER, latest, row, runs, type Checker, type Row } from "./data";

  const LANGUAGES = [
    { code: "en", label: "English" },
    { code: "de", label: "German" },
  ] as const;

  const CHECKERS: readonly (Series & { key: Checker })[] = [
    { key: "rusty-lang-tool", label: "rusty-lang-tool", color: "var(--color-series-1)" },
    {
      key: "languagetool-restricted",
      label: "LanguageTool, our rules only",
      color: "var(--color-series-3)",
    },
    { key: "languagetool", label: "LanguageTool", color: "var(--color-series-2)" },
  ];

  const before = runs.find((r) => r.id === BEFORE_PREFILTER);

  const groups = (
    pick: (r: Row) => number | null,
    spread?: (r: Row) => readonly [number, number],
  ): Group[] =>
    LANGUAGES.map(({ code, label }) => {
      const rows = CHECKERS.map((c) => [c.key, row(latest, code, c.key)] as const);
      return {
        label,
        values: Object.fromEntries(rows.map(([k, r]) => [k, r ? (pick(r) ?? undefined) : undefined])),
        ...(spread && {
          ranges: Object.fromEntries(rows.map(([k, r]) => [k, r ? spread(r) : undefined])),
        }),
      };
    });

  /** The middle half of the sentences: from the 25th to the 75th percentile of per-sentence time. */
  const quartiles = (r: Row): readonly [number, number] => [
    r.kinds.sentence.latency_ms.p25,
    r.kinds.sentence.latency_ms.p75,
  ];

  const ms = (v: number): string => `${v.toFixed(v < 10 ? 2 : 1)} ms`;
  const mib = (v: number): string => `${Math.round(v)} MiB`;

  const beforeAfter: Group[] = LANGUAGES.map(({ code, label }) => {
    const [b, a] = [row(before, code, "rusty-lang-tool"), row(latest, code, "rusty-lang-tool")];
    return {
      label,
      values: { before: b?.kinds.sentence.latency_ms.p50, after: a?.kinds.sentence.latency_ms.p50 },
      ranges: { before: b && quartiles(b), after: a && quartiles(a) },
    };
  });
</script>

{#if latest}
  <p class="setup text-sm text-ink-dim">
    Measured {latest.build.date} at commit <code>{latest.build.commit}</code> against LanguageTool
    {latest.build.languagetool}, on {latest.machine.cpu} ({latest.machine.logical_cpus} threads,
    {latest.machine.memory_gib} GiB), {latest.machine.java}. One run of each checker; per-text times
    are the median of 5 passes after 3 warm-up passes.
  </p>

  <BarChart
    title="Time to check one sentence"
    caption="Median over 1000 example sentences, in ms; shorter is faster. Whiskers span the middle half of the sentences (25th to 75th percentile), not measurement error."
    series={CHECKERS}
    groups={groups((r) => r.kinds.sentence.latency_ms.p50, quartiles)}
    format={ms}
  />

  <BarChart
    title="Peak memory"
    caption="Peak resident set size of the process, in MiB, one measurement each; the JVM's heap grows to its default limit, so LanguageTool's heap after a full GC (table) is its lower bound"
    series={CHECKERS}
    groups={groups((r) => r.peak_rss_mib)}
    format={mib}
  />

  {#if before && before.id !== latest.id}
    <BarChart
      title="rusty-lang-tool before and after the rule prefilter"
      caption="Median time per sentence, in ms, at {before.build.commit} and at {latest.build.commit}, same machine; whiskers span the 25th to 75th percentile"
      series={[
        { key: "before", label: `at ${before.build.commit}`, color: "var(--color-series-before)" },
        { key: "after", label: `at ${latest.build.commit}`, color: "var(--color-series-1)" },
      ]}
      groups={beforeAfter}
      format={ms}
    />
  {/if}

  <div class="table-scroll">
    <table>
      <thead>
        <tr>
          <th>Language</th>
          <th>Checker</th>
          <th class="num">Ready, ms</th>
          <th class="num">Sentence p50, ms</th>
          <th class="num">p90</th>
          <th class="num">Paragraph p50, ms</th>
          <th class="num">Peak RSS, MiB</th>
          <th class="num">Heap after GC, MiB</th>
          <th class="num">Matches, sentences</th>
        </tr>
      </thead>
      <tbody>
        {#each LANGUAGES as l (l.code)}
          {#each CHECKERS as c (c.key)}
            {@const r = row(latest, l.code, c.key)}
            {#if r}
              <tr>
                <td class="name">{l.label}</td>
                <td class="name">{c.label}</td>
                <td class="num">{Math.round(r.ready_ms)}</td>
                <td class="num">{r.kinds.sentence.latency_ms.p50.toFixed(2)}</td>
                <td class="num">{r.kinds.sentence.latency_ms.p90.toFixed(2)}</td>
                <td class="num">{r.kinds.paragraph.latency_ms.p50.toFixed(1)}</td>
                <td class="num">{Math.round(r.peak_rss_mib)}</td>
                <td class="num">{r.heap_used_after_gc_mib === null ? "" : Math.round(r.heap_used_after_gc_mib)}</td>
                <td class="num">{r.kinds.sentence.matches}</td>
              </tr>
            {/if}
          {/each}
        {/each}
      </tbody>
    </table>
  </div>
{:else}
  <p>No benchmark results in <code>bench/results/</code> yet.</p>
{/if}

<style>
  .name {
    white-space: nowrap;
  }

  .num {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
    text-align: end;
  }
</style>
