<!-- The newer version there is, with what every version in between brought. A notice: closing it decides nothing. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Lang } from "../../i18n/i18n";
  import type { UpdateIdentity } from "../../platform/protocol";
  import type { Offer } from "./offer";

  let {
    offer,
    lang,
    identity = null,
    onClose,
    onUpdate,
    onDownload,
  }: {
    offer: Offer;
    lang: Lang;
    /** What will sign the new version; null while it is not known. */
    identity?: UpdateIdentity | null;
    onClose: () => void;
    onUpdate: () => void;
    onDownload: () => void;
  } = $props();

  // Not Enter: the notice comes up by itself, maybe while the person types, and only once for each version.
  const confirm = () => {};
  const downloads = $derived(!offer.canInstall && offer.download !== null);
  const notes = $derived(offer.notes.map((note) => ({ version: note.version, body: note[lang] })));
</script>

<NotesDialog id="update-title" title={t("update.title", { version: offer.version })} {notes} onConfirm={confirm} onCancel={onClose}>
  {#snippet intro()}
    <p>{t("update.current", { current: offer.current })}</p>
  {/snippet}
  {#snippet outro()}
    {#if downloads}<p>{t("update.downloadDeb")}</p>{:else if !offer.canInstall}<p>{t("update.cannotInstall")}</p>{/if}
    {#if offer.canInstall}
      <p class="warning">{t("update.restartsService")}</p>
      <p>{t("update.agentsWritten")}</p>
      {#if identity === "new"}<p>{t("update.permissionsAgain")}</p>{/if}
    {/if}
  {/snippet}
  {#snippet buttons()}
    <button type="button" class="primary" onclick={onClose}>{t("update.later")}</button>
    {#if offer.canInstall}<button type="button" onclick={onUpdate}>{t("update.install")}</button>{/if}
    {#if downloads}<button type="button" onclick={onDownload}>{t("update.download")}</button>{/if}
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
