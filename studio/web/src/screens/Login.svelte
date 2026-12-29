<script lang="ts">
  import { ask, type Operator, Problem, session } from "../api.svelte.ts";
  import Trouble from "../parts/Trouble.svelte";

  let name = $state("");
  let password = $state("");
  let is_busy = $state(false);
  let problem = $state.raw<Problem>();

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (is_busy) return;
    is_busy = true;
    problem = undefined;
    try {
      const body = { name, password };
      session.operator = await ask<Operator>("session", { method: "POST", body });
    } catch (error) {
      problem = Problem.of(error);
      password = "";
    } finally {
      is_busy = false;
    }
  }
</script>

<form class="panel" onsubmit={submit}>
  <h1>Ranvier Studio</h1>
  <label>Name <input bind:value={name} autocomplete="username" required /></label>
  <label
    >Password
    <input type="password" bind:value={password} autocomplete="current-password" required /></label
  >
  <Trouble {problem} />
  <button class="first" disabled={is_busy}>Log in</button>
</form>

<style>
  form {
    width: min(22rem, 100%);
    margin: 12vh auto 0;
  }
</style>
