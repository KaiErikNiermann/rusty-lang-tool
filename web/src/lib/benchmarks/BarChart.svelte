<!--
  Horizontal grouped bars: one group per row label (a language), one bar per series, the value
  printed at each bar's end. A group may give a range per series, drawn as a whisker over the bar
  (what the range means is the caption's to say). Bars, whiskers and labels share one scale from
  zero across the chart. Drawn with CSS rather than an SVG, so text keeps the page's type scale.
-->
<script lang="ts">
  export interface Series {
    readonly key: string;
    readonly label: string;
    /** A colour token, e.g. `var(--color-series-1)`. */
    readonly color: string;
    /** Diagonal stripes: a variant of another series' entity in that series' colour. */
    readonly hatch?: boolean;
  }

  export interface Group {
    readonly label: string;
    readonly values: Readonly<Record<string, number | undefined>>;
    /** Optional `[low, high]` per series key, drawn as a whisker. */
    readonly ranges?: Readonly<Record<string, readonly [number, number] | undefined>>;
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
      ...groups.flatMap((g) =>
        series.map((s) => Math.max(g.values[s.key] ?? 0, g.ranges?.[s.key]?.[1] ?? 0)),
      ),
    ),
  );
  /** A value's fraction of the scale, 0 to 1; CSS multiplies it by the room left for marks. */
  const share = (value: number): number => (max > 0 ? value / max : 0);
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
          <span class="swatch" class:hatch={s.hatch} style:--bar-color={s.color} aria-hidden="true"
          ></span>{s.label}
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
          {@const given = g.ranges?.[s.key]}
          <!-- A range without width (one process, one sample) draws no whisker. -->
          {@const range = given && given[1] > given[0] ? given : undefined}
          {#if value !== undefined}
            {@const spread = range ? `, range ${format(range[0])} to ${format(range[1])}` : ""}
            <div class="bar-row" title="{g.label}, {s.label}: {format(value)}{spread}">
              <span class="sr-only">{s.label}{spread}</span>
              <span
                class="bar"
                class:hatch={s.hatch}
                style:--bar-color={s.color}
                style:--bar-share={share(value)}
              ></span>
              {#if range}
                {#each ["whisker-halo", "whisker"] as part (part)}
                  <span
                    class={part}
                    aria-hidden="true"
                    style:--from={share(range[0])}
                    style:--to={share(range[1])}
                  ></span>
                {/each}
              {/if}
              <span class="value text-xs text-ink" style:--at={share(Math.max(value, range?.[1] ?? 0))}
                >{format(value)}</span
              >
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

  /* Bar, whisker and value stacked in one grid cell and placed along the row by their share of
     the scale, which spans the row less a fixed room for the longest value's label. */
  .bar-row {
    display: grid;
    align-items: center;
  }

  .bar-row > * {
    grid-area: 1 / 1;
  }

  .bar {
    inline-size: calc((100% - var(--value-room)) * var(--bar-share));
    min-inline-size: var(--bar-gap);
    block-size: var(--bar-thickness);
    border-start-end-radius: var(--radius-bar);
    border-end-end-radius: var(--radius-bar);
    background: var(--bar-color);
  }

  /* A line from low to high with end caps, in the ink colour, over a halo: the same shape
     --whisker-ring larger on every side, in the chart's surface colour, so the part over a dark bar
     stays visible. Borders and backgrounds rather than a drop-shadow filter: Firefox rasterises a
     filtered element on its own surface and snapped the line up to 0.48 device px off the bar's
     centre (scripts/pixel-centre, 2026-11-23); plain boxes snap like the bar does. */
  .whisker,
  .whisker-halo {
    --line: calc(var(--whisker-width) + 2 * var(--ring));

    inline-size: calc((100% - var(--value-room)) * (var(--to) - var(--from)) + 2 * var(--ring));
    block-size: calc(var(--whisker-cap) + 2 * var(--ring));
    margin-inline-start: calc((100% - var(--value-room)) * var(--from) - var(--ring));
    border-inline: var(--line) solid var(--ink);
    background: linear-gradient(var(--ink), var(--ink)) center / 100% var(--line) no-repeat;
  }

  .whisker {
    --ring: 0px;
    --ink: var(--color-ink);
  }

  .whisker-halo {
    --ring: var(--whisker-ring);
    --ink: var(--color-raised);
  }

  .value {
    justify-self: start;
    margin-inline-start: calc((100% - var(--value-room)) * var(--at) + var(--space-2));
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* Stripes at 135 degrees: the series colour and the same colour faded into the surface. Last,
     so it replaces the plain fill of a bar or swatch. */
  .hatch {
    background: repeating-linear-gradient(
      135deg,
      var(--bar-color) 0 var(--hatch-band),
      color-mix(in oklch, var(--bar-color) 40%, var(--color-raised)) var(--hatch-band)
        calc(2 * var(--hatch-band))
    );
  }
</style>
