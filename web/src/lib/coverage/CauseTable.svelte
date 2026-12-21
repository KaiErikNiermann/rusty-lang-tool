<!--
  One language's gaps (examples LanguageTool flags and we do not) or false positives (correct
  examples we flag and LanguageTool does not), by cause, with the rules behind the most examples.
  From the pinned coverage snapshot (see data.ts).
-->
<script lang="ts">
  import { SIDES, causeRows, coverageOf } from "./data.ts";

  interface Props {
    lang: string;
    list: "gaps" | "false_positives";
    /** Rules named per cause. */
    top?: number;
    /** A snapshot id instead of the pinned one. */
    run?: string;
  }

  /** Keeps a rule id and its count on one line. */
  const NBSP = "\u{A0}";

  const { lang, list, top = 3, run }: Props = $props();
  const snapshot = $derived(coverageOf(lang, run));
  const rows = $derived.by(() => {
    const entries = snapshot[list];
    if (entries === undefined) {
      throw new Error(`coverage snapshot of ${lang} at ${snapshot.commit} records no ${list}`);
    }
    return causeRows(entries);
  });
  /** Filter classes or elements named per row; the rest are counted. */
  const DETAILS = 4;
</script>

{#if rows.length === 0}
  <p>None in this snapshot.</p>
{:else}
<div class="table-scroll">
  <table>
    <thead>
      <tr>
        <th>Side</th>
        <th>Cause</th>
        <th class="num">Examples</th>
        <th>Rules with the most</th>
      </tr>
    </thead>
    <tbody>
      {#each rows as row (row.cause)}
        <tr>
          <td>{SIDES[row.side] ?? row.side}</td>
          <td>
            {row.label}{#if row.details.length > 0}:&#32;{#each row.details.slice(0, DETAILS) as d, i (d)}{i > 0
                  ? ", "
                  : ""}<code>{d}</code>{/each}{#if row.details.length > DETAILS}{` and ${row.details.length - DETAILS} more`}{/if}{/if}
          </td>
          <td class="num">{row.count}</td>
          <td>
            {#each row.rules.slice(0, top) as [id, n], i (id)}{i > 0 ? ", " : ""}<code>{id}</code>{`${NBSP}${n}`}{/each}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
{/if}

<style>
  /* Class names and rule ids run to 40 characters; let them break so the table fits the column. */
  td code {
    overflow-wrap: anywhere;
  }
</style>
