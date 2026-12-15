<script lang="ts">
  import { FitAddon } from "@xterm/addon-fit";
  import { Terminal } from "@xterm/xterm";
  import "@xterm/xterm/css/xterm.css";
  import { onMount } from "svelte";
  import { sessionAttach, sessionDetach, sessionInput, sessionList, sessionResize } from "../../platform/tauri";
  import { encodeBinary, encodeInput } from "./input";
  import { backoffMs, createAttachStream, MAX_REATTACH_ATTEMPTS, type StreamAction } from "./stream";

  let { sessionId, onExited }: { sessionId: string; onExited: (code: number | null) => void } = $props();

  let host: HTMLDivElement;
  let problem = $state<string | null>(null);
  let finished = $state<string | null>(null);

  onMount(() => {
    const term = new Terminal({ scrollback: 10000 });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    fit.fit();

    let disposed = false;
    let failures = 0;
    let retry: ReturnType<typeof setTimeout> | undefined;

    const report = (what: string) => (error: unknown) => {
      problem = `${what}: ${error instanceof Error ? error.message : String(error)}`;
    };

    const input = term.onData((data) => sessionInput(sessionId, encodeInput(data)).catch(report("input")));
    const binary = term.onBinary((data) => sessionInput(sessionId, encodeBinary(data)).catch(report("input")));
    const resize = term.onResize(({ cols, rows }) => sessionResize(sessionId, cols, rows).catch(report("resize")));
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(host);

    // Counts attach calls: events of a superseded stream are dropped instead of written twice.
    let generations = 0;

    function apply(actions: StreamAction[], generation: number) {
      for (const action of actions) {
        if (disposed || generation !== generations) return;
        switch (action.kind) {
          case "reset":
            term.reset();
            break;
          case "write":
            term.write(action.bytes);
            break;
          case "attached":
            failures = 0;
            problem = null;
            sessionResize(sessionId, term.cols, term.rows).catch(report("resize"));
            break;
          case "exited":
            onExited(action.code);
            break;
          case "error":
            problem = action.message;
            break;
          case "ended":
            scheduleReattach(action.reason);
            break;
        }
      }
    }

    function attach(resetOnFirst: boolean) {
      const generation = ++generations;
      const stream = createAttachStream({ resetOnFirst });
      sessionAttach(sessionId, (event) => apply(stream.handle(event), generation)).catch((error) => {
        if (!disposed && generation === generations) scheduleReattach(String(error));
      });
    }

    async function scheduleReattach(reason: string) {
      if (failures >= MAX_REATTACH_ATTEMPTS) {
        finished = `Lost the connection to this session (${reason}).`;
        return;
      }
      try {
        const sessions = await sessionList();
        if (!sessions.some((s) => s.id === sessionId)) {
          finished = "This session no longer exists.";
          return;
        }
      } catch (error) {
        report("session list")(error);
      }
      problem = `Reconnecting (${reason})`;
      retry = setTimeout(() => attach(true), backoffMs(failures++));
    }

    attach(false);
    term.focus();

    return () => {
      disposed = true;
      clearTimeout(retry);
      observer.disconnect();
      input.dispose();
      binary.dispose();
      resize.dispose();
      term.dispose();
      // The session keeps running; only this view's stream is closed.
      sessionDetach(sessionId).catch((error) => console.error("session_detach failed", error));
    };
  });
</script>

<div class="terminal">
  <div class="screen" bind:this={host}></div>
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
    background: #000;
  }
  .screen {
    height: 100%;
    padding: 4px;
    box-sizing: border-box;
  }
  .banner {
    position: absolute;
    right: 8px;
    bottom: 8px;
    margin: 0;
    padding: 4px 8px;
    border-radius: 4px;
    font: 12px ui-monospace, monospace;
  }
  .error {
    background: #7a1f1f;
    color: #fff;
  }
</style>
