<!--
  Which code a docs page describes: the commit the site was built from (every source link points
  there), the LanguageTool release the rules come from, and the artifact release the demo loads.
-->
<script lang="ts">
  import version from "virtual:docs-version";

  import { commitHref } from "./source.ts";
</script>

<p class="flex flex-wrap gap-x-3 gap-y-1 text-sm text-ink-dim">
  <span>
    Describes commit
    <a class="font-mono text-accent" href={commitHref(version)}>{version.commit.slice(0, 7)}</a>
    ({version.date})
  </span>
  {#if version.dirty}
    <span class="text-warn">with uncommitted changes</span>
  {/if}
  <span>LanguageTool {version.ltVersion}</span>
  {#if version.artifactTag !== null}
    <span>artifacts {version.artifactTag}</span>
  {/if}
</p>
