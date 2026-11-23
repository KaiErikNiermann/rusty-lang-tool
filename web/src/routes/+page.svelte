<script lang="ts">
  import Icon from "#lib/site/Icon.svelte";
  import { NAV } from "#lib/nav.ts";
  import { routeHref } from "#lib/route-href.ts";
</script>

<section class="flex flex-col gap-6 pt-6">
  <h1 class="font-sans text-(length:--text-doc-1) font-semibold tracking-tight">rusty-lang-tool</h1>
  <p class="max-w-(--measure) font-body text-lg text-ink-dim">
    A grammar and spell checker that applies LanguageTool's rules through a Rust engine, in the
    browser through WebAssembly or natively. Nothing is sent to a server.
  </p>
  <div class="flex flex-wrap gap-3">
    <a
      href={routeHref("/demo")}
      class="flex h-9 items-center gap-2 rounded-md bg-accent px-4 font-sans text-sm font-medium text-on-accent no-underline hover:opacity-90"
    >
      Open the demo <Icon name="arrow-right" size={14} />
    </a>
  </div>
</section>

<section class="flex flex-col gap-8" aria-label="Pages">
  {#each NAV.filter((section) => section.title !== "Start") as section (section.title)}
    <div class="flex flex-col gap-3">
      <h2 class="font-sans text-xs font-semibold tracking-label text-ink-dim uppercase">
        {section.title}
      </h2>
      <ul class="cards">
        {#each section.pages as item (item.path)}
          <li class="flex">
            <a
              href={routeHref(item.path)}
              class="flex w-full flex-col gap-1 rounded-md border border-edge p-3 no-underline hover:border-accent"
            >
              <span class="font-sans text-sm font-medium text-ink">{item.title}</span>
              <span class="text-sm text-ink-dim">{item.summary}</span>
            </a>
          </li>
        {/each}
      </ul>
    </div>
  {/each}
</section>
