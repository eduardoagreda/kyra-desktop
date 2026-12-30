import { expect, test } from "vitest";
import type { SolRepo } from "../../platform/review";
import { laneShow } from "./shows";

const checkout = (root: string) => ({ root, name: null, branch: null, detached: null, activityMs: 0 });
const solRepo = (mainRoot: string, root: string): SolRepo => ({
  repo: { mainRoot, current: checkout(mainRoot), checkouts: [checkout(mainRoot)] },
  checkout: checkout(root), files: 1, added: 1, removed: 0,
});
const changed = { files: [{ path: "a.ts" }] };
const review = (patch = {}) => ({ open: true, root: "/x/api", changes: changed, doc: null, ...patch });

test("a lane shows only its terminal while its review is hidden or it has none", () => {
  expect(laneShow(undefined, "api", null)).toEqual({ code: null, doc: false });
  expect(laneShow(review({ open: false, doc: {} }), "api", null)).toEqual({ code: null, doc: false });
});

test("a lane shows its code when the review has changes, and its document when one is open", () => {
  expect(laneShow(review(), "api", null)).toEqual({ code: { name: "api", color: null }, doc: false });
  expect(laneShow(review({ changes: { files: [] }, doc: {} }), "api", null)).toEqual({ code: null, doc: true });
  expect(laneShow(review({ root: null, changes: null, doc: {} }), null, null)).toEqual({ code: null, doc: true });
});

test("the code of a SOL in several repos is named and colored by its repo, as in the header of the code", () => {
  const sol = { sol: "SOL-1234", code: [solRepo("/x/api", "/x/api-1234"), solRepo("/x/web", "/x/web-1234")] };
  expect(laneShow(review({ root: "/x/web-1234" }), "api", sol).code).toEqual({ name: "web", color: "#f27ec8" });
  const alone = { sol: "SOL-1234", code: [solRepo("/x/web", "/x/web-1234")] };
  expect(laneShow(review({ root: "/x/web-1234" }), "api", alone).code).toEqual({ name: "web", color: null });
});

test("a document opened by its path counts as the document of the lane", () => {
  expect(laneShow(review({ root: null, changes: null, loose: {} }), null, null)).toEqual({ code: null, doc: true });
  expect(laneShow(review({ open: false, loose: {} }), "api", null)).toEqual({ code: null, doc: false });
});
