<script lang="ts">
  import type { LaneLook } from "./place";

  let { look }: { look: LaneLook } = $props();
</script>

{#if look === "running" || look === "exited" || look === "lost"}
  <span class="icon dot {look}" aria-hidden="true"></span>
{:else}
  <svg class="icon {look}" viewBox="0 0 14 14" aria-hidden="true">
    {#if look === "working"}
      <path d="M2.2 11.8 2.9 8.9 9.6 2.2 11.8 4.4 5.1 11.1Z" />
      <path d="M8.2 3.6 10.4 5.8" />
    {:else if look === "done"}
      <circle cx="7" cy="7" r="6.5" />
      <path d="M4 7.3 6.2 9.4 10 5" />
    {:else if look === "seen"}
      <path d="M2.5 7.5 5.6 10.5 11.5 3.8" />
    {:else if look === "needs"}
      <path class="shape" d="M7 1 13.4 12.6H.6Z" />
      <path d="M7 5.2V8.6M7 10.6V10.7" />
    {:else if look === "error"}
      <path d="M3 3 11 11M11 3 3 11" />
    {:else}
      <path d="M2 3.5 5.5 7 2 10.5M7.5 11H12" />
    {/if}
  </svg>
{/if}

<style>
  .icon {
    grid-row: 1;
    align-self: center;
    justify-self: center;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--k-idle);
  }
  .dot.running {
    background: var(--k-success);
  }
  svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: var(--k-idle);
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .working {
    stroke: var(--k-accent-soft);
  }
  .seen {
    stroke: var(--k-success);
    opacity: 0.75;
  }
  .error {
    stroke: var(--k-removed-text);
  }
  .done,
  .needs {
    stroke: var(--k-canvas);
  }
  .done circle {
    fill: var(--k-success);
    stroke: none;
  }
  .needs .shape {
    fill: var(--k-attention);
    stroke: none;
  }
</style>
