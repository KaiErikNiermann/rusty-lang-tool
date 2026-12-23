<script lang="ts" generics="T extends string">
  interface Option {
    id: T;
    label: string;
    hint: string;
    badge?: string;
  }
  interface Props {
    /** What the options are of; shown before them and names the group. */
    label: string;
    options: readonly Option[];
    current: T;
    busy: boolean;
    onselect: (id: T) => void;
  }
  let { label, options, current, busy, onselect }: Props = $props();
</script>

<div class="flex items-center gap-2 text-xs">
  <span class="font-mono text-[11px] text-zinc-500" aria-hidden="true">{label}</span>
  <div
    class="inline-flex rounded-md border border-white/10 bg-white/[0.03] p-0.5"
    role="group"
    aria-label={label}
  >
    {#each options as option (option.id)}
      <button
        type="button"
        title={option.hint}
        aria-pressed={current === option.id}
        class="flex items-center gap-1 rounded-sm px-2.5 py-1 whitespace-nowrap transition
          {current === option.id ? 'bg-grammar/15 text-white' : 'text-zinc-400 hover:text-zinc-200'}"
        disabled={busy}
        onclick={() => onselect(option.id)}
      >
        {option.label}
        {#if option.badge}
          <span
            class="rounded-xs bg-statistical/20 px-1 text-[9px] font-semibold uppercase tracking-wide text-statistical"
          >
            {option.badge}
          </span>
        {/if}
      </button>
    {/each}
  </div>
</div>
