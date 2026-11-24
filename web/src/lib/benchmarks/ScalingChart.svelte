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
  /** Unlabelled lines between the labelled ones: 2x and 5x in each decade, and half steps. */
  const timeMinor = $derived(timeTicks.slice(0, -1).flatMap((t) => [2 * t, 5 * t]));
  const memMinor = $derived(memTicks.slice(0, -1).map((m) => m + memStep / 2));
  /** Length of the tick marks left of the y axis, in px. */
  const TICK = 4;

  const fmtTime = (ms: number): string => (ms >= 1000 ? `${ms / 1000} s` : `${ms} ms`);
  const fmtSize = (n: number): string => (n >= 1000 ? `${n / 1000}k` : String(n));
  const line = (key: string, y: (r: ScalingRow) => number): string =>
    rows
      .filter((r) => r.checker === key)
      .toSorted((a, b) => a.size - b.size)
      .map((r) => `${x(r.size)},${y(r)}`)
      .join(" ");
  /** Fewer decimals for larger values, as in the bar charts. */
  const fmtMs = (v: number): string => {
    if (v < 10) return v.toFixed(2);
    if (v < 100) return v.toFixed(1);
    return String(Math.round(v));
  };
  const label = (s: Series, r: ScalingRow): string =>
    `${s.label}, ${r.size} characters: ${r.time_ms.median.toFixed(1)} ms per check ` +
    `(${r.time_ms.min.toFixed(1)} to ${r.time_ms.max.toFixed(1)}), peak memory ` +
    `${Math.round(r.peak_rss_mib.median)} MiB (${Math.round(r.peak_rss_mib.min)} to ${Math.round(r.peak_rss_mib.max)})`;
  const CAP = 4;
  /** Radius of a point's hit target, in px: a 24 px target, as WCAG 2.2 SC 2.5.8 asks. */
  const HIT = 12;
  /** The point's radius plus its ring, in px (r="4" and a 2 px stroke centred on the edge). */
  const POINT = 5;
  /** Whether a whisker from `a` to `b` reaches at least 3 px past a point at `y`. */
  const pokesOut = (y: number, a: number, b: number): boolean =>
    Math.max(Math.abs(a - y), Math.abs(b - y)) >= POINT + 3;

  // The tooltip: one popover in the top layer (nothing on the page can cover it). The chart picks
  // the point nearest the pointer, so points drawn close together stay reachable, and lists every
  // point within CLUSTER px of it (lines that meet). A mouse opens it by hovering, a finger by
  // tapping (again, or anywhere else, closes it), the keyboard by focusing a point; Escape and
  // scrolling close it.
  interface Mark {
    readonly id: string;
    readonly series: Series;
    readonly row: ScalingRow;
    readonly cx: number;
    readonly cy: number;
  }
  const marks: readonly Mark[] = $derived(
    shown.flatMap((series) =>
      rows
        .filter((row) => row.checker === series.key)
        .flatMap((row) =>
          (
            [
              ["time", yTime(row.time_ms.median)],
              ["mem", yMem(row.peak_rss_mib.median)],
            ] as const
          ).map(([which, cy]) => ({ id: `${series.key}-${row.size}-${which}`, series, row, cx: x(row.size), cy })),
        ),
    ),
  );
  /** How far from a point the pointer may be and still pick it: a mouse, a finger. */
  const PICK = { mouse: 16, touch: 24 } as const;
  /** Points this close to the picked one show in the same tooltip. */
  const CLUSTER = 6;

  let active = $state<{ readonly at: Mark; readonly all: readonly Mark[] } | undefined>();
  let tip = $state<HTMLElement | undefined>();
  let svg = $state<SVGSVGElement | undefined>();
  /** The pointer type of the last press, so a mouse click does not toggle what hovering opened. */
  let pressedWith = "mouse";

  const distance = (m: Mark, px: number, py: number): number => Math.hypot(m.cx - px, m.cy - py);
  const open = (at: Mark): void => {
    const all = marks.filter((m) => distance(m, at.cx, at.cy) <= CLUSTER);
    active = { at, all };
  };
  const close = (): void => {
    active = undefined;
  };
  /** The point nearest the event within `reach` px, in the SVG's own coordinates. */
  const nearest = (e: PointerEvent | MouseEvent, reach: number): Mark | undefined => {
    const box = svg?.getBoundingClientRect();
    if (!box) return undefined;
    const [px, py] = [e.clientX - box.left, e.clientY - box.top];
    let best: Mark | undefined;
    for (const m of marks) {
      if (distance(m, px, py) <= reach && (!best || distance(m, px, py) < distance(best, px, py))) best = m;
    }
    return best;
  };

  const onMove = (e: PointerEvent): void => {
    if (e.pointerType !== "mouse") return;
    const m = nearest(e, PICK.mouse);
    if (!m) close();
    else if (active?.at.id !== m.id) open(m);
  };
  const onClick = (e: MouseEvent): void => {
    if (pressedWith === "mouse") return;
    const m = nearest(e, PICK.touch);
    if (!m || active?.at.id === m.id) close();
    else open(m);
  };

  /** Show the popover above its point, centred and kept inside the viewport (below if no room). */
  $effect(() => {
    if (!tip) return;
    if (!active || !svg) {
      if (tip.matches(":popover-open")) tip.hidePopover();
      return;
    }
    if (!tip.matches(":popover-open")) tip.showPopover();
    const plot = svg.getBoundingClientRect();
    const [cx, cy] = [plot.left + active.at.cx, plot.top + active.at.cy];
    const box = tip.getBoundingClientRect();
    const gap = 12;
    const left = Math.min(Math.max(gap, cx - box.width / 2), innerWidth - box.width - gap);
    const above = cy - gap - box.height;
    tip.style.left = `${Math.round(left)}px`;
    tip.style.top = `${Math.round(above >= gap ? above : cy + gap)}px`;
  });

  const onWindowPointerDown = (e: PointerEvent): void => {
    pressedWith = e.pointerType;
    if (active && !(e.target instanceof Node && svg?.contains(e.target))) close();
  };
  const onKey = (e: KeyboardEvent): void => {
    if (e.key === "Escape") close();
  };
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onKey} onscroll={close} />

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
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
    <!-- The pointer handlers pick the nearest point; keyboard users reach each point through its
         focusable target below, which opens the same tooltip. -->
    <svg
      bind:this={svg}
      {width}
      height={HEIGHT}
      role="img"
      aria-label="{title}: time and memory by text size"
      onpointermove={onMove}
      onpointerleave={(e) => e.pointerType === "mouse" && close()}
      onclick={onClick}
    >
      <!-- Gridlines, the y axis and its tick marks and labels: time above the axis band, memory
           below it. Minor gridlines (2x and 5x per decade, half memory steps) are fainter and
           unlabelled. Horizontal lines sit on half pixels so 1px strokes stay crisp. -->
      {#each timeMinor as t (t)}
        <line class="grid-minor" x1={M.left} x2={width - M.right} y1={yTime(t) + 0.5} y2={yTime(t) + 0.5} />
      {/each}
      {#each memMinor as m (m)}
        <line class="grid-minor" x1={M.left} x2={width - M.right} y1={yMem(m) + 0.5} y2={yMem(m) + 0.5} />
      {/each}
      {#each timeTicks as t (t)}
        <line class="grid" x1={M.left} x2={width - M.right} y1={yTime(t) + 0.5} y2={yTime(t) + 0.5} />
        <line class="axis-line" x1={M.left - TICK} x2={M.left} y1={yTime(t) + 0.5} y2={yTime(t) + 0.5} />
        <text class="tick" x={M.left - TICK - 4} y={yTime(t)} text-anchor="end" dominant-baseline="middle"
          >{fmtTime(t)}</text
        >
      {/each}
      {#each memTicks as m (m)}
        <line class="grid" x1={M.left} x2={width - M.right} y1={yMem(m) + 0.5} y2={yMem(m) + 0.5} />
        <line class="axis-line" x1={M.left - TICK} x2={M.left} y1={yMem(m) + 0.5} y2={yMem(m) + 0.5} />
        <text class="tick" x={M.left - TICK - 4} y={yMem(m)} text-anchor="end" dominant-baseline="middle"
          >{m} MiB</text
        >
      {/each}
      <line class="axis-line" x1={M.left + 0.5} x2={M.left + 0.5} y1={yTime(tHi)} y2={yTime(tLo) + 1} />
      <line class="axis-line" x1={M.left + 0.5} x2={M.left + 0.5} y1={yMem(0)} y2={yMem(memHi) + 1} />
      <!-- A vertical gridline at each text size, through both panels, with a tick mark on each side
           of the size labels between them. Vertical lines sit on half pixels too. -->
      {#each sizes as n (n)}
        <line class="grid" x1={x(n) + 0.5} x2={x(n) + 0.5} y1={yTime(tHi)} y2={yTime(tLo)} />
        <line class="grid" x1={x(n) + 0.5} x2={x(n) + 0.5} y1={yMem(0)} y2={yMem(memHi)} />
        <line class="axis-line" x1={x(n) + 0.5} x2={x(n) + 0.5} y1={yTime(tLo)} y2={yTime(tLo) + TICK} />
        <line class="axis-line" x1={x(n) + 0.5} x2={x(n) + 0.5} y1={yMem(0) - TICK} y2={yMem(0)} />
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
            <circle class="point" {cx} cy={yTime(r.time_ms.median)} r="4" />
            <circle class="point" {cx} cy={yMem(r.peak_rss_mib.median)} r="4" />
          </g>
        {/each}
      {/each}

      <!-- One focusable target per point, for the keyboard and screen readers; the pointer is
           handled by the SVG above, so these take no pointer events. -->
      {#each marks as m (m.id)}
        <circle
          class="hit"
          cx={m.cx}
          cy={m.cy}
          r={HIT}
          tabindex="0"
          role="button"
          aria-label={label(m.series, m.row)}
          onfocus={() => open(m)}
          onblur={close}
          onkeydown={(e) => {
            if (e.key !== "Enter" && e.key !== " ") return;
            e.preventDefault();
            if (active?.at.id === m.id) close();
            else open(m);
          }}
        />
      {/each}
    </svg>
  </div>
</figure>

<div class="tip text-xs" popover="manual" bind:this={tip} role="tooltip">
  {#if active}
    <span class="text-ink-dim">{active.at.row.size.toLocaleString("en")} characters</span>
    {#each active.all as m (m.id)}
      {@const r = m.row}
      <span class="entry">
        <span class="flex items-center gap-1.5 font-semibold text-ink">
          <span class="swatch" style:--bar-color={m.series.color} aria-hidden="true"></span
          >{m.series.label}
        </span>
        <span class="text-ink"
          >{fmtMs(r.time_ms.median)} ms <span class="text-ink-dim"
            >({fmtMs(r.time_ms.min)} to {fmtMs(r.time_ms.max)})</span
          ></span
        >
        <span class="text-ink"
          >{Math.round(r.peak_rss_mib.median)} MiB <span class="text-ink-dim"
            >({Math.round(r.peak_rss_mib.min)} to {Math.round(r.peak_rss_mib.max)})</span
          ></span
        >
      </span>
    {/each}
  {/if}
</div>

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
    cursor: crosshair;
  }

  .grid {
    stroke: var(--color-edge);
    stroke-width: 1;
  }

  .grid-minor {
    stroke: var(--color-edge-faint);
    stroke-width: 1;
  }

  .axis-line {
    stroke: var(--color-ink-dim);
    stroke-width: 1;
  }

  .hit {
    fill: transparent;
    outline: none;
    pointer-events: none;
  }

  .hit:focus-visible {
    stroke: var(--color-accent);
    stroke-width: var(--whisker-width);
  }

  /* The popover's own box: the top layer places it; the effect sets left and top. */
  .tip {
    position: fixed;
    inset: auto;
    margin: 0;
    display: none;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-2) var(--space-3);
    border: var(--hairline);
    border-radius: var(--radius-doc);
    background: var(--color-surface);
    box-shadow: var(--shadow-pop);
    pointer-events: none;
  }

  .entry {
    display: flex;
    flex-direction: column;
  }

  .tip:popover-open {
    display: flex;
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
