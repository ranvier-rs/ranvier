<script lang="ts">
  import { ask, Live, of, type Page, type Schemas, type Service } from "../api.svelte.ts";
  import { to } from "../place.svelte.ts";
  import { shown } from "../text.ts";

  let { all }: { all: Service[] } = $props();

  // Where somebody is needed. More than this many are only `many`.
  const LIMIT = 100;
  const held = new Live<Record<string, string>>();
  const names = $derived(
    all
      .filter((it) => it.you)
      .map((it) => it.name)
      .join("/"),
  );

  $effect(() => {
    const services = names.split("/").filter(Boolean);
    return held.follow(async (asked) => {
      const counts = services.map(async (name) => {
        const query = { state: "held", limit: LIMIT };
        const path = of(name, "executions");
        try {
          const page = await ask<Page<Schemas["Execution"]>>(path, { ...asked, query });
          return [name, `${page.items.length}${page.next ? "+" : ""}`];
        } catch {
          return [name, "?"];
        }
      });
      return Object.fromEntries(await Promise.all(counts));
    }, 10);
  });
</script>

<h1>Services</h1>
<div class="panel wide">
  <table>
    <thead><tr><th scope="col">Service</th><th scope="col">Waiting for a person</th></tr></thead>
    <tbody>
      {#each all as it (it.name)}
        <tr>
          <td><a href={to([it.name])}>{it.name}</a></td>
          {#if it.you}
            <td>{held.value?.[it.name] ?? "…"}</td>
          {:else}
            <td>Cannot be used: {shown(it.trouble ?? "")}</td>
          {/if}
        </tr>
      {/each}
    </tbody>
  </table>
</div>
