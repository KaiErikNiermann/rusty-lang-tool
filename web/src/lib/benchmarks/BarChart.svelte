<!--
  Horizontal grouped bars: one group per row label (a language), one bar per series, the value
  printed at each bar's end. Bars share one scale from zero across the chart. Drawn with a CSS grid
  rather than an SVG, so text keeps the page's type scale at every width.
-->
<script lang="ts">
  export interface Series {
    readonly key: string;
    readonly label: string;
    /** A colour token, e.g. `var(--color-series-1)`. */
    readonly color: string;
  }

  export interface Group {
    readonly label: string;
    readonly values: Readonly<Record<string, number | undefined>>;
  }

  interface Props {
    title: string;
    /** What the numbers are, shown under the title ("ms per sentence, median; lower is faster"). */
    caption: string;
    series: readonly Series[];
    groups: readonly Group[];
    format: (value: number) => string;
  }

  let { title, caption, series, groups, format }: Props = $props();

  const max = $derived(
    Math.max(
      0,
      ...groups.flatMap((g) => series.map((s) => g.values[s.key] ?? 0)),
    ),
  );
  const share = (value: number): string => `${max > 0 ? (value / max) * 100 : 0}%`;
</script>

<figure class="chart">
  <figcaption class="flex flex-col gap-1">
    <span class="text-sm font-semibold text-ink">{title}</span>
    <span class="text-xs text-ink-dim">{caption}</span>
  </figcaption>
  {#if series.length > 1}
    <ul class="legend" aria-label="Series">
      {#each series as s (s.key)}
        <li class="flex items-center gap-1.5 text-xs text-ink-dim">
          <span class="swatch" style:--bar-color={s.color} aria-hidden="true"></span>{s.label}
        </li>
      {/each}
    </ul>
  {/if}
  <div class="groups">
    {#each groups as g (g.label)}
      <div class="group" role="group" aria-label={g.label}>
        <span class="text-xs font-semibold text-ink">{g.label}</span>
        {#each series as s (s.key)}
          {@const value = g.values[s.key]}
          {#if value !== undefined}
            <div class="bar-row" title="{g.label}, {s.label}: {format(value)}">
              <span class="sr-only">{s.label}</span>
              <span class="bar" style:--bar-color={s.color} style:--bar-share={share(value)}></span>
              <span class="value text-xs text-ink">{format(value)}</span>
            </div>
          {/if}
        {/each}
      </div>
    {/each}
  </div>
</figure>

<style>
  .chart {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-4);
    border: var(--hairline);
    border-radius: var(--radius-doc);
    background: var(--color-raised);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-4);
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .swatch {
    flex: none;
    inline-size: var(--space-3);
    block-size: var(--space-3);
    border-radius: var(--radius-bar);
    background: var(--bar-color);
  }

  .groups {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: var(--bar-gap);
  }

  /* The bar and its value on one line; the longest bar leaves room for its value. */
  .bar-row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .bar {
    flex: none;
    inline-size: calc(var(--bar-share) * var(--bar-reach));
    min-inline-size: var(--bar-gap);
    block-size: var(--bar-thickness);
    border-start-end-radius: var(--radius-bar);
    border-end-end-radius: var(--radius-bar);
    background: var(--bar-color);
  }

  .value {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
</style>
