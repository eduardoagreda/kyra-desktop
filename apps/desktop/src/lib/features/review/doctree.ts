// The documents of a lane as a tree of their folders, so that the author finds them however the repo keeps them. Pure.

export type DocNode =
  /** `key`: the folder's whole path. `name`: what is shown, which takes in the folders it is the only content of. */
  | { kind: "folder"; key: string; name: string; count: number; children: DocNode[] }
  | { kind: "doc"; path: string; name: string };

type Folder = { folders: Map<string, Folder>; docs: { path: string; name: string }[] };

const byName = (a: string, b: string) => {
  const hidden = Number(a.startsWith(".")) - Number(b.startsWith("."));
  return hidden || a.localeCompare(b, undefined, { sensitivity: "base", numeric: true }) || a.localeCompare(b);
};

function nodes(folder: Folder, prefix: string): DocNode[] {
  const folders = [...folder.folders.entries()].sort(([a], [b]) => byName(a, b));
  const docs = [...folder.docs].sort((a, b) => byName(a.name, b.name));
  return [
    ...folders.map(([name, inner]): DocNode => {
      let [key, shown, content] = [`${prefix}${name}`, name, inner];
      // Nothing to pick in it but one folder: both are one line.
      while (content.docs.length === 0 && content.folders.size === 1) {
        const [[next, deeper]] = content.folders;
        [key, shown, content] = [`${key}/${next}`, `${shown}/${next}`, deeper];
      }
      const children = nodes(content, `${key}/`);
      const count = children.reduce((sum, child) => sum + (child.kind === "doc" ? 1 : child.count), 0);
      return { kind: "folder", key, name: shown, count, children };
    }),
    ...docs.map(({ path, name }): DocNode => ({ kind: "doc", path, name })),
  ];
}

export function buildTree(paths: string[]): DocNode[] {
  const root: Folder = { folders: new Map(), docs: [] };
  for (const path of paths) {
    const parts = path.split("/");
    const name = parts.pop()!;
    let folder = root;
    for (const part of parts) {
      if (!folder.folders.has(part)) folder.folders.set(part, { folders: new Map(), docs: [] });
      folder = folder.folders.get(part)!;
    }
    folder.docs.push({ path, name });
  }
  return nodes(root, "");
}

/** The folders that hold `path`, from the outermost: the ones to open to show it. */
export function foldersOf(tree: DocNode[], path: string): string[] {
  for (const node of tree) {
    if (node.kind !== "folder" || !path.startsWith(`${node.key}/`)) continue;
    return [node.key, ...foldersOf(node.children, path)];
  }
  return [];
}
