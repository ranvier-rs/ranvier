<script lang="ts">
  import { ask, Live, of, type Page, Problem, type Schemas, type Service } from "../api.svelte.ts";
  import Ask from "../parts/Ask.svelte";
  import Boxes from "../parts/Boxes.svelte";
  import By from "../parts/By.svelte";
  import Many from "../parts/Many.svelte";
  import State from "../parts/State.svelte";
  import Time from "../parts/Time.svelte";
  import Trouble from "../parts/Trouble.svelte";
  import { to } from "../place.svelte.ts";
  import { boxes } from "../plan.ts";
  import { shown } from "../text.ts";

  type Runner = Schemas["Runner"];
  type Mode = Schemas["Mode"];
  let { service, you }: { service: Service; you: NonNullable<Service["you"]> } = $props();

  const decides = $derived(you.tenant == null && you.roles.includes("operator"));
  const store = new Live<Schemas["StoreState"]>();
  const plans = new Live<Page<Schemas["Definition"]>>();
  $effect(() => store.follow((asked) => ask(of(service.name, "store"), asked), 10));
  $effect(() => plans.follow((asked) => ask(of(service.name, "plans"), asked), 60));
  const load = $derived.by(() => {
    const path = of(service.name, "runners");
    return ({ after: _, ...asked }: { after?: string; byItself: boolean; signal?: AbortSignal }) =>
      ask<Page<Runner>>(path, asked);
  });

  const MODES: Record<Mode, { button: string; means: string }> = {
    open: { button: "Take everything", means: "It takes everything." },
    draining: {
      button: "Take nothing new",
      means: "It takes no new executions. Those that are there go on to their end.",
    },
    stopped: {
      button: "Stop everything",
      means: "It takes no new executions, and no step of the others begins.",
    },
  };
  let mode = $state<Mode>("open");
  let setting = $state<ReturnType<typeof Ask>>();

  async function set(reason: string) {
    await ask(of(service.name, "store", "mode"), { method: "PUT", body: { mode, reason } });
    await store.again();
  }

  let checked = $state.raw<Schemas["Check"]>();
  let problem = $state.raw<Problem>();
  let is_checking = $state(false);

  async function check() {
    is_checking = true;
    problem = checked = undefined;
    try {
      checked = await ask<Schemas["Check"]>(of(service.name, "check"));
    } catch (error) {
      problem = Problem.of(error);
    }
    is_checking = false;
  }
</script>

<h1>Runners</h1>
<section class="panel">
  <h2>The store</h2>
  <Trouble problem={store.problem} />
  {#if store.value}
    {const it = $derived(store.value)}
    <p>
      <State name={it.mode} />
      {MODES[it.mode].means}
      {it.is_done ? "Every execution has ended." : "There are executions that have not ended."}
      {#if it.requires_encryption}It takes only executions that are encrypted.{/if}
    </p>
    {#if it.at}
      <p class="quiet">
        Since <Time at={it.at} />{#if it.by}{" "}by <By actor={it.by} />{/if}{#if it.reason}:
          <span class="said">{shown(it.reason, true)}</span>{/if}
      </p>
    {/if}
    {#if decides}
      <div class="row">
        {#each Object.entries(MODES) as [name, { button }] (name)}
          {#if name !== it.mode}
            <button
              type="button"
              onclick={() => {
                mode = name as Mode;
                setting?.open();
              }}>{button}…</button
            >
          {/if}
        {/each}
      </div>
    {/if}
  {/if}
</section>

{#snippet row(it: Runner)}
  <tr>
    <td class="mono">{shown(it.name)}</td>
    <td><Time at={it.seen_at} /></td>
    <td>
      {#each it.workflows as flow (`${flow.workflow} ${flow.fingerprint}`)}
        <div>
          {shown(flow.workflow)}, version {shown(flow.version)}
          <span class="mono quiet">{shown(flow.fingerprint.slice(0, 12))}</span>
        </div>
      {/each}
    </td>
  </tr>
{/snippet}

<section class="panel">
  <h2>Who does the work</h2>
  <Many
    {load}
    head={["Runner", "Last seen", "Workflows"]}
    {row}
    empty="No runner has given a sign of life within the last 30 seconds."
    caption="Runners"
  />
</section>

{#if decides}
  <section class="panel">
    <h2>What they cannot go on with</h2>
    <p>
      <button type="button" onclick={check} disabled={is_checking}
        >{is_checking ? "Checking…" : "Check all executions"}</button
      >
    </p>
    <Trouble {problem} />
    {#if checked}
      <p role="status">{checked.fit} can go on, {checked.unfit.length} cannot.</p>
      {#if checked.unfit.length > 0}
        <div class="wide">
          <table>
            <thead>
              <tr>
                {#each ["Execution", "Workflow", "Step", "Reason"] as name (name)}<th scope="col"
                    >{name}</th
                  >{/each}
              </tr>
            </thead>
            <tbody>
              {#each checked.unfit as it (it.execution)}
                <tr>
                  <td
                    ><a class="mono" href={to([service.name, "executions", it.execution])}
                      >{shown(it.execution)}</a
                    ></td
                  >
                  <td>{shown(it.workflow)}</td>
                  <td class="mono">{shown(it.step ?? "")}</td>
                  <td class="said">{shown(it.reason, true)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    {/if}
  </section>
{/if}

<section class="panel">
  <h2>The workflows they have</h2>
  <Trouble problem={plans.problem} />
  {#each plans.value?.items ?? [] as it (`${it.workflow} ${it.fingerprint}`)}
    <details>
      <summary
        >{shown(it.workflow)}, version {shown(it.version)}
        <span class="mono quiet">{shown(it.fingerprint.slice(0, 12))}</span></summary
      >
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -- it scrolls, also with the keyboard -->
      <div class="wide drawing" role="region" aria-label={shown(it.workflow)} tabindex="0">
        <Boxes boxes={boxes(it.plan)} />
      </div>
    </details>
  {/each}
</section>

<Ask bind:this={setting} title={MODES[mode].button} confirm={MODES[mode].button} act={set}>
  <p>{MODES[mode].means} This is for all processes that use the store.</p>
</Ask>

<style>
  .drawing {
    padding: 0.75rem 4px;
  }

  summary {
    cursor: pointer;
  }
</style>
