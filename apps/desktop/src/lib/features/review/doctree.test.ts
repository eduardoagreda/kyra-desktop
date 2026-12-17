import { expect, test } from "vitest";
import { buildTree, foldersOf, type DocNode } from "./doctree";

/** The tree as lines: a folder with its count, a document by name, each level two spaces in. */
function lines(nodes: DocNode[], depth = 0): string[] {
  return nodes.flatMap((node) =>
    node.kind === "doc"
      ? [`${"  ".repeat(depth)}${node.name}`]
      : [`${"  ".repeat(depth)}${node.name}/ ${node.count}`, ...lines(node.children, depth + 1)],
  );
}

test("folders come first, in the order of their names whatever the case, and hidden ones last", () => {
  const tree = buildTree(["README.md", "SOL/SOL-1234/scope.md", "odd/tasks/sol-1234.md", "docs/guide.md", ".claude/rules/a.md", "CLAUDE.md"]);
  expect(lines(tree)).toEqual([
    "docs/ 1",
    "  guide.md",
    "odd/tasks/ 1",
    "  sol-1234.md",
    "SOL/SOL-1234/ 1",
    "  scope.md",
    ".claude/rules/ 1",
    "  a.md",
    "CLAUDE.md",
    "README.md",
  ]);
});

test("a folder that holds only another folder is shown as one, and counts every document under it", () => {
  const tree = buildTree(["SOL/SOL-1/a.md", "SOL/SOL-2/b.md", "SOL/SOL-2/c.md", "odd/tasks/x/y.md"]);
  expect(lines(tree)).toEqual(["odd/tasks/x/ 1", "  y.md", "SOL/ 3", "  SOL-1/ 1", "    a.md", "  SOL-2/ 2", "    b.md", "    c.md"]);
});

test("the folders around a document are the ones to open for it", () => {
  const tree = buildTree(["SOL/SOL-1/a.md", "SOL/SOL-2/b.md", "odd/tasks/x.md", "top.md"]);
  expect(foldersOf(tree, "SOL/SOL-2/b.md")).toEqual(["SOL", "SOL/SOL-2"]);
  expect(foldersOf(tree, "odd/tasks/x.md")).toEqual(["odd/tasks"]);
  expect(foldersOf(tree, "top.md")).toEqual([]);
  expect(foldersOf(tree, "missing.md")).toEqual([]);
});
