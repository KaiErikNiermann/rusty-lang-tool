<!--
  One step of a <Steps> pipeline: a numbered marker, a title with an optional tag (the crate or layer
  that does it), and its description. `tone` colours the marker with one of the checker's layers.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    title: string;
    /** A short label beside the title: a crate, a layer, an artifact. */
    tag?: string;
    tone?: "spelling" | "grammar" | "statistical" | "neural";
    children?: Snippet;
  }

  const { title, tag, tone, children }: Props = $props();
</script>

<li class="step" data-tone={tone}>
  <span class="marker trim-text" aria-hidden="true"></span>
  <p class="head">
    <strong>{title}</strong>
    {#if tag}<code class="tag trim-text">{tag}</code>{/if}
  </p>
  {#if children}
    <div class="text">{@render children()}</div>
  {/if}
</li>

<style>
  .step {
    --_tone: var(--color-accent);

    position: relative;
    display: grid;
    grid-template-areas:
      "marker head"
      ". text";
    grid-template-columns: var(--step-marker) minmax(0, 1fr);
    gap: var(--space-1) var(--space-3);
    counter-increment: step;
  }

  .step[data-tone="spelling"] {
    --_tone: var(--color-spelling);
  }

  .step[data-tone="grammar"] {
    --_tone: var(--color-grammar);
  }

  .step[data-tone="statistical"] {
    --_tone: var(--color-statistical);
  }

  .step[data-tone="neural"] {
    --_tone: var(--color-neural);
  }

  /* The line from this marker down to the next one, through the list's gap; the markers cover its
     ends. */
  .step:not(:last-child)::before {
    position: absolute;
    inset-block: calc(var(--step-marker) / 2) calc(-1 * var(--space-4));
    inset-inline-start: calc((var(--step-marker) - var(--step-line)) / 2);
    inline-size: var(--step-line);
    background: var(--color-edge);
    content: "";
  }

  .marker {
    position: relative;
    display: grid;
    grid-area: marker;
    align-self: start;
    place-items: center;
    block-size: var(--step-marker);
    border-radius: 50%;
    background: var(--_tone);
    color: var(--color-on-accent);
    font-family: var(--font-sans);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }

  .marker::before {
    content: counter(step);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    grid-area: head;
    /* Each line as tall as the marker, and its items centred on it, so the first line of the title
       lines up with the marker even when the tag wraps to a second line. */
    align-items: center;
    gap: 0 var(--space-2);
    font-family: var(--font-sans);
    line-height: var(--step-marker);
  }

  /* Trimmed to its capitals, so the padding alone sets the chip's height and the label centres. */
  .tag {
    padding-block: var(--space-1);
  }

  .text {
    grid-area: text;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    color: var(--color-ink-dim);
  }
</style>
