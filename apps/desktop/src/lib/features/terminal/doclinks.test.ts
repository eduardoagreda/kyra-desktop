import { Terminal } from "@xterm/headless";
import type { ILink } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";
import { candidates, docLinkProvider } from "./doclinks";
import { useShellWidths, WIDTH_OPTIONS } from "./widths";

const paths = (text: string) => candidates(text).map((c) => c.path);

describe("the paths of documents in a text", () => {
  it("are taken without the punctuation around them, nor the line they name", () => {
    expect(paths("see docs/updates.md:12, (a/b.md) and `c.md`.")).toEqual(["docs/updates.md", "a/b.md", "c.md"]);
    expect(paths("docs/a.md. docs/b.md:3:7 docs/c.md:4:text docs/d.md#L9 **e.md** f.md…")).toEqual([
      "docs/a.md", "docs/b.md", "docs/c.md", "docs/d.md", "e.md", "f.md",
    ]);
    expect(paths("“g.md” «h.md» │i.md│ j.md,k.md --plan=l.md")).toEqual(["g.md", "h.md", "i.md", "j.md", "k.md", "l.md"]);
  });

  it("may start at home, at the root or above, and end in either case", () => {
    expect(paths("~/x/y.md /tmp/z.MD ../w.md .claude/v.md _u.md")).toEqual(["~/x/y.md", "/tmp/z.MD", "../w.md", ".claude/v.md", "_u.md"]);
  });

  it("are found inside what agents print", () => {
    expect(paths("⏺ Update(docs/a.md) [the plan](docs/b.md) @docs/c.md src/(app)/d.md")).toEqual([
      "docs/a.md", "docs/b.md", "docs/c.md", "src/(app)/d.md",
    ]);
  });

  it("are not a web address, nor another kind of file", () => {
    expect(paths("https://github.com/x/README.md a.mdx b.md5 c.md.bak d.md/e .md")).toEqual([]);
  });

  it("say where they are", () => {
    const text = "see (docs/a.md:3)";
    const [{ start, end }] = candidates(text);
    expect(text.slice(start, end)).toBe("docs/a.md");
  });
});

describe("the link of a document in the terminal", () => {
  const terms: Terminal[] = [];
  afterEach(() => terms.splice(0).forEach((term) => term.dispose()));

  async function shown(text: string, cols = 40) {
    const term = new Terminal({ cols, rows: 6, ...WIDTH_OPTIONS });
    terms.push(term);
    useShellWidths(term as never);
    await new Promise<void>((done) => term.write(text, done));
    const find = vi.fn(async (written: string[]): Promise<(string | null)[]> => written.map((path) => (path.includes("gone") ? null : `/r/${path}`)));
    const open = vi.fn();
    const provider = docLinkProvider(term as never, find, open);
    const links = (row: number) => new Promise<ILink[] | undefined>((done) => provider.provideLinks(row, done));
    return { find, open, links };
  }

  it("covers the path alone", async () => {
    const h = await shown("see docs/a.md:12, ok");
    const [link] = (await h.links(1))!;
    expect(link.range).toEqual({ start: { x: 5, y: 1 }, end: { x: 13, y: 1 } });
    expect(link.text).toBe("docs/a.md");
  });

  it("covers both rows of a path the terminal wrapped, from either", async () => {
    const h = await shown("go docs/long.md now", 10);
    const range = { start: { x: 4, y: 1 }, end: { x: 5, y: 2 } };
    expect((await h.links(1))!.map((link) => link.range)).toEqual([range]);
    expect((await h.links(2))!.map((link) => link.range)).toEqual([range]);
    expect(h.find).toHaveBeenCalledWith(["docs/long.md"]);
  });

  it("is not moved by wide letters nor by accents before it", async () => {
    expect((await (await shown("日本 docs/a.md")).links(1))![0].range).toEqual({ start: { x: 6, y: 1 }, end: { x: 14, y: 1 } });
    expect((await (await shown("e\u0301 docs/a.md")).links(1))![0].range).toEqual({ start: { x: 3, y: 1 }, end: { x: 11, y: 1 } });
    // The wide letter that did not fit left the last cell of the row empty: it is still one path.
    expect((await (await shown("docs/本本.md", 6)).links(1))![0]).toMatchObject({ text: "docs/本本.md", range: { start: { x: 1, y: 1 }, end: { x: 1, y: 3 } } });
  });

  it("is only for a document that exists, asked for once for the whole line", async () => {
    const h = await shown("a.md gone.md b.md");
    expect((await h.links(1))!.map((link) => link.text)).toEqual(["a.md", "b.md"]);
    expect(h.find.mock.calls).toEqual([[["a.md", "gone.md", "b.md"]]]);
    expect(await h.links(2)).toBeUndefined();
    expect(h.find).toHaveBeenCalledTimes(1);
  });

  it("covers a path with spaces: absolute, at home, quoted or escaped", async () => {
    const whole = async (text: string, path: string, shownPath = path) => {
      const h = await shown(text, 80);
      h.find.mockImplementation(async (written) => written.map((each) => (each === path ? "/real.md" : null)));
      const links = (await h.links(1))!;
      expect(links.map((link) => link.text)).toEqual([path]);
      const start = text.indexOf(shownPath) + 1;
      expect(links[0].range).toEqual({ start: { x: start, y: 1 }, end: { x: start + shownPath.length - 1, y: 1 } });
    };
    await whole("see /Users/x/My Docs/a b.md:3 now", "/Users/x/My Docs/a b.md");
    await whole("see ~/My Docs/a.md", "~/My Docs/a.md");
    await whole('see "My Docs/a.md"', "My Docs/a.md");
    await whole("see My\\ Docs/a.md", "My Docs/a.md", "My\\ Docs/a.md");
  });

  it("covers a name with brackets", async () => {
    for (const path of ["docs/notes(1).md", "[slug].md", "(app)/page.md"]) {
      const h = await shown(`see ${path}`);
      h.find.mockImplementation(async (written) => written.map((each) => (each === path ? "/real.md" : null)));
      expect((await h.links(1))!.map((link) => link.text)).toEqual([path]);
    }
  });

  it("of the ways to read a path, is the longest that exists", async () => {
    const h = await shown("see /x/My Docs/a.md");
    h.find.mockImplementation(async (written) => written.map((each) => (each === "/x/My Docs/a.md" || each === "Docs/a.md" ? `/r/${each}` : null)));
    expect((await h.links(1))!.map((link) => link.text)).toEqual(["/x/My Docs/a.md"]);
  });

  it("covers a path with spaces the terminal wrapped, from its first row too", async () => {
    const h = await shown("/x/My Long Docs/a.md", 8);
    h.find.mockImplementation(async (written) => written.map((each) => (each === "/x/My Long Docs/a.md" ? "/real.md" : null)));
    expect((await h.links(1))![0].range).toEqual({ start: { x: 1, y: 1 }, end: { x: 4, y: 3 } });
  });

  it("is none when the disk could not be asked", async () => {
    const h = await shown("a.md");
    h.find.mockRejectedValueOnce(new Error("no"));
    expect(await h.links(1)).toBeUndefined();
  });

  it("opens the document found with Cmd or Ctrl held, and nothing with a click alone", async () => {
    const h = await shown("docs/a.md");
    const [link] = (await h.links(1))!;
    link.activate({ metaKey: false, ctrlKey: false } as MouseEvent, link.text);
    expect(h.open).not.toHaveBeenCalled();
    link.activate({ metaKey: true, ctrlKey: false } as MouseEvent, link.text);
    link.activate({ metaKey: false, ctrlKey: true } as MouseEvent, link.text);
    expect(h.open.mock.calls).toEqual([["/r/docs/a.md"], ["/r/docs/a.md"]]);
  });
});
