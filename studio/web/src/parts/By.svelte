<script lang="ts">
  import type { Schemas } from "../api.svelte.ts";
  import { shown } from "../text.ts";

  let { actor }: { actor: Schemas["Actor"] } = $props();
</script>

<span>
  {shown(actor.subject)}{#if actor.agent}{" "}(a tool){/if}{#if actor.via}{" "}<span class="quiet"
      >via {shown(actor.via)}</span
    >{/if}
</span>
