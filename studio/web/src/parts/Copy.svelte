<script lang="ts">
  import { shown } from "../text.ts";

  let { text }: { text: string } = $props();
  let said = $state("Copy");

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      said = "Copied";
    } catch {
      // Without HTTPS there is no clipboard.
      said = "Select it";
    }
    setTimeout(() => (said = "Copy"), 2000);
  }
</script>

<span class="row">
  <code>{shown(text)}</code>
  <button type="button" onclick={copy} aria-label="Copy {shown(text)}"
    ><span aria-live="polite">{said}</span></button
  >
</span>

<style>
  code {
    background: var(--back);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 0.2rem 0.5rem;
  }

  button {
    min-height: 0;
    padding: 0.1rem 0.5rem;
    font-size: 0.85rem;
  }
</style>
