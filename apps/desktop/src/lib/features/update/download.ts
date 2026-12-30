// "Download", on a Kyra installed from its .deb: the page of the release is opened in the browser, and the person
// downloads and installs. Kyra does neither.

import { t } from "../../i18n/language.svelte";
import type { ToastOptions } from "../toasts/toasts";

export type DownloadDeps = {
  open: (address: string) => Promise<void>;
  /** Closes the dialog of the version, which stays pending. */
  close: () => void;
  notify: (message: string, options: ToastOptions) => void;
};

/** When the browser does not open, the dialog stays and the notice too, so the address can be copied. */
export async function openDownload(address: string, deps: DownloadDeps): Promise<void> {
  try {
    await deps.open(address);
  } catch (cause) {
    console.error("open_url failed", cause);
    deps.notify(t("update.download.failed", { address }), { sticky: true });
    return;
  }
  deps.close();
}
