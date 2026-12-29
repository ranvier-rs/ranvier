<script lang="ts">
  import { tick } from "svelte";
  import { ask, Live, of, type Page, Problem, type Schemas, type Service } from "../api.svelte.ts";
  import Ask from "../parts/Ask.svelte";
  import Boxes from "../parts/Boxes.svelte";
  import By from "../parts/By.svelte";
  import Copy from "../parts/Copy.svelte";
  import Many from "../parts/Many.svelte";
  import State from "../parts/State.svelte";
  import Time from "../parts/Time.svelte";
  import Trouble from "../parts/Trouble.svelte";
  import { to } from "../place.svelte.ts";
  import { boxes } from "../plan.ts";
  import { command, shown, words } from "../text.ts";

  type Offer = Schemas["Offer"];
  type Event = Schemas["Event"];
  type Seen = Schemas["Explanation"];
  let {
    service,
    you,
    id,
  }: { service: Service; you: NonNullable<Service["you"]>; id: string } = $props();

  const seen = new Live<Seen>();
  const definition = new Live<Schemas["Definition"]>();
  $effect(() => seen.follow((asked) => ask<Seen>(of(service.name, "executions", id), asked), 5));
  $effect(() =>
    definition.follow(
      (asked) => ask<Schemas["Definition"]>(of(service.name, "executions", id, "definition"), asked),
      600,
    ),
  );

  let history = $state<ReturnType<typeof Many<Event>>>();
  const load_history = $derived.by(() => {
    const path = of(service.name, "executions", id, "history");
    return ({ after, ...asked }: { after?: string; byItself: boolean; signal?: AbortSignal }) =>
      ask<Page<Event>>(path, { ...asked, query: { after, limit: 200 } });
  });

  const is_operator = $derived(you.roles.includes("operator"));
  const has_ended = $derived(seen.value?.execution.ended_at != null);
  let news = $state("");

  /** What the reader looked at when they opened the question. It does not follow. */
  let chosen = $state.raw<{ seen: Seen; offer?: Offer }>();
  let value = $state("");
  let new_id = $state("");
  let deciding = $state<ReturnType<typeof Ask>>();
  let approving = $state<ReturnType<typeof Ask>>();
  let rejecting = $state<ReturnType<typeof Ask>>();
  let cancelling = $state<ReturnType<typeof Ask>>();
  let pausing = $state<ReturnType<typeof Ask>>();

  const TITLES: Record<string, string> = {
    happened: "It happened",
    did_not_happen: "It did not happen",
    run_again: "Do it again",
    close: "End it as it is",
    restart: "Do all of it again",
  };
  const name = (offer: Offer) => TITLES[offer.action] ?? words(offer.action);
  const title = (offer: Offer) =>
    `${name(offer)}${offer.step ? `: ${offer.undo ? "undo of " : ""}${shown(offer.step)}` : ""}`;

  async function decide(offer: Offer) {
    if (!seen.value) return;
    chosen = { seen: seen.value, offer };
    value = "";
    new_id = `${id}-2`;
    // The question is there only once something is chosen.
    await tick();
    deciding?.open();
  }

  function told(action: Schemas["Action"]): string {
    const about = "step" in action ? `: ${shown(action.step)}` : "";
    const as = "new_id" in action ? ` as ${shown(action.new_id)}` : "";
    return `${TITLES[action.kind] ?? words(action.kind)}${about}${as}`;
  }

  function answer(question: { open: () => void } | undefined) {
    if (!seen.value) return;
    chosen = { seen: seen.value };
    question?.open();
  }

  function action(offer: Offer): Schemas["Action"] {
    const step = offer.step ?? "";
    switch (offer.action) {
      case "happened":
        return { kind: "happened", step, value: offer.undo ? null : json(value) };
      case "did_not_happen":
        return { kind: "did_not_happen", step };
      case "run_again":
        return { kind: "run_again", step };
      case "restart":
        return { kind: "restart", new_id };
      case "close":
        return { kind: "close" };
    }
  }

  function json(text: string): unknown {
    try {
      return JSON.parse(text);
    } catch {
      throw new Problem(0, 'The value is no JSON. A text is in quotes: "p-7". Nothing is null.');
    }
  }

  async function act(action: Schemas["Action"], reason: string) {
    if (!chosen) return;
    const body = { revision: chosen.seen.execution.revision, action, reason };
    const path = of(service.name, "executions", id, "actions");
    const acted = await ask<Schemas["Acted"]>(path, { method: "POST", body });
    news =
      acted.outcome === "proposed"
        ? "It is proposed. Nothing happens until another person approves it."
        : "It is done.";
    await look();
  }

  async function change(what: "pause" | "resume" | "cancel", then: string) {
    await ask(of(service.name, "executions", id, what), { method: "POST" });
    news = then;
    await look();
  }

  async function resume() {
    try {
      await change("resume", "It goes on.");
    } catch (error) {
      seen.problem = Problem.of(error);
    }
  }

  const look = () => Promise.all([seen.again(), history?.again()]);

  /** What the execution does once this is decided. */
  function leads_to(offer: Offer): string {
    const then = offer.leads_to;
    if (!then) return "";
    const step = then.step ? shown(then.step) : "";
    const undoes = then.undoes.map((step) => shown(step)).join(", ");
    const more = undoes ? `, and ${undoes} ${then.undoes.length > 1 ? "are" : "is"} undone` : "";
    switch (then.state) {
      case "ready":
      case "running":
      case "waiting":
        return `Then it goes on with ${step}${more}.`;
      case "held":
        return `Then it waits for a person at ${step}${more}.`;
      case "failed":
        return `Then it has failed${more}.`;
      default:
        return `Then it is ${then.state}${more}.`;
    }
  }

  /** Those about the same step belong together: there is one question to ask about it. */
  function together(offers: Offer[]): Offer[][] {
    const groups = new Map<string, Offer[]>();
    for (const offer of offers) {
      const about = `${offer.undo} ${offer.step}`;
      groups.set(about, [...(groups.get(about) ?? []), offer]);
    }
    return [...groups.values()];
  }

  const AWAITED = { signal: "a signal", time: "a time", execution: "another execution" };
  const drawn = $derived(boxes(definition.value?.plan, seen.value?.steps));
</script>

<p><a href={to([service.name, "executions"])}>Executions</a></p>
<div class="row">
  <h1 class="mono">{shown(id)}</h1>
  {#if seen.value}<State name={seen.value.execution.state} />{/if}
</div>
<Trouble problem={seen.problem} />
<p role="status" class={{ hidden: !news }}>{news}</p>

{#if seen.value}
  {const { execution, offers, awaited, proposal, unread } = $derived(seen.value)}
  <section class="panel">
    {#if execution.reason}
      <p class="said">
        {#if execution.step}<strong class="mono">{shown(execution.step)}</strong>:{" "}{/if}{shown(
          execution.reason,
          true,
        )}
      </p>
    {/if}
    <dl>
      <div><dt>Workflow</dt><dd>{shown(execution.workflow)}</dd></div>
      {#if execution.tenant != null}
        <div><dt>Tenant</dt><dd>{shown(execution.tenant)}</dd></div>
      {/if}
      <div><dt>Started by</dt><dd><By actor={execution.caller} /></dd></div>
      <div><dt>Started</dt><dd><Time at={execution.started_at} /></dd></div>
      <div><dt>Changed</dt><dd><Time at={execution.updated_at} /></dd></div>
      <div><dt>Revision</dt><dd>{execution.revision}</dd></div>
      {#if execution.parent}
        <div>
          <dt>Waited for by</dt>
          <dd>
            <a class="mono" href={to([service.name, "executions", execution.parent])}
              >{shown(execution.parent)}</a
            >
          </dd>
        </div>
      {/if}
    </dl>
    {#each awaited as it (it.step)}
      <p>
        <span class="mono">{shown(it.step)}</span> waits for {AWAITED[it.what]}{#if it.execution}{" "}<a
            class="mono"
            href={to([service.name, "executions", it.execution])}>{shown(it.execution)}</a
          >{/if}{#if it.until}, until <Time at={it.until} />{/if}.
      </p>
    {/each}
    {#if is_operator && !has_ended}
      <div class="row">
        {#if execution.state === "paused"}
          <button type="button" onclick={resume}>Go on</button>
        {:else}
          <button type="button" onclick={() => pausing?.open()}>Pause…</button>
        {/if}
        <button type="button" onclick={() => cancelling?.open()}>Cancel…</button>
      </div>
    {/if}
  </section>

  {#if proposal}
    <section class="panel proposal">
      <h2>Waiting for approval</h2>
      <p>
        <By actor={proposal.by} /> has proposed:
        <strong
          >{told(proposal.action)}</strong
        >
      </p>
      {#if proposal.hides_value}
        <p>It has a value that only operators see.</p>
      {:else if "value" in proposal.action && proposal.action.value != null}
        <p>With the value <code>{shown(JSON.stringify(proposal.action.value))}</code></p>
      {/if}
      <p class="said">{shown(proposal.reason, true)}</p>
      {#if is_operator}
        {#if proposal.by.subject === you.subject}
          <p class="quiet">Another person has to approve it. You can take it back.</p>
        {:else if you.may_approve}
          <p class="row">
            <button class="first" type="button" onclick={() => answer(approving)}>Approve…</button>
          </p>
        {/if}
        {#if !you.may_approve}
          <p>
            Nobody can approve here: {service.name} takes that only from people themselves, with a
            credential of their own:
          </p>
          <Copy text={command("approve", service.url, id, execution.revision)} />
        {/if}
        <p>
          <button type="button" onclick={() => answer(rejecting)}
            >{proposal.by.subject === you.subject ? "Take it back…" : "Turn it down…"}</button
          >
        </p>
      {/if}
    </section>
  {/if}

  {#if offers.length > 0}
    <section class="panel">
      <h2>What can be done</h2>
      {#if !is_operator}<p class="quiet">Only operators decide.</p>{/if}
      {#each together(offers) as group (`${group[0]?.undo} ${group[0]?.step}`)}
        {const first = $derived(group[0])}
        <div class="about">
          <h3>
            {#if first?.step}{first.undo ? "The undo of " : ""}<span class="mono">{shown(first.step)}</span
              >{:else}The whole execution{/if}
          </h3>
          {#if first?.reason && first.reason !== execution.reason}
            <p class="said">{shown(first.reason, true)}</p>
          {/if}
          {#if first?.idempotency_key}
            <div class="row">
              Ask whoever takes it what happened, with this key: <Copy text={first.idempotency_key} />
            </div>
          {/if}
          <ul>
            {#each group as offer (offer.action)}
              <li class="row">
                {#if is_operator}
                  <button type="button" onclick={() => decide(offer)}>{name(offer)}…</button>
                {:else}
                  <strong>{name(offer)}</strong>
                {/if}
                <span>
                  {leads_to(offer)}
                  {#if offer.needs_approval}Another person has to approve it.{/if}
                </span>
              </li>
            {/each}
          </ul>
        </div>
      {/each}
    </section>
  {/if}

  <section class="panel">
    <h2>Steps</h2>
    {#if unread}<p class="problem">More cannot be said: {shown(unread, true)}</p>{/if}
    {#if definition.value}
      <p class="quiet">{shown(definition.value.workflow)}, version {shown(definition.value.version)}</p>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -- it scrolls, also with the keyboard -->
      <div class="wide drawing" role="region" aria-label="Steps" tabindex="0">
        <Boxes boxes={drawn} now={has_ended ? undefined : execution.step} />
      </div>
    {:else}
      <Trouble problem={definition.problem} />
    {/if}
  </section>
{/if}

{#snippet row(it: Event)}
  <tr>
    <td><Time at={it.at} /></td>
    <td class="mono">
      {it.undo ? "undo of " : ""}{shown(it.step ?? "")}{it.attempt != null ? ` #${it.attempt}` : ""}
    </td>
    <td>
      {words(it.what)}{it.detail ? `: ${words(it.detail)}` : ""}
      {#if it.execution}
        <a class="mono" href={to([service.name, "executions", it.execution])}>{shown(it.execution)}</a>
      {/if}
    </td>
    <td>
      {#if it.by}<By actor={it.by} />{/if}{#if it.approved_by}, approved by <By
          actor={it.approved_by}
        />{/if}
    </td>
    <td class="said">{shown(it.reason ?? "", true)}</td>
  </tr>
{/snippet}

<section class="panel">
  <h2>What has happened</h2>
  <Many
    bind:this={history}
    load={load_history}
    seconds={5}
    head={["When", "Step", "What", "Who", "Reason"]}
    {row}
    empty="Nothing yet."
    caption="What has happened"
  />
</section>

{#if chosen?.offer}
  {const offer = $derived(chosen.offer)}
  <Ask
    bind:this={deciding}
    title={title(offer)}
    confirm={offer.needs_approval ? "Propose it" : "Do it"}
    act={(reason) => act(action(offer), reason)}
  >
    <p>{leads_to(offer)}{offer.needs_approval ? " Another person has to approve it." : ""}</p>
    {#snippet fields()}
      {#if offer.action === "happened" && !offer.undo}
        <label
          >What the step answered, as JSON
          <textarea class="mono" bind:value rows="3" required spellcheck="false"></textarea></label
        >
      {/if}
      {#if offer.action === "restart"}
        <label>The id of the new execution <input class="mono" bind:value={new_id} required /></label>
      {/if}
    {/snippet}
  </Ask>
{/if}
<Ask
  bind:this={approving}
  title="Approve what {shown(chosen?.seen.proposal?.by.subject ?? '')} has proposed"
  confirm="Approve it"
  reason="optional"
  act={(reason) => act({ kind: "approve" }, reason)}
>
  {#if chosen?.seen.proposal}<p><strong>{told(chosen.seen.proposal.action)}</strong></p>{/if}
</Ask>
<Ask
  bind:this={rejecting}
  title="Turn the proposal down"
  confirm="Turn it down"
  reason="optional"
  act={(reason) => act({ kind: "reject" }, reason)}
/>
<Ask
  bind:this={cancelling}
  title="Cancel {shown(id)}"
  confirm="Cancel it"
  reason="none"
  act={() => change("cancel", "It is being cancelled.")}
>
  <p>It begins no more steps, and what it has done is undone.</p>
</Ask>
<Ask
  bind:this={pausing}
  title="Pause {shown(id)}"
  confirm="Pause it"
  reason="none"
  act={() => change("pause", "It begins no more steps.")}
>
  <p>It begins no more steps until somebody lets it go on.</p>
</Ask>

<style>
  dl {
    display: flex;
    flex-wrap: wrap;
    gap: 0.6rem 1.8rem;
    margin: 0;
  }

  dt {
    font-size: 0.82rem;
    color: var(--quiet);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .proposal {
    border-color: var(--wait);
  }

  .about {
    display: grid;
    gap: 0.5rem;
  }

  .about + .about {
    border-top: 1px solid var(--line);
    padding-top: 0.75rem;
  }

  .about ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.5rem;
  }

  .drawing {
    padding: 4px 4px 0.6rem;
  }
</style>
