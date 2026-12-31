<script lang="ts">
  import { onMount } from "svelte";
  import { keepFocusOffButtons } from "$lib/platform/buttonfocus";
  import { cssVariables } from "$lib/platform/theme";
  import Workspace from "$lib/features/workspace/Workspace.svelte";

  onMount(() => keepFocusOffButtons(document));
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
