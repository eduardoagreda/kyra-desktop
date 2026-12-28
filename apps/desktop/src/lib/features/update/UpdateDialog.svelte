<!-- The newer version there is, with what every version in between brought. A notice: closing it decides nothing. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Lang } from "../../i18n/i18n";
  import type { Offer } from "./offer";

  let {
    offer,
    lang,
    installs = false,
    onClose,
    onUpdate,
  }: {
    offer: Offer;
    lang: Lang;
    /** Whether the steps before installing exist in this build. */
    installs?: boolean;
    onClose: () => void;
    onUpdate: () => void;
  } = $props();

  const notes = $derived(offer.notes.map((note) => ({ version: note.version, body: note[lang] })));
</script>

<NotesDialog id="update-title" title={t("update.title", { version: offer.version })} {notes} onConfirm={onClose} onCancel={onClose}>
  {#snippet intro()}
    <p>{t("update.current", { current: offer.current })}</p>
  {/snippet}
  {#snippet outro()}
    {#if offer.restartsService}<p class="warning">{t("update.restartsService")}</p>{/if}
    {#if !offer.canInstall}<p>{t("update.cannotInstall")}</p>{/if}
    {#if installs && offer.canInstall}<p>{t("update.agentsWritten")}</p>{/if}
  {/snippet}
  {#snippet buttons()}
    <button type="button" class="primary" onclick={onClose}>{t("update.later")}</button>
    {#if installs && offer.canInstall}<button type="button" onclick={onUpdate}>{t("update.install")}</button>{/if}
  {/snippet}
</NotesDialog>

<style>
  p {
    margin: 4px 0;
  }
  .warning {
    margin-top: 12px;
    font-weight: 600;
  }
</style>
