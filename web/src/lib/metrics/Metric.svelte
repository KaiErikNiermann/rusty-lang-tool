<!--
  One number from the committed results, as plain text (no element of its own), so a page reads the
  same as if the number were written in it. See index.ts for the names.
-->
<script lang="ts">
  import { formatMetric, metric } from "./index.ts";

  interface Props {
    /** The metric's name, e.g. `coverage.en.reproduced` or `bench.de.rusty-lang-tool.paragraph.p50`. */
    of: string;
    /** A run id (`<date>-<commit>`) instead of the pinned one, for numbers about a past run. */
    run?: string;
    /** Decimals shown. */
    digits?: number;
    /** Divide by this first (1000 shows milliseconds as seconds). */
    scale?: number;
  }

  const { of, run, digits = 0, scale = 1 }: Props = $props();
  const text = $derived(formatMetric(metric(of, run), digits, scale));
</script>

{text}
