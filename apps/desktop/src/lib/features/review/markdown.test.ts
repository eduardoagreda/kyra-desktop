// @vitest-environment happy-dom
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { linkTarget, pendingText, renderBlocks, type Block, samePlace } from "./markdown";

/** The blocks as the pane draws them: one element each. */
function draw(blocks: Block[]): HTMLElement {
  const root = document.createElement("div");
  root.innerHTML = blocks.map((block) => `<div class="block">${block.html}</div>`).join("");
  return root;
}
const render = (text: string, before: string | null = null) => draw(renderBlocks(text, before));
const changedText = (root: HTMLElement) => [...root.querySelectorAll(".changed")].map((el) => el.textContent?.replace(/\s+/g, " ").trim());

test("html and scripts come out as text", () => {
  const root = render("<img src=x onerror=alert(1)><script>alert(1)</script>\n\n<!-- a comment -->\n\n<div onclick=x>hi</div>");
  expect(root.querySelector("img, script, .block > div, [onerror], [onclick]")).toBeNull();
  expect(root.textContent).toContain("<script>alert(1)</script>");
  expect(root.textContent).toContain("<!-- a comment -->");
});

test("a javascript: link has no target", () => {
  const root = render(
    "[a](javascript:alert(1)) [b](data:text/html,hi) [c](file:///etc/passwd) [d](ftp://host/f) [e](vbscript:x) [f](//host/x) [g](JaVaScRiPt:x)",
  );
  expect(root.querySelectorAll("[href], [data-href], [src]")).toHaveLength(0);
  expect(root.textContent).toContain("a");
});

test("a link a click can route carries its address and nothing a click could follow by itself", () => {
  const root = render("[web](https://example.com/x?y=1) [doc](other.md#part) [rel](../a%20b.md) <https://auto.example>");
  const links = [...root.querySelectorAll("a")];
  expect(links.map((a) => a.dataset.href)).toEqual([
    "https://example.com/x?y=1",
    "other.md#part",
    "../a%20b.md",
    "https://auto.example",
  ]);
  for (const a of links) expect([a.getAttribute("href"), a.hasAttribute("target")]).toEqual(["#", false]);
});

test("a file name is not made a link", () => {
  const root = render("see plan.md and design.md, or www.example.com, or https://example.com/x");
  expect([...root.querySelectorAll("a")].map((a) => a.dataset.href)).toEqual(["https://example.com/x"]);
});

test("a remote image becomes its alt text", () => {
  const root = render(
    "![one](http://evil.example/x.png) ![two](https://evil.example/y.png) ![three](//evil.example/z.png) " +
      "![four](data:image/png;base64,AAAA) ![five](file:///etc/passwd) ![six](/abs.png) ![](https://x/e.png)",
  );
  expect(root.querySelectorAll("img, [src], [srcset], [data-src]")).toHaveLength(0);
  for (const alt of ["one", "two", "three", "four", "five", "six"]) expect(root.textContent).toContain(alt);
});

test("an image stored beside the document is shown", () => {
  const root = render('![the shot](shots/a.png "title") ![two](../up.png?v=1)');
  const images = [...root.querySelectorAll("img")];
  expect(images.map((img) => [img.dataset.src, img.alt, img.hasAttribute("src")])).toEqual([
    ["shots/a.png", "the shot", false],
    ["../up.png?v=1", "two", false],
  ]);
});

test("tables, task lists, fences and headings render", () => {
  const diagram = "+--+\n|  |\n+--+";
  const root = render(
    `# Title\n\n## Sub\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n- [ ] todo\n- plain\n\n1. one\n2. two\n\n> quoted\n\n\`\`\`js\nlet x = 1;\n\`\`\`\n\n\`\`\`\n${diagram}\n\`\`\`\n`,
  );
  expect(root.querySelector("h1")?.textContent).toBe("Title");
  expect(root.querySelector("h2")?.textContent).toBe("Sub");
  expect([...root.querySelectorAll("table th")].map((c) => c.textContent)).toEqual(["a", "b"]);
  expect([...root.querySelectorAll("table td")].map((c) => c.textContent)).toEqual(["1", "2"]);
  const boxes = [...root.querySelectorAll<HTMLInputElement>("li input[type=checkbox]")];
  expect(boxes.map((box) => [box.checked, box.disabled])).toEqual([
    [true, true],
    [false, true],
  ]);
  expect([...root.querySelectorAll("ul li")].map((li) => li.textContent?.trim())).toEqual(["done", "todo", "plain"]);
  expect(root.querySelectorAll("ol li")).toHaveLength(2);
  expect(root.querySelector("blockquote")?.textContent?.trim()).toBe("quoted");
  const fences = [...root.querySelectorAll("pre code")].map((code) => code.textContent);
  expect(fences).toEqual(["let x = 1;\n", `${diagram}\n`]);
});

test("only the edited list item is marked changed", () => {
  const before = "- one\n- two\n- three\n";
  const blocks = renderBlocks("- one\n- two edited\n- three\n", before);
  expect(blocks).toHaveLength(1);
  expect(blocks[0].changed).toBe(true);
  expect(changedText(draw(blocks))).toEqual(["two edited"]);
});

test("every cell of a table says which column it is of, as text", () => {
  const root = render("| ID | **Next** `step` | <b>\"x\"</b> | |\n|---|--:|---|---|\n| T1 | go | a | b |\n| T2 | | c | d |\n\n| Other |\n|---|\n| z |\n");
  const labels = [...root.querySelectorAll("td")].map((cell) => cell.getAttribute("data-label"));
  const row = ["ID", "Next step", '<b>"x"</b>', ""];
  expect(labels).toEqual([...row, ...row, "Other"]);
  expect([...root.querySelectorAll("td > .value")].map((value) => value.textContent)).toEqual(["T1", "go", "a", "b", "T2", "", "c", "d", "z"]);
});

test("only the edited table row is marked changed, and a new row is", () => {
  const before = "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n";
  const edited = draw(renderBlocks("| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 5 |\n", before));
  expect(changedText(edited)).toEqual(["3 5"]);
  const added = draw(renderBlocks(`${before}| 6 | 7 |\n`, before));
  expect(changedText(added)).toEqual(["6 7"]);
});

test("a changed paragraph, heading and fence are marked, and the rest is not", () => {
  const before = "# Title\n\nkept\n\nold\n\n```\ncode\n```\n";
  const blocks = renderBlocks("# Title\n\nkept\n\nnew\n\n```\ncode!\n```\n", before);
  expect(blocks.map((block) => block.changed)).toEqual([false, false, true, true]);
  expect(changedText(draw(blocks))).toEqual(["new", "code!"]);
});

test("a repeated paragraph added once marks one block", () => {
  const before = "same\n\nother\n";
  const blocks = renderBlocks("same\n\nother\n\nsame\n", before);
  expect(blocks.map((block) => block.changed)).toEqual([false, false, true]);
  // And the other way round: one of two copies taken away leaves nothing to mark.
  expect(renderBlocks("same\n\nother\n", "same\n\nsame\n\nother\n").some((block) => block.changed)).toBe(false);
});

test("nothing is marked when there is nothing to compare with, and everything when the document is all new", () => {
  expect(renderBlocks("a\n\n- b\n", null).some((block) => block.changed)).toBe(false);
  expect(renderBlocks("a\n\n- b\n", "").every((block) => block.changed)).toBe(true);
});

test("a line ending does not make a block look edited", () => {
  expect(renderBlocks("a\r\n\r\nb\r\n", "a\n\nb\n").some((block) => block.changed)).toBe(false);
});

test("a mermaid fence is a block with its source", () => {
  const blocks = renderBlocks("text\n\n```mermaid\ngraph TD\n  A-->B\n```\n\n```js\nx\n```\n", null);
  expect(blocks.map((block) => block.mermaid)).toEqual([null, "graph TD\n  A-->B", null]);
  // Without the diagram, the source is what is drawn.
  expect(draw([blocks[1]]).querySelector("pre code")?.textContent).toContain("A-->B");
});

test("a changed mermaid fence is a changed block", () => {
  const blocks = renderBlocks("```mermaid\ngraph TD\n  A-->C\n```\n", "```mermaid\ngraph TD\n  A-->B\n```\n");
  expect([blocks[0].changed, blocks[0].mermaid]).toEqual([true, "graph TD\n  A-->C"]);
});

const docs = ["odd/tasks/a.md", "odd/tasks/b c.md", "docs/specs/é.md", "README.md"];

test("a relative .md link resolves inside the list, others do nothing", () => {
  const from = "odd/tasks/a.md";
  const at = (href: string, path = from) => linkTarget(href, path, docs);
  expect(at("b%20c.md")).toEqual({ kind: "doc", path: "odd/tasks/b c.md" });
  expect(at("./a.md#top")).toEqual({ kind: "doc", path: "odd/tasks/a.md" });
  expect(at("../../README.md?x=1")).toEqual({ kind: "doc", path: "README.md" });
  expect(at("../../docs/specs/é.md")).toEqual({ kind: "doc", path: "docs/specs/é.md" });
  expect(at("missing.md")).toEqual({ kind: "none" });
  expect(at("../../../README.md")).toEqual({ kind: "none" });
  expect(at("/README.md")).toEqual({ kind: "none" });
  expect(at("#section")).toEqual({ kind: "none" });
  expect(at("")).toEqual({ kind: "none" });
  expect(at("image.png")).toEqual({ kind: "none" });
  expect(at("%zz.md")).toEqual({ kind: "none" });
  expect(at("README.md", "x.md")).toEqual({ kind: "doc", path: "README.md" });
});

test("only http and https open in the browser", () => {
  const at = (href: string) => linkTarget(href, "a.md", docs);
  expect(at("https://example.com/x")).toEqual({ kind: "web", url: "https://example.com/x" });
  expect(at("HTTP://example.com")).toEqual({ kind: "web", url: "HTTP://example.com" });
  for (const href of ["javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", "mailto:a@b.c", "ftp://h/f", "//host/x", "tel:1"]) {
    expect(at(href)).toEqual({ kind: "none" });
  }
});

test("the block being read is found again after others came above it", () => {
  const before = renderBlocks("one\n\ntwo\n\nthree", null);
  // Now marked as changed, which is not another text.
  expect(samePlace(before, renderBlocks("new\n\none\n\ntwo\n\nthree", "one"), 1)).toBe(2);
  const task = "one\n\n- [x] done\n\nend";
  expect(samePlace(renderBlocks(task, null), renderBlocks(`new\n\n${task}`, "one"), 1)).toBe(2);
  // Twice in the new text: the nearest one.
  expect(samePlace(before, renderBlocks("two\n\none\n\nx\n\ntwo", null), 2 - 1)).toBe(0);
  // Gone: the same number, or the last one.
  expect(samePlace(before, renderBlocks("a\n\nb", null), 1)).toBe(1);
  expect(samePlace(before, renderBlocks("a", null), 2)).toBe(0);
});

test("what is still to be drawn is counted in words", () => {
  expect(pendingText(0, 0)).toBeNull();
  expect(pendingText(1, 0)).toBe("Drawing 1 diagram…");
  expect(pendingText(0, 2)).toBe("Drawing 2 images…");
  expect(pendingText(3, 1)).toBe("Drawing 3 diagrams and 1 image…");
});

test("what is still to be drawn is counted in Spanish when the language is Spanish", () => {
  setLanguage("es");
  expect(pendingText(3, 1)).toBe("Dibujando 3 diagramas y 1 imagen…");
  expect(pendingText(1, 0)).toBe("Dibujando 1 diagrama…");
});
afterEach(() => setLanguage("en"));
