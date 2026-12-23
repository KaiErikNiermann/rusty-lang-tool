<script lang="ts">
  import type { Level } from "rusty-lang-tool";

  import SegmentedToggle from "./SegmentedToggle.svelte";

  interface Props {
    current: Level;
    busy: boolean;
    onselect: (level: Level) => void;
  }
  let { current, busy, onselect }: Props = $props();

  const LEVELS: { id: Level; label: string; hint: string; badge?: string }[] = [
    { id: "default", label: "Default", hint: "the rules LanguageTool runs by default" },
    { id: "picky", label: "Picky", hint: "adds LanguageTool's picky rules, mostly typography and style" },
  ];
</script>

<SegmentedToggle label="level" options={LEVELS} {current} {busy} {onselect} />
