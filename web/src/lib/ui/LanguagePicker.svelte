<script lang="ts">
  import type { LanguageInfo } from "rusty-lang-tool";

  interface Props {
    /** Lightest first, as the checker lists them. */
    languages: readonly LanguageInfo[];
    current: string;
    busy: boolean;
    onselect: (code: string) => void;
  }
  let { languages, current, busy, onselect }: Props = $props();

  const sizeLabel = (bytes: number) =>
    bytes >= 1e7 ? `${Math.round(bytes / 1e6)} MB` : `${(bytes / 1e6).toFixed(1)} MB`;
</script>

<div class="flex flex-wrap gap-2">
  {#each languages as lang (lang.code)}
    <button
      type="button"
      class="group flex items-center gap-2 rounded-md border px-3 py-1.5 text-sm transition
        {lang.code === current
        ? 'border-grammar/70 bg-grammar/10 text-white'
        : 'border-white/10 bg-white/[0.03] text-zinc-300 hover:border-white/25 hover:text-white'}"
      disabled={busy && lang.code !== current}
      onclick={() => onselect(lang.code)}
    >
      <span class="font-medium">{lang.label}</span>
      <span class="font-mono text-[11px] text-zinc-500 group-hover:text-zinc-400">
        {sizeLabel(lang.totalBytes)}
      </span>
    </button>
  {/each}
</div>
