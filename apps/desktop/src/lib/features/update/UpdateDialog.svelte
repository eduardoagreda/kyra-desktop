<!-- The newer version there is, with what every version in between brought. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Lang } from "../../i18n/i18n";
  import type { Offer } from "./offer";

  // `onUpdate` has no button yet: installing is not built.
  let { offer, lang, onLater }: { offer: Offer; lang: Lang; onLater: () => void; onUpdate: () => void } = $props();

  const notes = $derived(offer.notes.map((note) => ({ version: note.version, body: note[lang] })));
</script>

<NotesDialog id="update-title" title={t("update.title", { version: offer.version })} {notes} onConfirm={onLater} onCancel={onLater}>
  {#snippet intro()}
    <p>{t("update.current", { current: offer.current })}</p>
  {/snippet}
  {#snippet outro()}
    {#if offer.restartsService}<p class="warning">{t("update.restartsService")}</p>{/if}
    {#if !offer.canInstall}<p>{t("update.cannotInstall")}</p>{/if}
  {/snippet}
  {#snippet buttons()}
    <button type="button" class="primary" onclick={onLater}>{t("update.later")}</button>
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
