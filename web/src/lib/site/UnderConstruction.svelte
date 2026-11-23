<!--
  The notice a stub page carries: it says the page is unfinished and names the board task that will
  fill it in. The docs layout shows it for every nav page that has a `task`.
-->
<script lang="ts">
  import Note from "./Note.svelte";

  interface Props {
    /** The backlog task that tracks the work, such as `TASK-4.8`. */
    task: string;
  }

  let { task }: Props = $props();
</script>

<Note tone="warn">
  <p>
    <strong>Under construction.</strong> This page is a stub, tracked as {task} in the project backlog.
  </p>
</Note>
