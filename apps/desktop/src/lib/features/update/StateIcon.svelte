<!-- How one line of a list goes, as a mark; the words beside it say the same. -->
<script lang="ts">
  let { state }: { state: "done" | "running" | "pending" | "failed" | "warning" } = $props();
</script>

<span class="icon {state}" aria-hidden="true">
  {#if state === "done"}
    <svg viewBox="0 0 16 16"><path d="M4.5 8.5 7 11l4.5-6" /></svg>
  {:else if state === "failed"}
    <svg viewBox="0 0 16 16"><path d="m5 5 6 6m0-6-6 6" /></svg>
  {:else if state === "warning"}
    <svg viewBox="0 0 16 16"><path d="M8 4v5m0 2.5v.5" /></svg>
  {/if}
</span>

<style>
  .icon {
    flex: none;
    box-sizing: border-box;
    width: 16px;
    height: 16px;
    border-radius: 50%;
  }
  svg {
    display: block;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .done,
  .failed,
  .warning {
    background: color-mix(in srgb, currentColor 22%, transparent);
  }
  .done {
    color: var(--k-success);
  }
  .failed {
    color: var(--k-danger);
  }
  .warning {
    color: var(--k-attention);
  }
  .pending,
  .running {
    border: 2px solid var(--k-border);
  }
  .running {
    border-top-color: var(--k-accent-soft);
    animation: turn 1s linear infinite;
  }
  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .running {
      animation: none;
    }
  }
</style>
