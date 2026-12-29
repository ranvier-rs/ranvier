<script lang="ts">
  import type { Snippet } from "svelte";
  import { Problem } from "../api.svelte.ts";
  import Trouble from "./Trouble.svelte";

  // A question before something is done: what somebody clicks on opens it, and nothing has
  // happened until they say why and confirm.
  let {
    title,
    confirm,
    reason = "required",
    act,
    children,
    fields,
  }: {
    title: string;
    /** What the button that does it says. */
    confirm: string;
    reason?: "required" | "optional" | "none";
    act: (reason: string) => Promise<void>;
    children?: Snippet;
    fields?: Snippet;
  } = $props();

  const id = $props.id();
  let dialog = $state<HTMLDialogElement>();
  let why = $state("");
  let is_busy = $state(false);
  let problem = $state.raw<Problem>();

  export function open(): void {
    why = "";
    problem = undefined;
    dialog?.showModal();
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (is_busy) return;
    is_busy = true;
    problem = undefined;
    try {
      await act(why);
      dialog?.close();
    } catch (error) {
      problem = Problem.of(error);
    } finally {
      is_busy = false;
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="{id}-title">
  <form onsubmit={submit} class="stack">
    <h2 id="{id}-title">{title}</h2>
    {@render children?.()}
    {@render fields?.()}
    {#if reason !== "none"}
      <label>
        Why{reason === "optional" ? " (can be empty)" : ""}
        <textarea bind:value={why} rows="3" required={reason === "required"}></textarea>
        <span>It is kept with the execution, for whoever reads it later.</span>
      </label>
    {/if}
    <Trouble {problem} />
    <div class="row">
      <button class="first" disabled={is_busy}>{confirm}</button>
      <button type="button" onclick={() => dialog?.close()}>Do nothing</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--panel);
    color: var(--text);
    padding: 1.25rem;
    width: min(36rem, calc(100vw - 2rem));
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 45%);
  }
</style>
