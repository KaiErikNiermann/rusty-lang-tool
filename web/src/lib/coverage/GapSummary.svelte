<!--
  Every language of the pinned coverage snapshot, one row each: its gaps (incorrect examples
  LanguageTool flags and we do not) or its false positives (correct examples we flag and
  LanguageTool does not), split by the side of the pipeline that causes them. All values come from
  metrics/coverage/ (see data.ts).
-->
<script lang="ts">
  import { causeCount } from "#lib/metrics/coverage.ts";
  import { SIDES, coverageRun, languageName } from "./data.ts";

  interface Props {
    list: "gaps" | "false_positives";
    /** A snapshot id instead of the pinned one. */
    run?: string;
  }

  const { list, run }: Props = $props();
  const heading = (label: string): string => label.charAt(0).toUpperCase() + label.slice(1);
  const sides = $derived(
    list === "gaps" ? (["not-run", "matcher", "analysis", "overlap"] as const) : (["matcher", "analysis"] as const),
  );
  const rows = $derived(
    coverageRun(run).map((s) => {
      const entries = s[list] ?? [];
      return {
        language: s.language,
        all: causeCount(entries, ""),
        bySide: sides.map((side) => causeCount(entries, side)),
      };
    }),
  );
</script>

<div class="table-scroll">
  <table>
    <thead>
      <tr>
        <th>Language</th>
        <th class="num">All</th>
        {#each sides as side (side)}
          <th class="num">{heading(SIDES[side] ?? side)}</th>
        {/each}
      </tr>
    </thead>
    <tbody>
      {#each rows as r (r.language)}
        <tr>
          <td>{languageName(r.language)}</td>
          <td class="num">{r.all}</td>
          {#each r.bySide as n, i (i)}
            <td class="num">{n}</td>
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
</div>
