<!--
  A link to source code at the commit the docs were built from. Name the code, not its lines:
  `item` is a Rust item (`from_paths`, `NativeEngine::from_paths`, `Task`), `find` a literal piece of
  text on exactly one line of any file, and neither links the whole file or directory. The build
  resolves the lines (`web/source-refs.ts`) and fails on a reference that no longer resolves, so the
  attributes must be plain strings. The link text is the item, or `path:lines`, unless the page
  gives its own.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import refs from "virtual:source-refs";
  import version from "virtual:docs-version";

  import { refKey, sourceHref, sourceLabel } from "./source.ts";

  interface Props {
    path: string;
    item?: string;
    find?: string;
    children?: Snippet;
  }

  const { path, item, find, children }: Props = $props();

  const ref = $derived.by(() => {
    const found = refs[refKey({ path, item, find })];
    if (found === undefined) throw new Error(`<Src path="${path}"> was not resolved at build time`);
    return found;
  });
  const location = $derived(sourceLabel(path, ref));
</script>

<a href={sourceHref(version, path, ref)} title={`${location} at ${version.commit.slice(0, 7)}`}>
  {#if children}
    {@render children()}
  {:else}
    <code>{item ?? location}</code>
  {/if}
</a>
