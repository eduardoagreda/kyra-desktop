import { expect, test, vi } from "vitest";
import type { Checkout, Repo, Sol, SolRepo } from "../../platform/review";
import { createSolPath } from "./solpath";

const checkout = (root: string): Checkout => ({ root, name: root.slice(1), branch: null, detached: null, activityMs: 0 });
const repo = (mainRoot: string): Repo => ({ mainRoot, current: checkout(mainRoot), checkouts: [checkout(mainRoot)] });
const code = (mainRoot: string, root: string): SolRepo => ({ repo: repo(mainRoot), checkout: checkout(root), files: 1, added: 2, removed: 0 });
const sol1234: Sol = { sols: ["1234"], code: [code("/api", "/api-1234"), code("/web", "/web-1234")] };

function harness() {
  const asked: { roots: string[]; path: string | null; answer: (sol: Sol) => void }[] = [];
  const hooks = { go: vi.fn(), changed: vi.fn() };
  const path = createSolPath({ sol: (roots, path) => new Promise((answer) => asked.push({ roots, path, answer })) }, hooks);
  return { path, asked, hooks, answer: async (sol: Sol, index = asked.length - 1) => (asked[index].answer(sol), await Promise.resolve()) };
}

test("opening a document of a SOL goes to its code, the lane's repo first, and the document is still read where it was", async () => {
  const h = harness();
  const opened = h.path.opened("a", "/api", "/api", "odd/tasks/sol-1234-plan.md");
  expect(h.asked[0]).toMatchObject({ roots: ["/api", "/api"], path: "odd/tasks/sol-1234-plan.md" });
  await h.answer(sol1234);
  await opened;
  expect(h.hooks.go).toHaveBeenCalledWith("a", sol1234.code[0].repo, "/api-1234");
  expect(h.path.docRootOf("a", "/api-1234")).toBe("/api");
  expect(h.path.of("a")).toEqual({ sol: "SOL-1234", code: sol1234.code });
});

test("when the code is already that of the SOL nothing moves", async () => {
  const h = harness();
  const opened = h.path.opened("a", "/api", "/web-1234", "SOL/SOL-1234/scope.md");
  await h.answer(sol1234);
  await opened;
  expect(h.hooks.go).not.toHaveBeenCalled();
  expect(h.path.docRootOf("a", "/web-1234")).toBe("/web-1234");
  expect(h.path.of("a")?.sol).toBe("SOL-1234");
});

test("a document without a SOL, or a SOL with no code anywhere, only opens the document", async () => {
  const h = harness();
  void h.path.opened("a", "/api", "/api", "docs/guide.md");
  await h.answer({ sols: [], code: [] });
  void h.path.opened("a", "/api", "/api", "odd/sol-999.md");
  await h.answer({ sols: ["999"], code: [] });
  expect(h.hooks.go).not.toHaveBeenCalled();
  expect(h.path.of("a")).toBeNull();
  expect(h.path.docRootOf("a", "/api")).toBe("/api");
});

test("an answer about a document opened before another one is late, and says nothing", async () => {
  const h = harness();
  void h.path.opened("a", "/api", "/api", "odd/sol-1234.md");
  void h.path.opened("a", "/api", "/api", "docs/guide.md");
  await h.answer({ sols: [], code: [] }, 1);
  await h.answer(sol1234, 0);
  expect(h.hooks.go).not.toHaveBeenCalled();
  expect(h.path.of("a")).toBeNull();
});

test("a lane in a checkout of a SOL shows where its code is, and its documents follow its code", async () => {
  const h = harness();
  void h.path.look("a", "/api", "/api-1234");
  expect(h.asked[0]).toMatchObject({ roots: ["/api", "/api-1234"], path: null });
  await h.answer(sol1234);
  expect(h.path.of("a")?.sol).toBe("SOL-1234");
  expect(h.path.docRootOf("a", "/web-1234")).toBe("/web-1234");
  // Asked once for the same code; a document that was opened is not replaced by a look.
  void h.path.look("a", "/api", "/api-1234");
  expect(h.asked).toHaveLength(1);
  void h.path.opened("a", "/api", "/api", "odd/sol-1234.md");
  await h.answer(sol1234);
  void h.path.look("a", "/api", "/web-1234");
  expect(h.asked).toHaveLength(2);
});

test("following the terminal leaves the SOL: the documents follow the code again", async () => {
  const h = harness();
  void h.path.opened("a", "/api", "/api", "odd/sol-1234.md");
  await h.answer(sol1234);
  h.path.leave("a");
  expect(h.path.of("a")).toBeNull();
  expect(h.path.docRootOf("a", "/api")).toBe("/api");
  expect(h.hooks.changed).toHaveBeenCalled();
});

test("a look while a document of a SOL is still being asked about never cancels its jump", async () => {
  const h = harness();
  const opened = h.path.opened("a", "/api", "/api", "odd/sol-1234.md");
  const looked = h.path.look("a", "/api", "/api-other");
  expect(h.asked).toHaveLength(1);
  await h.answer(sol1234, 0);
  await Promise.all([opened, looked]);
  expect(h.hooks.go).toHaveBeenCalledWith("a", sol1234.code[0].repo, "/api-1234");
});
