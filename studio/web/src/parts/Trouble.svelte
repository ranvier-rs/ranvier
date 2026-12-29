<script lang="ts">
  import type { Problem } from "../api.svelte.ts";
  import { shown } from "../text.ts";

  let { problem }: { problem: Problem | undefined } = $props();
</script>

{#if problem}
  <p class="problem" role="alert">
    {shown(problem.message, true)}{#if problem.revision !== undefined}{"\n"}It has changed: its
      revision is now {problem.revision}. Look at it again before you decide.{/if}
  </p>
{/if}
