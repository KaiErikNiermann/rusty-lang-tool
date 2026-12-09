<!--
  Every Markdown page under /docs. The title comes from the nav (`lib/nav.ts`), so a page's source starts
  with its body, not a heading; a `stub` nav page gets the under-construction notice. Under the title,
  the commit the page describes (its source links point there).
-->
<script lang="ts">
  import { page } from "$app/state";
  import type { Snippet } from "svelte";

  import DocsVersion from "#lib/site/DocsVersion.svelte";
  import UnderConstruction from "#lib/site/UnderConstruction.svelte";
  import { pageAt } from "#lib/nav.ts";

  let { children }: { children: Snippet } = $props();

  const current = $derived(pageAt(page.route.id ?? "/"));
</script>

<article class="prose" data-chrome>
  <header class="flex flex-col gap-1">
    <h1>{current?.title}</h1>
    <DocsVersion />
  </header>
  {#if current?.stub}
    <UnderConstruction />
  {/if}
  {@render children()}
</article>
