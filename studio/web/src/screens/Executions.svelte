<script lang="ts">
  import { ask, of, type Page, type Schemas, type Service } from "../api.svelte.ts";
  import Many from "../parts/Many.svelte";
  import State from "../parts/State.svelte";
  import Time from "../parts/Time.svelte";
  import { go, place, to } from "../place.svelte.ts";
  import { shown } from "../text.ts";

  type Execution = Schemas["Execution"];
  let { service, you }: { service: Service; you: NonNullable<Service["you"]> } = $props();

  const STATES: Schemas["Phase"][] = [
    "ready",
    "running",
    "waiting",
    "paused",
    "held",
    "completed",
    "failed",
    "cancelled",
    "closed",
  ];
  const HEAD = ["Execution", "State", "Workflow", "Step", "Reason", "Changed"];
  const AGES = [
    ["", "at any time"],
    ["3600", "over an hour ago"],
    ["86400", "over a day ago"],
    ["604800", "over a week ago"],
  ];

  const query = $derived(place.now.query);
  const show = $derived(query.get("show") ?? "");
  const filter = $derived({
    workflow: query.get("workflow") ?? undefined,
    tenant: query.get("tenant") ?? undefined,
    unchanged_for: query.get("unchanged_for") ?? undefined,
  });

  /** The one before the others is where a person is needed. */
  const lists = $derived.by(() => {
    if (show === "") {
      return [
        { title: "Waiting for a person", empty: "Nobody is needed.", query: { state: "held" } },
        { title: "Failed", empty: "None has failed.", query: { state: "failed" } },
      ];
    }
    const query = show === "all" ? {} : show === "unfinished" ? { unfinished: true } : { state: show };
    return [{ title: "Executions", empty: "There are none.", query }];
  });

  const loads = $derived(
    lists.map(({ query, ...list }) => {
      const path = of(service.name, "executions");
      const said = { ...filter, ...query, limit: 50 };
      const load = ({ after, ...asked }: { after?: string; byItself: boolean; signal?: AbortSignal }) =>
        ask<Page<Execution>>(path, { ...asked, query: { ...said, after } });
      return { ...list, load, key: JSON.stringify(said) };
    }),
  );

  function set(name: string, value: string) {
    go([service.name, "executions"], { show: show || undefined, ...filter, [name]: value.trim() });
  }

  function find(event: SubmitEvent) {
    event.preventDefault();
    const id = new FormData(event.currentTarget as HTMLFormElement).get("id");
    if (typeof id === "string" && id !== "") go([service.name, "executions", id]);
  }
</script>

<h1>Executions</h1>
<div class="row end">
  <label
    >Show
    <select value={show} onchange={(event) => set("show", event.currentTarget.value)}>
      <option value="">where a person is needed</option>
      <option value="unfinished">not ended</option>
      <option value="all">all</option>
      {#each STATES as state (state)}<option value={state}>{state}</option>{/each}
    </select></label
  >
  <label
    >Workflow <input
      value={filter.workflow ?? ""}
      onchange={(event) => set("workflow", event.currentTarget.value)}
    /></label
  >
  {#if you.tenant == null}
    <label
      >Tenant <input
        value={filter.tenant ?? ""}
        onchange={(event) => set("tenant", event.currentTarget.value)}
      /></label
    >
  {/if}
  <label
    >Last changed
    <select
      value={filter.unchanged_for ?? ""}
      onchange={(event) => set("unchanged_for", event.currentTarget.value)}
    >
      {#each AGES as [seconds, words] (seconds)}<option value={seconds}>{words}</option>{/each}
    </select></label
  >
  <form class="row end" onsubmit={find}>
    <label>Execution <input name="id" placeholder="its id" /></label>
    <button>Open</button>
  </form>
</div>

{#snippet row(it: Execution)}
  <tr>
    <td><a class="mono" href={to([service.name, "executions", it.id])}>{shown(it.id)}</a></td>
    <td><State name={it.state} /></td>
    <td>
      {shown(it.workflow)}{#if it.tenant != null && you.tenant == null}
        <br /><span class="quiet">{shown(it.tenant)}</span>{/if}
    </td>
    <td class="mono">{shown(it.step ?? "")}</td>
    <td class="said">{shown(it.reason ?? "", true)}</td>
    <td><Time at={it.updated_at} /></td>
  </tr>
{/snippet}

{#each loads as { title, empty, load, key } (key)}
  <section class="panel">
    <h2>{title}</h2>
    <Many {load} head={HEAD} {row} {empty} caption={title} />
  </section>
{/each}
