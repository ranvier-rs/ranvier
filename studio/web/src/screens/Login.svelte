<script lang="ts">
  import { onMount } from "svelte";
  import { ask, type Operator, Problem, session, type Ways } from "../api.svelte.ts";
  import Trouble from "../parts/Trouble.svelte";
  import { leave } from "../provider.ts";

  let name = $state("");
  let password = $state("");
  let is_busy = $state(false);
  let problem = $state.raw<Problem>();
  let ways = $state.raw<Ways>();

  const provider = $derived(ways?.provider);
  // It sends people back to its own address of Studio, and that has to be this one.
  const is_here = $derived(!provider || new URL(provider.studio_url).origin === location.origin);

  async function attempt(what: () => Promise<void>) {
    if (is_busy) return;
    is_busy = true;
    problem = undefined;
    try {
      await what();
    } catch (error) {
      problem = Problem.of(error);
    } finally {
      is_busy = false;
    }
  }

  onMount(() => attempt(async () => void (ways = await ask<Ways>("logins"))));

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    await attempt(async () => {
      const body = { name, password };
      password = "";
      session.operator = await ask<Operator>("session", { method: "POST", body });
    });
  }
</script>

<div class="panel">
  <h1>Ranvier Studio</h1>
  {#if provider && is_here}
    <button class="first" disabled={is_busy} onclick={() => attempt(leave)}
      >Log in with {provider.title}</button
    >
  {:else if provider}
    <p>To log in with {provider.title}, open <a href={provider.studio_url}>{provider.studio_url}</a></p>
  {/if}
  {#if ways?.passwords}
    <form onsubmit={submit}>
      <label>Name <input bind:value={name} autocomplete="username" required /></label>
      <label
        >Password
        <input
          type="password"
          bind:value={password}
          autocomplete="current-password"
          required
        /></label
      >
      <button class={provider ? "" : "first"} disabled={is_busy}>Log in</button>
    </form>
  {/if}
  <Trouble {problem} />
</div>

<style>
  div {
    width: min(22rem, 100%);
    margin: 12vh auto 0;
  }

  form {
    display: grid;
    gap: inherit;
  }
</style>
