<!-- A capture that is read when it comes near and let go when it leaves: a run can have a hundred of them. -->
<script lang="ts">
  import { t } from "../../i18n/language.svelte";
  let { name, load }: { name: string; load: () => Promise<string | null> } = $props();

  let shown = $state.raw<{ url: string | null } | null>(null);
  let holder: HTMLElement;

  $effect(() => {
    const read = load;
    let isNear = false;
    const observer = new IntersectionObserver(
      (entries) => {
        const next = entries[entries.length - 1].isIntersecting;
        if (next === isNear) return;
        isNear = next;
        if (!next) {
          shown = null;
          return;
        }
        read().then(
          (url) => isNear && (shown = { url }),
          (error) => {
            console.error("reading a capture failed", error);
            if (isNear) shown = { url: null };
          },
        );
      },
      { root: holder.closest(".evidence"), rootMargin: "300px 0px" },
    );
    observer.observe(holder);
    return () => {
      isNear = false;
      observer.disconnect();
    };
  });
</script>

<span class="capture" bind:this={holder}>
  {#if shown?.url}<img src={shown.url} alt={name} />{:else if shown}<span class="none">{t("evidence.cannotShow")}</span>{/if}
</span>

<style>
  .capture {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
  }
  img {
    max-width: 100%;
    max-height: 100%;
  }
  .none {
    color: var(--k-muted);
  }
</style>
