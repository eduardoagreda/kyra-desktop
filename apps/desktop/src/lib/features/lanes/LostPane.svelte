<script lang="ts">
  /** What a lost terminal's pane says: there is no process to attach to and no screen to show. */
  let { folder }: { folder: string } = $props();
</script>

<div class="lost" role="status">
  <p>This terminal was lost when its session service stopped. Its screen was not saved.</p>
  <p class="folder">{folder}</p>
</div>

<style>
  .lost {
    padding: 16px;
    font: 12px ui-monospace, monospace;
    color: var(--k-muted);
  }
  p {
    margin: 0 0 6px;
  }
  .folder {
    color: var(--k-text);
    overflow-wrap: anywhere;
  }
</style>
