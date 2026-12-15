<script lang="ts">
  import { FitAddon } from "@xterm/addon-fit";
  import { Terminal } from "@xterm/xterm";
  import "@xterm/xterm/css/xterm.css";
  import { onMount } from "svelte";
  import { sessionAttach, sessionDetach, sessionInput, sessionList, sessionResize } from "../../platform/tauri";
  import { createInputGate, encodeBinary, encodeInput } from "./input";
  import { createReattacher } from "./reattach";
  import { createAttachStream, toTerminalWrite, type StreamAction } from "./stream";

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

    const report = (what: string) => (error: unknown) => {
      problem = `${what}: ${error instanceof Error ? error.message : String(error)}`;
    };

    const gate = createInputGate((bytes: Uint8Array) => sessionInput(sessionId, bytes).catch(report("input")));
    const input = term.onData((data) => gate.forward(encodeInput(data)));
    const binary = term.onBinary((data) => gate.forward(encodeBinary(data)));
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
          case "write":
            term.write(toTerminalWrite(action)!);
            break;
          case "attached":
            // xterm parses writes later; this callback runs once the whole replay has been parsed.
            term.write("", () => {
              if (generation === generations) gate.open();
            });
            reattacher.attached();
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
            void reattacher.schedule(action.reason);
            break;
        }
      }
    }

    function attach(resetOnFirst: boolean) {
      if (disposed) return;
      const generation = ++generations;
      gate.close();
      const stream = createAttachStream({ resetOnFirst });
      sessionAttach(sessionId, (event) => apply(stream.handle(event), generation))
        .then(() => {
          // An attach that landed after unmount would otherwise outlive the view.
          if (disposed) sessionDetach(sessionId).catch((error) => console.error("session_detach failed", error));
        })
        .catch((error) => {
          if (!disposed && generation === generations) void reattacher.schedule(String(error));
        });
    }

    const reattacher = createReattacher({
      sessionExists: async () => (await sessionList()).some((s) => s.id === sessionId),
      attach: () => attach(true),
      setTimer: (fn, ms) => setTimeout(fn, ms),
      clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
      notify: (note) => {
        if (note.kind === "gone") finished = "This session no longer exists.";
        else if (note.kind === "gave-up") finished = `Lost the connection to this session (${note.reason}).`;
        else if (note.kind === "list-failed") report("session list")(note.error);
        else problem = `Reconnecting (${note.reason})`;
      },
    });

    attach(false);
    term.focus();

    return () => {
      disposed = true;
      reattacher.dispose();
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
