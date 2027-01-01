<!-- The newer version there is, with what every version in between brought. A notice: closing it decides nothing. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import { system } from "../../platform/theme";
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
    /** Opens the page of the release; rejects when the browser does not open. */
    onDownload: () => Promise<void>;
  } = $props();

  // Not Enter: the notice comes up by itself, maybe while the person types, and only once for each version.
  const confirm = () => {};
  const downloads = $derived(!offer.canInstall && offer.download !== null);
  let opening = false;
  let notOpened = $state(false);
  // Said here and not in a notice, which would be under the dialog's backdrop.
  async function download() {
    if (opening) return;
    opening = true;
    try {
      await onDownload();
      notOpened = false;
    } catch (cause) {
      console.error("open_url failed", cause);
      notOpened = true;
    } finally {
      opening = false;
    }
  }
  const notes = $derived(offer.notes.map((note) => ({ version: note.version, body: note[lang] })));
</script>

<NotesDialog id="update-title" title={t("update.title", { version: offer.version })} {notes} onConfirm={confirm} onCancel={onClose}>
  {#snippet intro()}
    <p>{t("update.current", { current: offer.current })}</p>
  {/snippet}
  {#snippet outro()}
    {#if downloads}<p>{t(system() === "windows" ? "update.downloadWindows" : "update.downloadDeb")}</p>{:else if !offer.canInstall}<p>{t("update.cannotInstall")}</p>{/if}
    {#if notOpened}
      <p role="alert">{t("update.download.failed")} <span class="address">{offer.download}</span></p>
    {/if}
    {#if offer.canInstall}
      <p class="warning">{t("update.restartsService")}</p>
      <p>{t("update.agentsWritten")}</p>
      {#if identity === "new"}<p>{t("update.permissionsAgain")}</p>{/if}
    {/if}
  {/snippet}
  {#snippet buttons()}
    <button type="button" class="primary" onclick={onClose}>{t("update.later")}</button>
    {#if offer.canInstall}<button type="button" onclick={onUpdate}>{t("update.install")}</button>{/if}
    {#if downloads}<button type="button" onclick={download}>{t("update.download")}</button>{/if}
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
  .address {
    overflow-wrap: anywhere;
    cursor: text;
    user-select: all;
    -webkit-user-select: all;
  }
</style>
