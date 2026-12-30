<script lang="ts">
  import { ask, Live, type Operator, Problem, session, type Service, type Page } from "./api.svelte.ts";
  import { go, place, to } from "./place.svelte.ts";
  import { come_back } from "./provider.ts";
  import Trouble from "./parts/Trouble.svelte";
  import Audit from "./screens/Audit.svelte";
  import Execution from "./screens/Execution.svelte";
  import Executions from "./screens/Executions.svelte";
  import Login from "./screens/Login.svelte";
  import Runners from "./screens/Runners.svelte";
  import Schedules from "./screens/Schedules.svelte";
  import Services from "./screens/Services.svelte";
  import { shown } from "./text.ts";

  let is_known = $state(false);
  let problem = $state.raw<Problem>();
  /** Why somebody who has come back from the provider is not logged in. */
  let turned_away = $state.raw<Problem>();
  const services = new Live<Page<Service>>();

  async function begin() {
    try {
      await come_back();
    } catch (error) {
      turned_away = Problem.of(error);
    }
    try {
      session.operator ??= await ask<Operator>("session");
    } catch (error) {
      const why = Problem.of(error);
      if (why.status !== 401) problem = why;
    }
    is_known = true;
  }
  void begin();

  const name = $derived(session.operator?.name);
  $effect(() => {
    if (name === undefined) return;
    return services.follow((asked) => ask<Page<Service>>("services", asked), 30);
  });

  async function log_out() {
    try {
      await ask("session", { method: "DELETE" });
      session.operator = undefined;
    } catch (error) {
      problem = Problem.of(error);
    }
  }

  const PAGES = [
    ["executions", "Executions"],
    ["schedules", "Schedules"],
    ["runners", "Runners"],
    ["audit", "Audit"],
  ] as const;

  const all = $derived(services.value?.items ?? []);
  const service = $derived(all.find((it) => it.name === place.now.parts[0]));
  const page = $derived(place.now.parts[1] ?? "executions");
  const id = $derived(page === "executions" ? place.now.parts[2] : undefined);

  // There is nothing to choose.
  $effect(() => {
    const only = all[0];
    if (place.now.parts.length === 0 && all.length === 1 && only) go([only.name]);
  });

  const title = $derived([id, service?.name].filter((it) => it !== undefined).map((it) => shown(it)));
</script>

<svelte:head><title>{[...title, "Ranvier Studio"].join(" · ")}</title></svelte:head>

{#if !is_known}
  <p class="hidden" role="status">Loading</p>
{:else if !session.operator}
  <main><Trouble problem={problem ?? turned_away} /><Login /></main>
{:else}
  <a class="hidden skip" href="#main" onclick={(event) => {
    event.preventDefault();
    document.getElementById("main")?.focus();
  }}>To the content</a>
  <header>
    <a class="brand" href={to([])}>Ranvier Studio</a>
    {#if all.length > 0}
      <label>
        <span class="hidden">Service</span>
        <select value={service?.name ?? ""} onchange={(event) => go([event.currentTarget.value])}>
          {#if !service}<option value="">All services</option>{/if}
          {#each all as it (it.name)}<option value={it.name}>{it.name}</option>{/each}
        </select>
      </label>
    {/if}
    {#if service}
      <nav aria-label="Service">
        {#each PAGES as [path, title] (path)}
          <a href={to([service.name, path])} aria-current={page === path ? "page" : undefined}
            >{title}</a
          >
        {/each}
      </nav>
    {/if}
    <span class="who">{shown(session.operator.name)}</span>
    <button type="button" onclick={log_out}>Log out</button>
  </header>
  <main id="main" tabindex="-1">
    <Trouble problem={problem ?? services.problem} />
    {#if service && !service.you}
      <h1>{service.name}</h1>
      <p class="problem" role="alert">{service.name} cannot be used: {shown(service.trouble ?? "")}</p>
    {:else if service?.you}
      {#key service.name}
        {#if page === "executions" && id !== undefined}
          {#key id}<Execution {service} you={service.you} {id} />{/key}
        {:else if page === "executions"}
          <Executions {service} you={service.you} />
        {:else if page === "schedules"}
          <Schedules {service} you={service.you} />
        {:else if page === "runners"}
          <Runners {service} you={service.you} />
        {:else if page === "audit"}
          <Audit {service} you={service.you} />
        {:else}
          <h1>There is no such page</h1>
        {/if}
      {/key}
    {:else if services.value && place.now.parts.length > 0}
      <h1>There is no such service</h1>
      <p><a href={to([])}>All services</a></p>
    {:else if services.value}
      <Services {all} />
    {/if}
  </main>
{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1.2rem;
    padding: 0.6rem 1.25rem;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }

  .brand {
    font-weight: 700;
    color: var(--text);
    text-decoration: none;
  }

  nav {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }

  nav a {
    color: var(--text);
    text-decoration: none;
    padding: 0.3rem 0.7rem;
    border-radius: 6px;
  }

  nav a:hover {
    background: var(--back);
  }

  nav a[aria-current] {
    background: var(--back);
    box-shadow: inset 0 -2px var(--accent);
    font-weight: 600;
  }

  .who {
    margin-left: auto;
    color: var(--quiet);
  }

  main {
    max-width: 86rem;
    margin: 0 auto;
    padding: 1.25rem;
    display: grid;
    gap: 1rem;
    outline: none;
  }

  .skip:focus {
    position: static;
    width: auto;
    height: auto;
    clip-path: none;
  }
</style>
