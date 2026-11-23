<!--
  Every Markdown page under /docs. The title comes from the nav (`lib/nav.ts`), so a page's source starts
  with its body, not a heading; a nav page with a `task` is a stub and gets the under-construction notice.
-->
<script lang="ts">
  import { page } from "$app/state";
  import type { Snippet } from "svelte";

  import UnderConstruction from "#lib/site/UnderConstruction.svelte";
  import { pageAt } from "#lib/nav.ts";

  let { children }: { children: Snippet } = $props();

  const current = $derived(pageAt(page.route.id ?? "/"));
</script>

<article class="prose" data-chrome>
  <h1>{current?.title}</h1>
  {#if current?.task}
    <UnderConstruction task={current.task} />
  {/if}
  {@render children()}
</article>
