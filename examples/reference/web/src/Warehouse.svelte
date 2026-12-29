<script lang="ts">
  import { again, api, type Schemas, why } from "./client.ts";

  // It is gone with the page.
  let key = $state("");
  let all = $state<Schemas["ToPack"][]>([]);
  let tracking = $state<Record<string, string>>({});
  let trouble = $state("");
  const headers = $derived({ authorization: `Bearer ${key}` });

  $effect(() => {
    if (!key) return;
    return again(async () => {
      const { data, error } = await api.GET("/api/warehouse/orders", { headers });
      all = data ?? [];
      if (error) trouble = why(error);
    });
  });

  async function sent(event: SubmitEvent, id: string) {
    event.preventDefault();
    const body = { tracking: tracking[id] ?? "" };
    const { error } = await api
      .PUT("/api/warehouse/orders/{id}/parcel", { headers, params: { path: { id } }, body })
      .catch(() => ({ error: {} }));
    trouble = error ? why(error) : "";
  }

  function open(event: SubmitEvent) {
    event.preventDefault();
    const said = new FormData(event.target as HTMLFormElement).get("key");
    trouble = "";
    key = String(said).trim();
  }
</script>

<main>
  <h1>The warehouse</h1>
  <form onsubmit={open}>
    <label>Key <input type="password" name="key" autocomplete="off" required /></label>
    <button>Show what is to be packed</button>
  </form>
  {#if trouble}<p role="alert">{trouble}</p>{/if}
  <ul>
    {#each all as it (it.id)}
      <li>
        <strong>{it.count} × {it.item}</strong> <span>{it.address}</span>
        <small class="quiet">{it.id}</small>
        <form onsubmit={(event) => sent(event, it.id)}>
          <label>Tracking number <input bind:value={tracking[it.id]} required /></label>
          <button>It is on its way</button>
        </form>
      </li>
    {:else}
      <li class="quiet">Nothing is to be packed</li>
    {/each}
  </ul>
  <p class="quiet"><a href="#shop">The shop</a></p>
</main>
