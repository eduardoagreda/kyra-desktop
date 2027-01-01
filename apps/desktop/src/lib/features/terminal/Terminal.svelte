<script lang="ts">
  import { FitAddon } from "@xterm/addon-fit";
  import { WebLinksAddon } from "@xterm/addon-web-links";
  import { Terminal } from "@xterm/xterm";
  import "@xterm/xterm/css/xterm.css";
  import { onMount } from "svelte";
  import { terminalThemeAt } from "../../platform/glass";
  import { hasReview, terminalFont, terminalScrollbar } from "../../platform/theme";
  import {
    docFind,
    openUrl,
    sessionAttach,
    sessionDetach,
    sessionList,
    sessionResize,
    sessionWrite,
  } from "../../platform/tauri";
  import { composeAtEnd, typeCommitted } from "./composition";
  import { docLinkProvider } from "./doclinks";
  import { fitWhenVisible } from "./fit";
  import { encodeBinary, encodeInput } from "./input";
  import { copyKey, lineJump, pasteKey, placeControl, resumeKey, wordJump } from "./keys";
  import { hyperlinkHandler, linkHandler } from "./links";
  import { measureLettersExactly } from "./letters";
  import { t } from "../../i18n/language.svelte";
  import { createTerminalSession } from "./session";
  import { keyOf } from "../../platform/shortcuts";
  import { useShellWidths, WIDTH_OPTIONS } from "./widths";
  import { wheelSideways } from "./wheel";

  let {
    sessionId,
    exited,
    onExited,
    folder,
    onOpenDoc,
    opacity = 100,
  }: {
    sessionId: string;
    exited: boolean;
    onExited: (code: number | null) => void;
    /** Where its shell is: a short path is looked for from here. */
    folder: string;
    /** The user opened the document at this path, which may still be being looked for. */
    onOpenDoc: (at: string | Promise<string | null>) => void;
    /** The window's opacity in percent; below 100 the terminal must be created again to let the desktop through. */
    opacity?: number;
  } = $props();
  let live: Terminal | null = null;
  $effect(() => {
    const theme = terminalThemeAt(opacity);
    if (live) live.options.theme = theme;
  });

  let host: HTMLDivElement;
  let focusTerminal = () => {};

  export const focus = () => focusTerminal();

  let problem = $state<string | null>(null);
  let finished = $state<string | null>(null);
  let restoring = $state(false);

  onMount(() => {
    const openFailed = (error: unknown) => console.error("open_url failed", error);
    const findDocs = (written: string[]) => docFind(folder, written);
    // The path of a link may not exist, or name a file by another path than its own.
    const openPrinted = (written: string) => {
      if (hasReview()) onOpenDoc(findDocs([written]).then(([path]) => path));
    };
    const term = new Terminal({
      scrollback: 10000,
      linkHandler: hyperlinkHandler(openUrl, openFailed, openPrinted),
      theme: terminalThemeAt(opacity),
      allowTransparency: opacity < 100,
      ...terminalFont,
      ...terminalScrollbar,
      ...WIDTH_OPTIONS,
    });
    live = term;
    useShellWidths(term);
    const fit = new FitAddon();
    term.loadAddon(fit);
    // The backend opens only `http` and `https`, whatever the terminal printed.
    term.loadAddon(new WebLinksAddon(linkHandler(openUrl, openFailed)));
    // A document opens in the review: where there is none, its path is only text.
    const docLinks = hasReview() ? term.registerLinkProvider(docLinkProvider(term, findDocs, (path) => onOpenDoc(path))) : null;
    term.open(host);
    measureLettersExactly(term);
    if (term.textarea) composeAtEnd(term.textarea);
    typeCommitted(term);
    wheelSideways(term);
    const fitToHost = () => {
      if (fitWhenVisible({ width: host.clientWidth, height: host.clientHeight })) fit.fit();
    };
    fitToHost();

    const session = createTerminalSession({
      terminal: {
        write: (data, parsed) => term.write(data, parsed),
        size: () => ({ cols: term.cols, rows: term.rows }),
      },
      backend: {
        attach: (onEvent) => sessionAttach(sessionId, onEvent),
        detach: () => sessionDetach(sessionId),
        input: (bytes) => sessionWrite(sessionId, bytes),
        resize: (cols, rows) => sessionResize(sessionId, cols, rows),
        exists: async () => (await sessionList()).some((s) => s.id === sessionId),
      },
      view: {
        problem: (text) => (problem = text),
        finished: (text) => (finished = text),
        restoring: (on) => (restoring = on),
        exited: onExited,
      },
      setTimer: (fn, ms) => setTimeout(fn, ms),
      clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
      alreadyExited: exited,
    });

    // Whether the C that is down copied: held, it would go on to interrupt, with its selection gone.
    let copied = false;
    term.attachCustomKeyEventHandler((ev) => {
      if (ev.type === "keydown" && keyOf(ev) === "c") {
        if (ev.repeat && copied) {
          ev.preventDefault();
          return false;
        }
        copied = false;
      }
      if (copyKey(ev, term.getSelection() !== "")) {
        ev.preventDefault();
        copied = true;
        // As the Copy of the menu does: xterm puts its selection on the clipboard when asked to copy.
        if (document.execCommand("copy")) term.clearSelection();
        else console.error("the selection was not copied");
        return false;
      }
      if (pasteKey(ev)) return false;
      const sequence = wordJump(ev) ?? lineJump(ev) ?? resumeKey(ev) ?? placeControl(ev);
      if (sequence === null) return true;
      ev.preventDefault();
      session.type(encodeInput(sequence));
      return false;
    });
    const input = term.onData((data) => session.type(encodeInput(data)));
    const binary = term.onBinary((data) => session.type(encodeBinary(data)));
    const resize = term.onResize(({ cols, rows }) => session.resize(cols, rows));
    const observer = new ResizeObserver(fitToHost);
    observer.observe(host);

    session.start();
    term.focus();
    focusTerminal = () => term.focus();

    return () => {
      session.dispose();
      observer.disconnect();
      docLinks?.dispose();
      input.dispose();
      binary.dispose();
      resize.dispose();
      term.dispose();
    };
  });
</script>

<div class="terminal">
  <div class="screen" bind:this={host}></div>
  {#if restoring && !finished}
    <p class="status" role="status">{t("terminal.restoring")}</p>
  {/if}
  {#if finished}
    <p class="banner error" role="alert">{finished}</p>
  {:else if problem}
    <p class="banner error" role="alert">{problem}</p>
  {/if}
</div>

<style>
  .terminal {
    position: relative;
    height: 100%;
    min-width: 0;
    min-height: 0;
    /* A shorter terminal leaves xterm's input where the cursor was, and typing would scroll the page down to it. */
    overflow: clip;
    /* Here and not on .screen: the fit add-on counts any padding of xterm's parent as room for columns and rows. */
    padding: 4px;
    box-sizing: border-box;
    background: var(--k-canvas);
  }
  /* xterm paints its scroll area black whatever the theme; through glass the surface above must show instead.
     It scrolls with its own slider: left to scroll, this old viewport draws a second, native bar beside it. */
  .screen :global(.xterm .xterm-viewport) {
    background-color: transparent;
    overflow-y: hidden;
  }
  .screen {
    height: 100%;
  }
  /* Bottom-left: toasts own the window's bottom-right corner. */
  .banner {
    position: absolute;
    left: 8px;
    bottom: 8px;
    margin: 0;
    padding: 4px 8px;
    border-radius: 4px;
    font: 12px ui-monospace, monospace;
  }
  .status {
    position: absolute;
    top: 8px;
    right: 8px;
    margin: 0;
    padding: 2px 8px;
    border-radius: 4px;
    font: 12px ui-monospace, monospace;
    background: var(--k-raised);
    color: var(--k-text);
    pointer-events: none;
  }
  .error {
    background: var(--k-danger);
    color: var(--k-text);
  }
</style>
