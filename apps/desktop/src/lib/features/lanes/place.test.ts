import { describe, expect, it } from "vitest";
import type { AgentStatus, GitPlace } from "../../platform/protocol";
import type { Lane } from "./lanes";
import { gitLine, laneHeading, laneName, laneLook, lanePath, laneStatus, laneFolderName, reviewablePlaces } from "./place";

const HOME = "/Users/x";

function lane(over: Partial<Lane> = {}): Lane {
  return {
    id: "a",
    command: ["/bin/zsh", "-l"],
    cwd: "/Users/x/Documents/kyra",
    createdAt: "2026-12-14T00:00:00Z",
    status: "running",
    exitCode: null,
    liveCwd: null,
    foreground: null,
    git: null,
    agent: null,
    title: null,
    ...over,
  };
}

const git = (over: Partial<GitPlace> = {}): GitPlace => ({ repo: "kyra", branch: "main", ...over });

describe("laneFolderName", () => {
  it("is the live folder's name, not the creation folder's", () => {
    expect(laneFolderName(lane({ liveCwd: "/Users/x/Documents/kyra/apps" }), HOME)).toBe("apps");
  });

  it("falls back to the creation folder while the live one is unknown", () => {
    expect(laneFolderName(lane(), HOME)).toBe("kyra");
  });

  it("is ~ for the home folder, even with a trailing slash", () => {
    expect(laneFolderName(lane({ liveCwd: "/Users/x/" }), HOME)).toBe("~");
    expect(laneFolderName(lane({ liveCwd: "/Users/x" }), "/Users/x/")).toBe("~");
  });

  it("is / for the root folder", () => {
    expect(laneFolderName(lane({ liveCwd: "/" }), HOME)).toBe("/");
  });

  it("ignores a trailing slash", () => {
    expect(laneFolderName(lane({ liveCwd: "/private/tmp/work/" }), HOME)).toBe("work");
  });

  it("is never the shell command", () => {
    const titles = [lane(), lane({ liveCwd: "/" }), lane({ liveCwd: HOME })].map((l) => laneFolderName(l, HOME));
    expect(titles.filter((t) => t.includes("zsh"))).toHaveLength(0);
  });
});

describe("lanePath", () => {
  it("is the full live path with home shortened to ~", () => {
    expect(lanePath(lane({ liveCwd: "/Users/x/Documents/kyra/apps" }), HOME)).toBe("~/Documents/kyra/apps");
  });

  it("does not shorten a sibling that only starts with the home path", () => {
    expect(lanePath(lane({ liveCwd: "/Users/xavier/code" }), HOME)).toBe("/Users/xavier/code");
  });

  it("is the creation folder while the live one is unknown, and ~ for home itself", () => {
    expect(lanePath(lane(), HOME)).toBe("~/Documents/kyra");
    expect(lanePath(lane({ liveCwd: HOME }), HOME)).toBe("~");
  });
});

describe("gitLine", () => {
  it("is the branch", () => {
    expect(gitLine(lane({ git: git() }))).toBe("main");
  });

  it("is detached and the short sha without a branch", () => {
    expect(gitLine(lane({ git: git({ branch: null, detached: "0123456" }) }))).toBe("detached 0123456");
  });

  it("prefixes the linked worktree's name", () => {
    expect(gitLine(lane({ git: git({ branch: "FEATURE-x", worktree: "t12" }) }))).toBe("t12 · FEATURE-x");
  });

  it("is nothing outside a repo", () => {
    expect(gitLine(lane())).toBeNull();
  });
});

describe("laneHeading", () => {
  it("names the repo when the folder is not the repo's own", () => {
    const l = lane({ liveCwd: "/Users/x/Documents/kyra/apps", git: git() });
    expect(laneHeading(l, HOME)).toBe("kyra / apps");
  });

  it("is just the folder at the repo's root or outside a repo", () => {
    expect(laneHeading(lane({ git: git() }), HOME)).toBe("kyra");
    expect(laneHeading(lane({ liveCwd: "/tmp" }), HOME)).toBe("tmp");
  });
});

describe("laneStatus", () => {
  it("adds the foreground program's plain name to a running lane", () => {
    expect(laneStatus(lane({ foreground: "claude" }))).toBe("running · claude");
  });

  it("is running alone while the shell is in front, and the exit code once exited", () => {
    expect(laneStatus(lane())).toBe("running");
    expect(laneStatus(lane({ status: "exited", exitCode: 2 }))).toBe("exited 2");
    expect(laneStatus(lane({ status: "exited", exitCode: null }))).toBe("exited ?");
  });
});

describe("what an agent says it is doing", () => {
  const said = (state: AgentStatus["state"], over: Partial<AgentStatus> = {}) =>
    lane({ foreground: "claude", agent: { state, change: 1, seen: false, ...over } });

  it.each([
    [said("working"), "working", "claude · working"],
    [said("done"), "done", "claude · done"],
    [said("done", { seen: true }), "seen", "claude · done"],
    [said("error"), "error", "claude · error"],
    [said("blocked", { need: "permission" }), "needs", "claude · needs permission"],
    [said("blocked", { need: "question" }), "needs", "claude · needs an answer"],
    [said("blocked", { need: "auth" }), "needs", "claude · needs you to sign in"],
    [said("blocked"), "needs", "claude · needs you"],
    [said("idle"), "running", "running · claude"],
    [lane({ foreground: "codex" }), "running", "running · codex"],
    [lane({ foreground: "vim" }), "terminal", "running · vim"],
    [lane(), "terminal", "running"],
    [{ ...said("working"), status: "exited", exitCode: 1 } as Lane, "exited", "exited 1"],
    [lane({ status: "lost" }), "lost", "lost"],
  ])("case %#: looks and reads as it should", (lane, look, text) => {
    expect([laneLook(lane), laneStatus(lane)]).toEqual([look, text]);
  });
});

describe("reviewablePlaces", () => {
  it("leaves out a lost lane: it has no live folder to review", () => {
    const lanes = [lane({ id: "a" }), lane({ id: "l", status: "lost" }), lane({ id: "x", status: "exited", liveCwd: "/tmp" })];
    expect(reviewablePlaces(lanes)).toEqual([
      { id: "a", folder: "/Users/x/Documents/kyra" },
      { id: "x", folder: "/tmp" },
    ]);
  });
});

describe("laneHeading with a title", () => {
  it("the_heading_is_the_title_when_there_is_one", () => {
    expect(laneHeading(lane({ title: "Report", git: git() }), HOME)).toBe("Report");
    // An empty name is no name.
    expect(laneHeading(lane({ title: "", git: git({ repo: "app" }) }), HOME)).toBe("app / kyra");
    // Without one it is still the folder, with the repo when they differ.
    expect(laneHeading(lane({ title: null, git: git({ repo: "app" }) }), HOME)).toBe("app / kyra");
  });
});

describe("laneName", () => {
  it("is the given title, else the folder's name", () => {
    expect(laneName(lane({ title: "Report" }), HOME)).toBe("Report");
    expect(laneName(lane({ title: "" }), HOME)).toBe("kyra");
    expect(laneName(lane(), HOME)).toBe("kyra");
  });
});
