<script lang="ts">
  import { ask, of, type Page, Problem, type Schemas, type Service } from "../api.svelte.ts";
  import Ask from "../parts/Ask.svelte";
  import By from "../parts/By.svelte";
  import Many from "../parts/Many.svelte";
  import State from "../parts/State.svelte";
  import Time from "../parts/Time.svelte";
  import Trouble from "../parts/Trouble.svelte";
  import { to } from "../place.svelte.ts";
  import { shown } from "../text.ts";

  type Schedule = Schemas["Schedule"];
  let { service, you }: { service: Service; you: NonNullable<Service["you"]> } = $props();

  const is_operator = $derived(you.roles.includes("operator"));
  const load = $derived.by(() => {
    const path = of(service.name, "schedules");
    return ({ after: _, ...asked }: { after?: string; byItself: boolean; signal?: AbortSignal }) =>
      ask<Page<Schedule>>(path, asked);
  });

  let list = $state<ReturnType<typeof Many<Schedule>>>();
  let holding = $state<ReturnType<typeof Ask>>();
  let deleting = $state<ReturnType<typeof Ask>>();
  let name = $state("");
  let problem = $state.raw<Problem>();

  async function change(path: string[], asked: { method: string; body?: unknown }) {
    await ask(of(service.name, "schedules", name, ...path), asked);
    await list?.again();
  }

  async function release(it: Schedule) {
    name = it.name;
    problem = undefined;
    try {
      await change(["release"], { method: "POST" });
    } catch (error) {
      problem = Problem.of(error);
    }
  }

  function open(it: Schedule, question: { open: () => void } | undefined) {
    name = it.name;
    question?.open();
  }
</script>

<h1>Schedules</h1>
<Trouble {problem} />

{#snippet row(it: Schedule)}
  <tr>
    <td>
      <strong>{shown(it.name)}</strong><br /><span class="quiet"
        >{shown(it.workflow)}{it.tenant != null ? `, ${shown(it.tenant)}` : ""}</span
      >
    </td>
    <td><span class="mono">{shown(it.cron)}</span><br /><span class="quiet">{shown(it.zone)}</span></td>
    <td>{#if it.is_held}—{:else if it.next}<Time at={it.next} />{/if}</td>
    <td>
      {#if it.last}<a class="mono" href={to([service.name, "executions", it.last])}>{shown(it.last)}</a
        >{/if}
      {#if it.is_running}<State name="running" />{/if}
    </td>
    <td>{it.skipped}</td>
    <td>
      {#if it.is_held}
        <State name="held" /> {#if it.by}by <By actor={it.by} />{/if}
        <span class="said">{shown(it.reason ?? "", true)}</span>
      {:else if !it.has_runner}
        <State name="no_runner" />
      {/if}
    </td>
    <td>
      {#if is_operator}
        <span class="row">
          {#if it.is_held}
            <button type="button" onclick={() => release(it)}>Release</button>
          {:else}
            <button type="button" onclick={() => open(it, holding)}>Hold…</button>
          {/if}
          {#if !it.has_runner}
            <button type="button" onclick={() => open(it, deleting)}>Delete…</button>
          {/if}
        </span>
      {/if}
    </td>
  </tr>
{/snippet}

<section class="panel">
  <Many
    bind:this={list}
    {load}
    head={["Name", "Times", "Next", "Last", "Skipped", "State", "Change"]}
    {row}
    empty="Nothing starts by itself here."
    caption="Schedules"
  />
</section>

<Ask
  bind:this={holding}
  title="Hold {shown(name)}"
  confirm="Hold it"
  act={(reason) => change(["hold"], { method: "POST", body: { reason } })}
>
  <p>It starts no more executions until somebody releases it. Those that run go on.</p>
</Ask>
<Ask
  bind:this={deleting}
  title="Delete {shown(name)}"
  confirm="Delete it"
  reason="none"
  act={() => change([], { method: "DELETE" })}
>
  <p>No runner has it any more. If one comes with it again, it begins anew.</p>
</Ask>
