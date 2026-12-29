<script lang="ts">
  import { words } from "../text.ts";

  // It is said in words, and the color only helps.
  let { name, count = 1 }: { name: string; count?: number } = $props();

  const KINDS: Record<string, string> = {
    held: "wait",
    unknown: "wait",
    undo_failed: "wait",
    paused: "wait",
    draining: "wait",
    failed: "bad",
    refused: "bad",
    stopped: "bad",
    completed: "good",
    open: "good",
    running: "now",
    undoing: "now",
    partial: "now",
  };
</script>

<span class="state {KINDS[name] ?? 'other'}">{count > 1 ? `${count} ` : ""}{words(name)}</span>

<style>
  .state {
    display: inline-block;
    border: 1px solid currentColor;
    border-radius: 999px;
    padding: 0 0.55rem;
    font-size: 0.82rem;
    font-weight: 600;
    white-space: nowrap;
    color: var(--quiet);
  }

  .wait {
    color: var(--wait);
  }

  .bad {
    color: var(--bad);
  }

  .good {
    color: var(--good);
  }

  .now {
    color: var(--accent);
  }
</style>
