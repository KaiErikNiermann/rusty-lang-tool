<script lang="ts">
  import type { Track } from "rusty-lang-tool";

  import SegmentedToggle from "./SegmentedToggle.svelte";

  interface Props {
    current: Track;
    busy: boolean;
    onselect: (track: Track) => void;
  }
  let { current, busy, onselect }: Props = $props();

  const TRACKS: { id: Track; label: string; hint: string; badge?: string }[] = [
    { id: "reliable", label: "Reliable", hint: "gzip · loads all at once · the dependable default" },
    {
      id: "fast",
      label: "Fast",
      hint: "brotli (~32% smaller) · spelling appears first, grammar streams in · experimental",
      badge: "beta",
    },
  ];
</script>

<SegmentedToggle label="download" options={TRACKS} {current} {busy} {onselect} />
