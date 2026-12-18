// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Checkout, SolRepo } from "../../platform/review";
import { repoColors } from "../../platform/theme";
import SolCode from "./SolCode.svelte";

const checkout = (root: string): Checkout => ({ root, name: null, branch: null, detached: null, activityMs: 0 });
const code = (mainRoot: string, root: string, files: number | null): SolRepo => ({
  repo: { mainRoot, current: checkout(mainRoot), checkouts: [] }, checkout: checkout(root), files, added: files && 12, removed: files && 3,
});
let app: Record<string, unknown>;
afterEach(() => {
  setLanguage("en");
  unmount(app);
});

test("each repo with code of the SOL is a card in its color, the one reviewed is marked, and a click picks it", () => {
  const picked: string[] = [];
  const sol = { sol: "SOL-1234", code: [code("/x/api", "/x/api-wt/sol-1234", 1), code("/x/web", "/x/web-wt/sol-1234", 4), code("/x/jobs", "/x/jobs", null)] };
  app = mount(SolCode, { target: document.body, props: { sol, reviewing: "/x/web-wt/sol-1234", onPick: (c: SolRepo) => picked.push(c.checkout.root) } });
  flushSync();
  expect(document.querySelector("h2")?.textContent).toBe("Code of SOL-1234");
  const cards = [...document.querySelectorAll<HTMLButtonElement>("button.card")];
  expect(cards.map((c) => c.textContent!.replace(/\s+/g, " ").trim())).toEqual(["api 1 file · +12 −3", "web 4 files · +12 −3", "jobs Changes unknown"]);
  expect(cards.map((c) => c.getAttribute("aria-pressed"))).toEqual(["false", "true", "false"]);
  expect(cards.map((c) => c.style.getPropertyValue("--repo"))).toEqual([repoColors[0], repoColors[1], repoColors[2]]);
  cards[0].click();
  expect(picked).toEqual(["/x/api-wt/sol-1234"]);
});

test("the cards are in Spanish when the language is", () => {
  setLanguage("es");
  const sol = { sol: "SOL-1", code: [code("/x/api", "/x/api", 1), code("/x/web", "/x/web", 4), code("/x/jobs", "/x/jobs", null)] };
  app = mount(SolCode, { target: document.body, props: { sol, reviewing: null, onPick() {} } });
  flushSync();
  expect(document.querySelector("h2")?.textContent).toBe("Código de SOL-1");
  const cards = [...document.querySelectorAll("button.card")].map((c) => c.textContent!.replace(/\s+/g, " ").trim());
  expect(cards).toEqual(["api 1 archivo · +12 −3", "web 4 archivos · +12 −3", "jobs Cambios desconocidos"]);
});
