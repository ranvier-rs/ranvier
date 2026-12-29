<script lang="ts" module>
  // One clock for all of them.
  const clock = $state({ now: Date.now() });
  setInterval(() => (clock.now = Date.now()), 1000);
</script>

<script lang="ts">
  import { away, local } from "../text.ts";

  let { at }: { at: string } = $props();
</script>

<time datetime={at} title="{at} (UTC)">
  {local(at)} <span class="quiet">({away(at, clock.now)})</span>
</time>

<style>
  time {
    white-space: nowrap;
  }
</style>
