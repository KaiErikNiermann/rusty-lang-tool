<!--
  A link into LanguageTool's source at a release tag, with the lines written out (`lines="1801-1808"`).
  A tag never moves, so the lines stay right for the release named; the tag is written in the page
  rather than taken from the current pin, so a later LanguageTool bump cannot silently shift them.
  The link text is the file name and lines, unless the page gives its own.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  import { ltHref } from "./source.ts";

  interface Props {
    /** Path in the LanguageTool repository. */
    path: string;
    /** A release tag, e.g. `v6.8`. */
    tag: string;
    /** `12` or `12-40`. */
    lines?: string;
    children?: Snippet;
  }

  const { path, tag, lines, children }: Props = $props();

  const range = $derived.by(() => {
    if (lines === undefined) return [];
    const [start, end] = lines.split("-").map(Number);
    if (start === undefined || Number.isNaN(start) || (end !== undefined && Number.isNaN(end))) {
      throw new Error(`<LtSrc lines="${lines}">: expected "12" or "12-40"`);
    }
    return [start, end ?? start] as const;
  });
  const name = $derived(path.split("/").pop() ?? path);
  const label = $derived(lines === undefined ? name : `${name}:${lines}`);
</script>

<a href={ltHref(tag, path, range[0], range[1])} title={`LanguageTool ${tag}: ${path}`}>
  {#if children}
    {@render children()}
  {:else}
    <code>{label}</code>
  {/if}
</a>
