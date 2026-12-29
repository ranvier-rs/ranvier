<script lang="ts">
  import { again, api, type Schemas, why } from "./client.ts";

  type Mine = { id: string; what: string; isThere?: boolean; shown?: Schemas["Shown"] };

  const SAID: Record<Schemas["Standing"], string> = {
    working: "We are working on it",
    paid: "Paid. The warehouse packs it",
    checking: "We are looking into it, and do not charge you twice",
    sent: "On its way",
    failed: "It did not work, and you do not pay for it",
    cancelled: "Cancelled",
    settled: "We have settled it with you",
  };
  const KEPT = "orders";
  // There is no account: this browser knows the ids, and nobody else.
  let mine = $state<Mine[]>(JSON.parse(localStorage.getItem(KEPT) ?? "[]"));
  let items = $state<Schemas["Item"][]>([]);
  let wanted = $state({ item: "", count: 1, card: "", address: "" });
  // The shop has not said that it has this order. It is the same one as long as nobody
  // changes it: whoever clicks twice orders once.
  let open: { id: string; text: string } | undefined;
  let trouble = $state("");

  const price = (cents: number) => `${(cents / 100).toFixed(2)} €`;
  const isOver = (it: Mine) => ["sent", "failed", "cancelled", "settled"].includes(it.shown?.standing ?? "");
  const standing = (it: Mine) => {
    if (it.isThere === false) return "The shop does not have it";
    const more = it.shown?.reason ?? it.shown?.tracking;
    return [SAID[it.shown?.standing ?? "working"], more].filter(Boolean).join(": ");
  };

  $effect(() =>
    again(async () => {
      const { data } = await api.GET("/api/items");
      if (data) items = data;
      for (const it of mine) {
        if (isOver(it)) continue;
        const params = { path: { id: it.id } };
        const { data, response } = await api.GET("/api/orders/{id}", { params });
        if (response.status < 500) it.isThere = response.status !== 404;
        if (data) it.shown = data;
      }
    }),
  );
  $effect(() => localStorage.setItem(KEPT, JSON.stringify(mine)));

  async function place(event: SubmitEvent) {
    event.preventDefault();
    const text = JSON.stringify(wanted);
    if (open?.text !== text) open = { id: crypto.randomUUID(), text };
    const { id } = open;
    // It is on the list before the shop is asked: if the answer gets lost, the customer still
    // sees what became of it.
    if (!mine.some((it) => it.id === id))
      mine.unshift({ id, what: `${wanted.count} × ${wanted.item}` });
    const asked = api.PUT("/api/orders/{id}", { params: { path: { id } }, body: wanted });
    const { error, response } = await asked.catch(() => ({ error: {}, response: undefined }));
    trouble = error ? why(error) : "";
    // Whoever is told that it is not possible has ordered nothing.
    if (response && response.status >= 400 && response.status < 500)
      mine = mine.filter((it) => it.id !== id);
    if (response && response.status < 500) open = undefined;
  }

  async function cancel(it: Mine) {
    const params = { path: { id: it.id } };
    const asked = api.DELETE("/api/orders/{id}", { params });
    const { error, response } = await asked.catch(() => ({ error: {}, response: undefined }));
    if (response?.status === 404) mine = mine.filter((other) => other.id !== it.id);
    else trouble = error ? why(error) : "";
  }
</script>

<main>
  <h1>Maps and globes</h1>
  <form onsubmit={place}>
    <fieldset>
      <legend>What would you like?</legend>
      {#each items as it (it.name)}
        <label class="item">
          <input type="radio" name="item" value={it.name} bind:group={wanted.item} required />
          <span>{it.name}</span>
          <span>{price(it.cents)}</span>
          <span class="quiet">{it.stock} left</span>
        </label>
      {/each}
    </fieldset>
    <label>How many <input type="number" min="1" max="100" bind:value={wanted.count} required /></label>
    <label>
      Card <input bind:value={wanted.card} autocomplete="off" required aria-describedby="cards" />
      <small id="cards" class="quiet">The bank is a test: “declined” and “silent” are special</small>
    </label>
    <label>Address <input bind:value={wanted.address} autocomplete="street-address" required /></label>
    <button>Order it</button>
    {#if trouble}<p role="alert">{trouble}</p>{/if}
  </form>

  <section aria-labelledby="mine">
    <h2 id="mine">Your orders</h2>
    <ul>
      {#each mine as it (it.id)}
        <li>
          <strong>{it.what}</strong>
          <span role="status">{standing(it)}</span>
          <small class="quiet">{it.id}</small>
          {#if !isOver(it)}<button type="button" onclick={() => cancel(it)}>Cancel it</button>{/if}
        </li>
      {:else}
        <li class="quiet">None yet</li>
      {/each}
    </ul>
  </section>
  <p class="quiet"><a href="#warehouse">The warehouse</a></p>
</main>
