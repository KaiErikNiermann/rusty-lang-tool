<!--
  How check time and memory grow with text length, for one language: text size (log scale) along
  a shared horizontal axis, time per check above it (log scale), peak memory mirrored below it
  (linear, growing downwards). One line per checker through the medians, with a whisker from the
  minimum to the maximum at each size. Drawn as an SVG at the measured width of its box, so text
  keeps the page's sizes; positions are rounded to whole pixels so 2px strokes stay crisp.
-->
<script lang="ts">
  import type { ScalingRow } from "./data";

  interface Series {
    readonly key: string;
    readonly label: string;
    readonly color: string;
  }

  interface Props {
    title: string;
    caption: string;
    series: readonly Series[];
    rows: readonly ScalingRow[];
  }

  let { title, caption, series, rows }: Props = $props();

  let width = $state(640);
  const HEIGHT = 420;
  const M = { left: 72, right: 20, top: 16, band: 36, bottom: 16 };
  const INSET = 28;
  const panel = (HEIGHT - M.top - M.band - M.bottom) / 2;

  const shown = $derived(series.filter((s) => rows.some((r) => r.checker === s.key)));
  const sizes = $derived([...new Set(rows.map((r) => r.size))].toSorted((a, b) => a - b));
  const log = Math.log10;

  // Domains: time on whole decades, memory from zero to a round step above the largest value.
  const fastest = $derived(Math.min(...rows.map((r) => r.time_ms.min)));
  const slowest = $derived(Math.max(...rows.map((r) => r.time_ms.max)));
  const largest = $derived(Math.max(...rows.map((r) => r.peak_rss_mib.max)));
  const decade = (v: number, round: (n: number) => number): number => 10 ** round(log(v));
  const tLo = $derived(decade(fastest, Math.floor));
  const tHi = $derived(decade(slowest, Math.ceil));
  /** A round step (1, 2, 2.5 or 5 times a power of ten) that splits `top` into about four. */
  const roundStep = (top: number): number => {
    const raw = top / 4;
    const mag = decade(raw, Math.floor);
    return [1, 2, 2.5, 5, 10].map((f) => f * mag).find((st) => st >= raw) ?? raw;
  };
  const memStep = $derived(roundStep(largest));
  const memHi = $derived(memStep * Math.ceil(largest / memStep));

  const x = (size: number): number => {
    const [lo, hi] = [log(sizes[0] ?? 1), log(sizes.at(-1) ?? 10)];
    // Points keep INSET from the plot's edges, so the end ticks' labels and whiskers fit inside.
    const span = width - M.left - M.right - 2 * INSET;
    return Math.round(M.left + INSET + ((log(size) - lo) / Math.max(hi - lo, 1e-9)) * span);
  };
  const yTime = (ms: number): number =>
    Math.round(M.top + panel - ((log(ms) - log(tLo)) / (log(tHi) - log(tLo))) * panel);
  const yMem = (mib: number): number => Math.round(M.top + panel + M.band + (mib / memHi) * panel);

  const decades = $derived(Math.round(log(tHi) - log(tLo)) + 1);
  const steps = $derived(Math.round(memHi / memStep) + 1);
  const timeTicks = $derived(Array.from({ length: decades }, (_, i) => tLo * 10 ** i));
  const memTicks = $derived(Array.from({ length: steps }, (_, i) => i * memStep));

  const fmtTime = (ms: number): string => (ms >= 1000 ? `${ms / 1000} s` : `${ms} ms`);
  const fmtSize = (n: number): string => (n >= 1000 ? `${n / 1000}k` : String(n));
  const line = (key: string, y: (r: ScalingRow) => number): string =>
    rows
      .filter((r) => r.checker === key)
      .toSorted((a, b) => a.size - b.size)
      .map((r) => `${x(r.size)},${y(r)}`)
      .join(" ");
  const label = (s: Series, r: ScalingRow): string =>
    `${s.label}, ${r.size} characters: ${r.time_ms.median.toFixed(1)} ms per check ` +
    `(${r.time_ms.min.toFixed(1)} to ${r.time_ms.max.toFixed(1)}), peak memory ` +
    `${Math.round(r.peak_rss_mib.median)} MiB (${Math.round(r.peak_rss_mib.min)} to ${Math.round(r.peak_rss_mib.max)})`;
  const CAP = 4;
  /** The point's radius plus its ring, in px (r="4" and a 2 px stroke centred on the edge). */
  const POINT = 5;
  /** Whether a whisker from `a` to `b` reaches at least 3 px past a point at `y`. */
  const pokesOut = (y: number, a: number, b: number): boolean =>
    Math.max(Math.abs(a - y), Math.abs(b - y)) >= POINT + 3;
</script>

<figure class="chart">
  <figcaption class="flex flex-col gap-1">
    <span class="text-sm font-semibold text-ink">{title}</span>
    <span class="text-xs text-ink-dim">{caption}</span>
  </figcaption>
  <ul class="legend" aria-label="Series">
    {#each shown as s (s.key)}
      <li class="flex items-center gap-1.5 text-xs text-ink-dim">
        <span class="swatch" style:--bar-color={s.color} aria-hidden="true"></span>{s.label}
      </li>
    {/each}
  </ul>
  <div class="plot" bind:clientWidth={width}>
    <svg {width} height={HEIGHT} role="img" aria-label="{title}: time and memory by text size">
      <!-- Gridlines and tick labels: time above the axis band, memory below it. -->
      {#each timeTicks as t (t)}
        <line class="grid" x1={M.left} x2={width - M.right} y1={yTime(t) + 0.5} y2={yTime(t) + 0.5} />
        <text class="tick" x={M.left - 8} y={yTime(t)} text-anchor="end" dominant-baseline="middle"
          >{fmtTime(t)}</text
        >
      {/each}
      {#each memTicks as m (m)}
        <line class="grid" x1={M.left} x2={width - M.right} y1={yMem(m) + 0.5} y2={yMem(m) + 0.5} />
        <text class="tick" x={M.left - 8} y={yMem(m)} text-anchor="end" dominant-baseline="middle"
          >{m} MiB</text
        >
      {/each}
      {#each sizes as n (n)}
        <text class="tick" x={x(n)} y={M.top + panel + M.band / 2} text-anchor="middle" dominant-baseline="middle"
          >{fmtSize(n)}</text
        >
      {/each}
      <text class="axis" x={M.left} y={M.top + panel + M.band / 2} text-anchor="end" dominant-baseline="middle"
        dx="-8">chars</text
      >

      {#each shown as s (s.key)}
        {@const own = rows.filter((r) => r.checker === s.key)}
        <polyline class="series" style:stroke={s.color} points={line(s.key, (r) => yTime(r.time_ms.median))} />
        <polyline class="series" style:stroke={s.color} points={line(s.key, (r) => yMem(r.peak_rss_mib.median))} />
        {#each own as r (r.size)}
          {@const cx = x(r.size)}
          <g style:--mark={s.color}>
            <title>{label(s, r)}</title>
            <!-- A whisker only where it reaches past the point: one hidden behind it says nothing
                 (the range stays in the tooltip). -->
            {#if pokesOut(yTime(r.time_ms.median), yTime(r.time_ms.min), yTime(r.time_ms.max))}
            <path
              class="whisker"
              d="M{cx},{yTime(r.time_ms.min)}V{yTime(r.time_ms.max)}M{cx - CAP},{yTime(r.time_ms.min)}h{2 * CAP}M{cx - CAP},{yTime(r.time_ms.max)}h{2 * CAP}"
            />
            {/if}
            {#if pokesOut(yMem(r.peak_rss_mib.median), yMem(r.peak_rss_mib.min), yMem(r.peak_rss_mib.max))}
            <path
              class="whisker"
              d="M{cx},{yMem(r.peak_rss_mib.min)}V{yMem(r.peak_rss_mib.max)}M{cx - CAP},{yMem(r.peak_rss_mib.min)}h{2 * CAP}M{cx - CAP},{yMem(r.peak_rss_mib.max)}h{2 * CAP}"
            />
            {/if}
            <circle class="point" cx={cx} cy={yTime(r.time_ms.median)} r="4" />
            <circle class="point" cx={cx} cy={yMem(r.peak_rss_mib.median)} r="4" />
          </g>
        {/each}
      {/each}
    </svg>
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

  .plot {
    min-inline-size: 0;
  }

  svg {
    display: block;
    overflow: visible;
  }

  .grid {
    stroke: var(--color-edge);
    stroke-width: 1;
  }

  .tick,
  .axis {
    fill: var(--color-ink-dim);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .series {
    fill: none;
    stroke-width: var(--whisker-width);
    stroke-linejoin: round;
  }

  .whisker {
    fill: none;
    stroke: var(--mark);
    stroke-width: var(--whisker-width);
  }

  /* A ring in the surface colour separates overlapping points (dataviz mark spec). */
  .point {
    fill: var(--mark);
    stroke: var(--color-raised);
    stroke-width: var(--whisker-width);
  }
</style>
