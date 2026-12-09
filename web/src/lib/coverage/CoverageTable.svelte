<!--
  Every language of the pinned coverage snapshot, one row each: how many of LanguageTool's
  incorrect examples LanguageTool and we flag, and how many correct ones each flags wrongly. All
  values come from metrics/coverage/ (see data.ts); rerecording and repinning updates the table.
-->
<script lang="ts">
  import { coverageRun, languageName } from "./data.ts";

  interface Props {
    /** A snapshot id instead of the pinned one. */
    run?: string;
  }

  const { run }: Props = $props();
  const rows = $derived(coverageRun(run));
  const pct = (n: number, of: number): string => `${((100 * n) / of).toFixed(1)}%`;
</script>

<div class="table-scroll">
  <table>
    <thead>
      <tr>
        <th rowspan="2">Language</th>
        <th colspan="4" class="group">Incorrect examples</th>
        <th colspan="3" class="group">Correct examples</th>
      </tr>
      <tr>
        <th class="num">Count</th>
        <th class="num">LT flags</th>
        <th class="num">We flag</th>
        <th class="num">On LT's analysis</th>
        <th class="num">Count</th>
        <th class="num">LT flags</th>
        <th class="num">We flag</th>
      </tr>
    </thead>
    <tbody>
      {#each rows as { language, totals: t } (language)}
        <tr>
          <td>{languageName(language)}</td>
          <td class="num">{t.positives}</td>
          <td class="num">{pct(t.lt_grammar, t.positives)}</td>
          <td class="num">{pct(t.ours, t.positives)}</td>
          <td class="num">{pct(t.ours_on_lt, t.positives)}</td>
          <td class="num">{t.negatives}</td>
          <td class="num">{pct(t.lt_false_positives, t.negatives)}</td>
          <td class="num">{pct(t.ours_false_positives, t.negatives)}</td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  .group {
    text-align: center;
  }
</style>
