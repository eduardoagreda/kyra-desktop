<script lang="ts">
  import { cssVariables } from "$lib/platform/theme";
  import Workspace from "$lib/features/workspace/Workspace.svelte";
</script>

<svelte:head>
  {@html `<style>${cssVariables()}</style>`}
</svelte:head>

<Workspace />

<style>
  :global(html, body) {
    margin: 0;
    background: var(--k-canvas);
  }
</style>
