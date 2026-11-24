<script lang="ts">
  interface Props {
    message: string;
    /** Shown as a Retry button; left out for errors a retry cannot fix. */
    // eslint-disable-next-line sonarjs/no-redundant-optional -- exactOptionalPropertyTypes: the demo passes `undefined` explicitly
    onretry?: (() => void) | undefined;
  }
  let { message, onretry }: Props = $props();
</script>

<div class="flex items-center justify-between gap-3 rounded-md border border-spelling/40 bg-spelling/10 px-3 py-2 text-sm">
  <span class="text-spelling">⚠ {message}</span>
  {#if onretry}
    <button
      type="button"
      class="rounded-sm border border-spelling/50 px-2 py-0.5 text-xs text-spelling hover:bg-spelling/20"
      onclick={onretry}
    >
      Retry
    </button>
  {/if}
</div>
