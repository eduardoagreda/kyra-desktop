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
const render = (text: string) => draw(renderBlocks(text));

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

test("every cell of a table says which column it is of, as text", () => {
  const root = render("| ID | **Next** `step` | <b>\"x\"</b> | |\n|---|--:|---|---|\n| T1 | go | a | b |\n| T2 | | c | d |\n\n| Other |\n|---|\n| z |\n");
  const labels = [...root.querySelectorAll("td")].map((cell) => cell.getAttribute("data-label"));
  const row = ["ID", "Next step", '<b>"x"</b>', ""];
  expect(labels).toEqual([...row, ...row, "Other"]);
  expect([...root.querySelectorAll("td > .value")].map((value) => value.textContent)).toEqual(["T1", "go", "a", "b", "T2", "", "c", "d", "z"]);
});

test("a mermaid fence is a block with its source", () => {
  const blocks = renderBlocks("text\n\n```mermaid\ngraph TD\n  A-->B\n```\n\n```js\nx\n```\n");
  expect(blocks.map((block) => block.mermaid)).toEqual([null, "graph TD\n  A-->B", null]);
  // Without the diagram, the source is what is drawn.
  expect(draw([blocks[1]]).querySelector("pre code")?.textContent).toContain("A-->B");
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
  const before = renderBlocks("one\n\ntwo\n\nthree");
  expect(samePlace(before, renderBlocks("new\n\none\n\ntwo\n\nthree"), 1)).toBe(2);
  const task = "one\n\n- [x] done\n\nend";
  expect(samePlace(renderBlocks(task), renderBlocks(`new\n\n${task}`), 1)).toBe(2);
  // Twice in the new text: the nearest one.
  expect(samePlace(before, renderBlocks("two\n\none\n\nx\n\ntwo"), 2 - 1)).toBe(0);
  // Gone: the same number, or the last one.
  expect(samePlace(before, renderBlocks("a\n\nb"), 1)).toBe(1);
  expect(samePlace(before, renderBlocks("a"), 2)).toBe(0);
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

test("in a document opened by its path, a link to any other document gives its full path", () => {
  const at = (href: string) => linkTarget(href, "/p/docs/a.md", null);
  expect(at("b.md#top")).toEqual({ kind: "doc", path: "/p/docs/b.md" });
  expect(at("../my%20plan.MD")).toEqual({ kind: "doc", path: "/p/my plan.MD" });
  expect(at("/other/my%20b.md#top")).toEqual({ kind: "doc", path: "/other/my b.md" });
  expect(render("[b](/other/b.md#top)").querySelector("a")!.dataset.href).toBe("/other/b.md#top");
  expect(linkTarget("/other/b.md", "docs/a.md", ["other/b.md"])).toEqual({ kind: "none" });
  expect(at("https://example.com/a.md")).toEqual({ kind: "web", url: "https://example.com/a.md" });
  for (const href of ["/other/b.txt", "//host/b.md", "b.txt", "#top", "../../../a.md", "file:///p/b.md"]) expect(at(href)).toEqual({ kind: "none" });
});
