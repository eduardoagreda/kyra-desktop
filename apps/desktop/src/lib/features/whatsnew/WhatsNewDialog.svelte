<!-- What changed since the version the author last opened, from CHANGELOG.md: shown once, closed with Done or Esc. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Note } from "./notes";

  let { version, notes, onClose }: { version: string; notes: Note[]; onClose: () => void } = $props();
</script>

<NotesDialog id="whatsnew-title" title={t("whatsNew.title", { version })} {notes} onConfirm={onClose} onCancel={onClose}>
  {#snippet buttons()}
    <button type="button" class="primary" onclick={onClose}>{t("dialog.done")}</button>
  {/snippet}
</NotesDialog>
