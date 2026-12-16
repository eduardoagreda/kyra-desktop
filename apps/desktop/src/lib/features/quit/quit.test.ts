import { describe, expect, it } from "vitest";
import type { AgentInfo, Preferences } from "../../platform/protocol";
import { createPreferences, DEFAULT_PREFERENCES } from "../../platform/preferences";
import { agentLine, createQuitFlow, formatFootprint, stopLabel, type QuitDialogState } from "./quit";

const agent = (id: string, kib = 512 * 1024): AgentInfo => ({ session_id: id, name: "claude", footprint_kib: kib });

function harness(options: { agents?: AgentInfo[]; saved?: Partial<Preferences> | Error; failStop?: string[] } = {}) {
  const calls: string[] = [];
  const saves: Preferences[] = [];
  const notices: string[] = [];
  const shown: (QuitDialogState | null)[] = [];
  const flow = createQuitFlow({
    agents: async () => (calls.push("summary"), options.agents ?? []),
    stop: async (id) => {
      calls.push(`stop ${id}`);
      if (options.failStop?.includes(id)) throw new Error(`cannot stop ${id}`);
    },
    exit: async () => void calls.push("exit"),
    preferences: createPreferences({
      load: async () => {
        if (options.saved instanceof Error) throw options.saved;
        return { ...DEFAULT_PREFERENCES, reviewLayout: "one-at-a-time", docsShare: 0.6, ...options.saved };
      },
      save: async (preferences) => void saves.push(preferences),
    }),
    show: (dialog) => void shown.push(dialog),
    notify: (message) => void notices.push(message),
  });
  const count = (prefix: string) => calls.filter((c) => c.startsWith(prefix)).length;
  return { flow, calls, saves, notices, shown, count };
}

describe("quit flow", () => {
  it("Cmd+Q shows the dialog with every agent and does nothing else yet", async () => {
    const h = harness({ agents: [agent("a"), agent("b")] });
    await h.flow.requested();
    expect(h.shown).toEqual([{ agents: [agent("a"), agent("b")] }]);
    expect(h.count("stop") + h.count("exit")).toBe(0);
  });

  it("Quit with stop checked stops exactly the N agents, then exits once", async () => {
    const h = harness({ agents: [agent("a"), agent("b"), agent("c")] });
    await h.flow.requested();
    await h.flow.confirm({ stopAgents: true, dontAsk: false });
    expect(h.count("stop")).toBe(3);
    expect(h.count("exit")).toBe(1);
    expect(h.calls.at(-1)).toBe("exit");
    expect(h.saves).toHaveLength(0);
  });

  it("Quit without stop exits once and stops nothing", async () => {
    const h = harness({ agents: [agent("a"), agent("b")] });
    await h.flow.requested();
    await h.flow.confirm({ stopAgents: false, dontAsk: false });
    expect(h.count("stop")).toBe(0);
    expect(h.count("exit")).toBe(1);
  });

  it("Cancel sends nothing, saves nothing and closes the dialog", async () => {
    const h = harness({ agents: [agent("a")] });
    await h.flow.requested();
    h.flow.cancel();
    await h.flow.confirm({ stopAgents: true, dontAsk: true });
    expect(h.count("stop") + h.count("exit")).toBe(0);
    expect(h.saves).toHaveLength(0);
    expect(h.shown.at(-1)).toBeNull();
  });

  it("Don't ask again + Quit saves the choice once, with the checkbox value", async () => {
    const h = harness({ agents: [agent("a")] });
    await h.flow.requested();
    await h.flow.confirm({ stopAgents: false, dontAsk: true });
    expect(h.saves).toEqual([{ ...DEFAULT_PREFERENCES, confirmQuit: false, stopAgents: false, reviewLayout: "one-at-a-time", docsShare: 0.6 }]);
    expect(h.count("exit")).toBe(1);
  });

  it("a quit choice keeps the review layout and the sizes the user had", async () => {
    const h = harness({ agents: [agent("a")] });
    await h.flow.requested();
    await h.flow.confirm({ stopAgents: true, dontAsk: true });
    expect(h.saves[0]).toMatchObject({ reviewLayout: "one-at-a-time", docsShare: 0.6, terminalStripPx: 144 });
  });

  it("a saved choice quits at once: no dialog, its stop setting applied", async () => {
    const stopping = harness({ agents: [agent("a"), agent("b")], saved: { confirmQuit: false, stopAgents: true } });
    await stopping.flow.requested();
    const keeping = harness({ agents: [agent("a")], saved: { confirmQuit: false, stopAgents: false } });
    await keeping.flow.requested();
    expect(stopping.shown.length + keeping.shown.length).toBe(0);
    expect([stopping.count("stop"), stopping.count("exit")]).toEqual([2, 1]);
    expect([keeping.count("stop"), keeping.count("exit")]).toEqual([0, 1]);
  });

  it("unreadable preferences fall back to asking", async () => {
    const h = harness({ saved: new Error("disk") });
    await h.flow.requested();
    expect(h.shown).toEqual([{ agents: [] }]);
    expect(h.count("exit")).toBe(0);
  });

  it("a failing stop is one toast and never blocks quitting", async () => {
    const h = harness({ agents: [agent("a"), agent("b"), agent("c")], failStop: ["a", "c"] });
    await h.flow.requested();
    await h.flow.confirm({ stopAgents: true, dontAsk: false });
    expect(h.count("stop")).toBe(3);
    expect(h.count("exit")).toBe(1);
    expect(h.notices).toHaveLength(1);
  });

  it("a second Cmd+Q while the dialog is open does not ask twice", async () => {
    const h = harness({ agents: [agent("a")] });
    await h.flow.requested();
    await h.flow.requested();
    expect(h.count("summary")).toBe(1);
    expect(h.shown).toHaveLength(1);
  });
});

describe("quit dialog text", () => {
  it("formats a footprint as MB below a GiB and GB from there", () => {
    expect([0, 1, 512 * 1024, 1023 * 1024, 1024 * 1024, 1536 * 1024].map(formatFootprint)).toEqual([
      "0 MB",
      "0 MB",
      "512 MB",
      "1023 MB",
      "1.0 GB",
      "1.5 GB",
    ]);
  });

  it("the checkbox counts the agents and sums their memory", () => {
    expect(stopLabel([agent("a", 300 * 1024), agent("b", 300 * 1024)])).toBe("Stop agents (2 running, ~600 MB)");
    expect(stopLabel([agent("a", 700 * 1024), agent("b", 800 * 1024)])).toBe("Stop agents (2 running, ~1.5 GB)");
  });

  it("each lane line is its title, the agent and its memory", () => {
    expect(agentLine(agent("a", 450 * 1024), "kyra")).toBe("kyra · claude · 450 MB");
  });
});
