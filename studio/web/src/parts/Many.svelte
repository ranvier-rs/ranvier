<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { Live, type Page, Problem } from "../api.svelte.ts";
  import Trouble from "./Trouble.svelte";

  // A list that comes in pages. The first page is asked for again and again; what was added
  // to it goes away when it changes.
  let {
    load,
    seconds = 10,
    head,
    row,
    empty,
    caption,
  }: {
    load: (more: { after?: string; byItself: boolean; signal?: AbortSignal }) => Promise<Page<T>>;
    seconds?: number;
    head: string[];
    row: Snippet<[T]>;
    empty: string;
    caption: string;
  } = $props();

  const first = new Live<Page<T>>();
  let more = $state.raw<{ of: string; items: T[]; next: string | null | undefined }>();
  let problem = $state.raw<Problem>();

  $effect(() => first.follow(load, seconds));

  // A page with other entries at its end goes on somewhere else.
  const added = $derived(more && more.of === first.value?.next ? more : undefined);
  const items = $derived([...(first.value?.items ?? []), ...(added?.items ?? [])]);
  const next = $derived(added ? added.next : first.value?.next);

  export const again = () => first.again();

  async function go_on() {
    const of = first.value?.next;
    if (!next || !of) return;
    try {
      const page = await load({ after: next, byItself: false });
      more = { of, items: [...(added?.items ?? []), ...page.items], next: page.next };
      problem = undefined;
    } catch (error) {
      problem = Problem.of(error);
    }
  }
</script>

<Trouble problem={first.problem ?? problem} />
{#if items.length > 0}
  <div class="wide">
    <table>
      <caption class="hidden">{caption}</caption>
      <thead>
        <tr>{#each head as name (name)}<th scope="col">{name}</th>{/each}</tr>
      </thead>
      <tbody>{#each items as item, at (at)}{@render row(item)}{/each}</tbody>
    </table>
  </div>
  {#if next}<p><button type="button" onclick={go_on}>More</button></p>{/if}
{:else if first.value}
  <p class="quiet">{empty}</p>
{:else if !first.problem}
  <p class="quiet">…</p>
{/if}
