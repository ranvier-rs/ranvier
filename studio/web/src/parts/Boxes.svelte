<script lang="ts">
  import { type Box, isStep } from "../plan.ts";
  import { shown } from "../text.ts";
  import Boxes from "./Boxes.svelte";
  import State from "./State.svelte";

  let { boxes, now }: { boxes: Box[]; now?: string | null | undefined } = $props();

  const KINDS: Record<string, string> = {
    all: "all of these together",
    each: "this for every item",
    choose: "one of these",
  };
  const general = (at: string) => at.replace(/\/\d+\//g, "/*/");
  const is_now = (at: string) => now != null && (at === now || at === general(now));
</script>

<ol>
  {#each boxes as box (box.at)}
    <li class={isStep(box) ? "step" : "group"} aria-current={is_now(box.at) ? "step" : undefined}>
      <span class="row">
        <strong>{shown(box.name)}</strong>
        {#if isStep(box)}
          {#each box.states as { state, count } (state)}<State name={state} {count} />{/each}
        {:else}
          <span class="quiet">{KINDS[box.kind] ?? shown(box.kind)}</span>
        {/if}
      </span>
      {#each box.notes as note (note)}<span class="note">{shown(note)}</span>{/each}
      {#if !isStep(box)}
        <ul>
          {#each box.lanes as lane (lane.at)}
            <li class="lane">
              <span class="note"
                >{lane.name === "*" ? "every item" : shown(lane.name)}{lane.notes
                  .map((note) => `, ${shown(note)}`)
                  .join("")}</span
              >
              <Boxes boxes={lane.boxes} {now} />
            </li>
          {/each}
        </ul>
      {/if}
    </li>
  {/each}
</ol>

<style>
  ol,
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  ol {
    display: flex;
    align-items: start;
    gap: 1.6rem;
  }

  ol > li {
    position: relative;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 0.5rem 0.7rem;
    background: var(--panel);
    display: grid;
    gap: 0.2rem;
    align-content: start;
    flex: none;
  }

  /* What comes after what. */
  ol > li:not(:last-child)::after {
    content: "→";
    position: absolute;
    right: -1.3rem;
    top: 0.5rem;
    color: var(--quiet);
  }

  ol > li.group {
    background: var(--back);
  }

  li[aria-current] {
    border-color: var(--wait);
    box-shadow: 0 0 0 2px var(--wait);
  }

  ul {
    display: grid;
    gap: 0.6rem;
    margin-top: 0.3rem;
  }

  .lane {
    border-left: 3px solid var(--line);
    padding-left: 0.7rem;
    display: grid;
    gap: 0.3rem;
  }

  .note {
    color: var(--quiet);
    font-size: 0.82rem;
  }
</style>
