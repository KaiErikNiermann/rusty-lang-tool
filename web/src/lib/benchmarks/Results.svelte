<!--
  The benchmark charts and the full table, from the newest run in bench/results (see data.ts): time
  per sentence, the cold first pass against warm passes, start-up, peak memory, our checker before
  and after the matcher prefilters, and how time and memory scale with text size.
-->
<script lang="ts">
  import BarChart, { type Group, type Series } from "./BarChart.svelte";
  import { BEFORE_PREFILTER, latest, row, runs, type Checker, type Row } from "./data";
  import ScalingChart from "./ScalingChart.svelte";

  const LANGUAGES = [
    { code: "en", label: "English" },
    { code: "de", label: "German" },
  ] as const;

  const CHECKERS: readonly (Series & { key: Checker })[] = [
    { key: "rusty-lang-tool", label: "rusty-lang-tool", color: "var(--color-series-1)" },
    {
      key: "languagetool-restricted",
      label: "LanguageTool, our rules only",
      color: "var(--color-series-2)",
      hatch: true,
    },
    { key: "languagetool", label: "LanguageTool", color: "var(--color-series-2)" },
    { key: "harper", label: "Harper (English only)", color: "var(--color-series-3)" },
  ];

  /** The checkers the latest run measured, in the order above. */
  const measured = CHECKERS.filter((c) => latest?.rows.some((r) => r.checker === c.key));
  const before = runs.find((r) => r.id === BEFORE_PREFILTER);
  const scalingRun = runs.findLast((r) => r.scaling.length > 0);

  type Pick = (r: Row) => number | null | undefined;
  type Spread = (r: Row) => readonly [number, number] | undefined;

  /** One group per language and per entry of `variants` (a label suffix and its pickers). */
  const groups = (variants: readonly (readonly [string, Pick, Spread?])[]): Group[] =>
    LANGUAGES.flatMap(({ code, label }) =>
      variants.map(([suffix, pick, spread]) => {
        const rows = measured.map((c) => [c.key, row(latest, code, c.key)] as const);
        return {
          label: suffix ? `${label}, ${suffix}` : label,
          values: Object.fromEntries(rows.map(([k, r]) => [k, r ? (pick(r) ?? undefined) : undefined])),
          ...(spread && {
            ranges: Object.fromEntries(rows.map(([k, r]) => [k, r ? spread(r) : undefined])),
          }),
        };
      }),
    );

  /** The middle half of the sentences: from the 25th to the 75th percentile of per-sentence time. */
  const quartiles = (r: Row): readonly [number, number] => [
    r.kinds.sentence.latency_ms.p25,
    r.kinds.sentence.latency_ms.p75,
  ];
  const range = (s: { min: number; max: number } | null | undefined) =>
    s ? ([s.min, s.max] as const) : undefined;
  const hasCold = latest?.rows.some((r) => r.kinds.sentence.cold_ms_per_text) ?? false;

  /** Fewer decimals for larger times: 1.61, 24.4, 1580 (ms). */
  const ms = (v: number): string => {
    if (v < 10) return v.toFixed(2);
    return v < 100 ? v.toFixed(1) : String(Math.round(v));
  };
  const mib = (v: number): string => String(Math.round(v));
  const num = (v: number | undefined, digits: number): string =>
    v === undefined ? "" : v.toFixed(digits);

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
  <p class="text-sm text-ink-dim">
    Measured {latest.build.date} at commit <code>{latest.build.commit}</code> against LanguageTool
    {latest.build.languagetool}, on {latest.machine.cpu} ({latest.machine.logical_cpus} threads,
    {latest.machine.memory_gib} GiB), {latest.machine.java}. Each checker ran in {latest.rows[0]?.repeats ??
      1} separate processes; per-text times are the median of 5 passes after 3 warm-up passes, then the
    median over the processes.
  </p>

  <BarChart
    title="Time to check one sentence"
    caption="Median over 1000 example sentences, in ms, after warm-up; shorter is faster. Whiskers span the middle half of the sentences (25th to 75th percentile), not measurement error."
    series={measured}
    groups={groups([["", (r) => r.kinds.sentence.latency_ms.p50, quartiles]])}
    format={ms}
    unit="ms"
  />

  {#if hasCold}
    <BarChart
      title="The first pass against later passes"
      caption="Mean time per sentence, in ms, in the first pass over the corpus (right after loading: the JVM still interprets and compiles LanguageTool's code, caches are empty) and in the measured passes after 3 warm-up passes. Whiskers span the processes (first pass) and the passes (warmed up)."
      series={measured}
      groups={groups([
        ["first pass", (r) => r.kinds.sentence.cold_ms_per_text?.median, (r) => range(r.kinds.sentence.cold_ms_per_text)],
        ["warmed up", (r) => r.kinds.sentence.warm_ms_per_text?.median, (r) => range(r.kinds.sentence.warm_ms_per_text)],
      ])}
      format={ms}
    unit="ms"
    />
  {/if}

  <BarChart
    title="Start-up"
    caption="Time from starting the process to the first check being possible, in ms (for LanguageTool the JVM's start included). Whiskers span the processes."
    series={measured}
    groups={groups([["", (r) => r.ready_ms, (r) => r.ready_ms_range]])}
    format={ms}
    unit="ms"
  />

  <BarChart
    title="Peak memory"
    caption="Peak resident set size of the process, in MiB. Whiskers span the processes. The JVM's heap grows to its default limit, so LanguageTool's heap after a full GC (table) is its lower bound."
    series={measured}
    groups={groups([["", (r) => r.peak_rss_mib, (r) => r.peak_rss_mib_range]])}
    format={mib}
    unit="MiB"
  />

  {#if before && before.id !== latest.id}
    <BarChart
      title="rusty-lang-tool before and after the matcher prefilters"
      caption="Median time per sentence, in ms, at {before.build.commit} and at {latest.build.commit}, same machine; whiskers span the 25th to 75th percentile"
      series={[
        { key: "before", label: `at ${before.build.commit}`, color: "var(--color-series-before)" },
        { key: "after", label: `at ${latest.build.commit}`, color: "var(--color-series-1)" },
      ]}
      groups={beforeAfter}
      format={ms}
    unit="ms"
    />
  {/if}

  <div class="table-scroll">
    <table>
      <thead>
        <tr>
          <th>Language</th>
          <th>Checker</th>
          <th class="num">Ready, ms</th>
          <th class="num">First pass, ms/sentence</th>
          <th class="num">Warm, ms/sentence</th>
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
          {#each measured as c (c.key)}
            {@const r = row(latest, l.code, c.key)}
            {#if r}
              <tr>
                <td class="name">{l.label}</td>
                <td class="name">{c.label}</td>
                <td class="num">{Math.round(r.ready_ms)}</td>
                <td class="num">{num(r.kinds.sentence.cold_ms_per_text?.median, 2)}</td>
                <td class="num">{num(r.kinds.sentence.warm_ms_per_text?.median, 2)}</td>
                <td class="num">{r.kinds.sentence.latency_ms.p50.toFixed(2)}</td>
                <td class="num">{r.kinds.sentence.latency_ms.p90.toFixed(2)}</td>
                <td class="num">{r.kinds.paragraph.latency_ms.p50.toFixed(1)}</td>
                <td class="num">{Math.round(r.peak_rss_mib)}</td>
                <td class="num">{num(r.heap_used_after_gc_mib ?? undefined, 0)}</td>
                <td class="num">{r.kinds.sentence.matches}</td>
              </tr>
            {/if}
          {/each}
        {/each}
      </tbody>
    </table>
  </div>

  {#if scalingRun}
    <h2 id="scaling">Scaling with text size</h2>
    <p>
      Texts of 250 to 64 000 characters, three per size, built from the same example sentences and
      checked in one call each. Every size runs in its own processes, so the peak memory is that of a
      process checking texts of that size. Measured {scalingRun.build.date} at commit
      <code>{scalingRun.build.commit}</code>; points are medians, whiskers span the samples and
      processes.
    </p>
    {#each LANGUAGES as l (l.code)}
      {@const rows = scalingRun.scaling.filter((r) => r.language === l.code)}
      {#if rows.length > 0}
        <ScalingChart
          title="{l.label}: time and memory by text length"
          caption="Above the axis: time per check (log scale). Below it: peak memory of the process. Text length on a log scale. Whiskers span the samples and processes; a range too narrow to reach past its point is in the point's tooltip instead."
          series={CHECKERS.filter((c) => !c.hatch)}
          {rows}
        />
      {/if}
    {/each}
  {/if}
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
