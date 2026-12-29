<script lang="ts">
  import { ask, of, type Page, Problem, type Schemas, type Service } from "../api.svelte.ts";
  import By from "../parts/By.svelte";
  import Many from "../parts/Many.svelte";
  import Time from "../parts/Time.svelte";
  import Trouble from "../parts/Trouble.svelte";
  import { go, place, to } from "../place.svelte.ts";
  import { shown } from "../text.ts";

  type Entry = Schemas["AuditEntry"];
  let { service, you }: { service: Service; you: NonNullable<Service["you"]> } = $props();

  const FILTERS = [
    ["target", "About", "executions/refund-1"],
    ["subject", "Who", ""],
    ["what", "What", "inspector.cancel"],
    ["request", "Request", ""],
  ] as const;
  const query = $derived(place.now.query);
  const filter = $derived(
    Object.fromEntries(FILTERS.map(([name]) => [name, query.get(name) ?? undefined])),
  );
  const load = $derived.by(() => {
    const path = of(service.name, "audit");
    const said = { ...filter, limit: 50 };
    return ({ after, ...asked }: { after?: string; byItself: boolean; signal?: AbortSignal }) =>
      ask<Page<Entry>>(path, { ...asked, query: { ...said, after } });
  });

  let checked = $state.raw<Schemas["AuditCheck"]>();
  let problem = $state.raw<Problem>();
  let is_checking = $state(false);

  async function check() {
    is_checking = true;
    problem = checked = undefined;
    try {
      checked = await ask<Schemas["AuditCheck"]>(of(service.name, "audit", "check"));
    } catch (error) {
      problem = Problem.of(error);
    }
    is_checking = false;
  }

  /** The execution that an entry is about. */
  const execution = (target: string | null | undefined) =>
    target?.startsWith("executions/") ? target.slice("executions/".length) : undefined;
</script>

<h1>Audit</h1>
{#if !you.roles.includes("operator")}
  <p>Only operators see what people have done.</p>
{:else}
  {#if you.tenant == null}
    <section class="panel">
      <h2>Is it as it was written?</h2>
      <p>
        <button type="button" onclick={check} disabled={is_checking}
          >{is_checking ? "Checking…" : "Check the log"}</button
        >
      </p>
      <Trouble {problem} />
      {#if checked}
        <p role="status">
          {checked.entries} entries are as they were written, {checked.open} are not sealed yet{#if checked.open_since},
            the oldest of <Time at={checked.open_since} />{/if}.
        </p>
        {#if checked.archived_to != null}
          <p>
            Those up to the seal {checked.archived_to} are in files, which have to be checked where they
            are.
          </p>
        {/if}
        {#each checked.broken as broken, at (at)}
          <p class="problem" role="alert">Not as it was: {shown(broken, true)}</p>
        {/each}
      {/if}
    </section>
  {/if}

  <div class="row end">
    {#each FILTERS as [name, title, example] (name)}
      <label
        >{title}
        <input
          value={filter[name] ?? ""}
          placeholder={example}
          onchange={(event) =>
            go([service.name, "audit"], { ...filter, [name]: event.currentTarget.value.trim() })}
        /></label
      >
    {/each}
  </div>

  {#snippet row(it: Entry)}
    {const id = $derived(execution(it.target))}
    <tr>
      <td><Time at={it.at} /></td>
      <td>
        <By actor={it.by} />{#if it.tenant != null}<br /><span class="quiet">{shown(it.tenant)}</span
          >{/if}
      </td>
      <td class="mono">{shown(it.what)}</td>
      <td class="mono">
        {#if id}<a href={to([service.name, "executions", id])}>{shown(it.target ?? "")}</a
          >{:else}{shown(it.target ?? "")}{/if}
      </td>
      <td>{shown(it.outcome ?? "")}</td>
      <td class="said">{shown(it.reason ?? "", true)}</td>
      <td>{it.is_sealed ? "yes" : "not yet"}</td>
    </tr>
  {/snippet}

  <section class="panel">
    <h2>What people have done</h2>
    <Many
      {load}
      head={["When", "Who", "What", "About", "Outcome", "Reason", "Sealed"]}
      {row}
      empty="There are no such entries."
      caption="What people have done"
    />
  </section>
{/if}
