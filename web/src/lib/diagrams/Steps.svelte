<!--
  A pipeline drawn as numbered steps joined by a line, one step per row, so it reads the same on a
  phone as on a desktop. Each child is a <Step>.

    <Steps>
      <Step title="Segment" tag="rlt-native">Split the text into sentences.</Step>
      <Step title="Tokenize">…</Step>
    </Steps>
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    /** What the steps are, for screen readers (the list has no heading of its own). */
    label?: string;
    children: Snippet;
  }

  const { label, children }: Props = $props();
</script>

<ol class="steps" aria-label={label}>
  {@render children()}
</ol>

<style>
  .steps {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    padding: 0;
    list-style: none;
    counter-reset: step;
  }
</style>
