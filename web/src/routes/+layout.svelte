<script lang="ts">
  import "../styles/index.css";

  import { page } from "$app/state";
  import type { Snippet } from "svelte";

  import CodeCopy from "#lib/site/CodeCopy.svelte";
  import Header from "#lib/site/Header.svelte";
  import NavList from "#lib/site/NavList.svelte";
  import Pager from "#lib/site/Pager.svelte";
  import SearchPalette from "#lib/site/SearchPalette.svelte";
  import Toc from "#lib/site/Toc.svelte";
  import { pageAt } from "#lib/nav.ts";
  import { sitePalette } from "#lib/search/control.ts";
  import { theme } from "#lib/theme.svelte.ts";

  let { children }: { children: Snippet } = $props();

  let palette: SearchPalette | undefined = $state();
  let article: HTMLElement | undefined = $state();

  const route = $derived(page.route.id ?? "/");
  const current = $derived(pageAt(route));
  // The demo needs the width the on-this-page rail would take.
  const wide = $derived(route === "/demo");

  $effect(() => theme.start());
  $effect(() => {
    sitePalette.open = (search) => void palette?.open(search);
  });
  $effect(() => {
    document.documentElement.dataset["theme"] = theme.dark ? "dark" : "light";
  });
</script>

<svelte:head>
  <title
    >{current && route !== "/" ? `${current.title} · rusty-lang-tool` : "rusty-lang-tool"}</title
  >
</svelte:head>

<div class="@container">
  <Header onsearch={() => palette?.open()} />
  <div class="shell" data-wide={wide ? "" : undefined}>
    <aside class="shell-rail" data-rail="nav" data-chrome>
      <NavList />
    </aside>
    <main class="flex min-w-0 flex-col gap-12 py-8" bind:this={article}>
      {@render children()}
      <Pager path={route} />
    </main>
    <aside class="shell-rail" data-rail="toc" data-chrome>
      <Toc {article} />
    </aside>
  </div>
</div>

<SearchPalette bind:this={palette} dark={theme.dark} />
<CodeCopy />
