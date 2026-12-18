// A document as blocks of HTML, and where its links go. Documents are written by agents, so nothing in them is trusted:
// embedded HTML comes out as text, a link carries its address only when a click can route it, and an image carries no
// `src` at all (the pane loads the ones stored beside the document, and the rest are their alt text). Pure; no Tauri.

import MarkdownIt from "markdown-it";
import type { Token } from "markdown-it";
import { t } from "../../i18n/language.svelte";

export type Block = {
  /** One top-level block: a paragraph, a heading, a list, a table, a fence... */
  html: string;
  /** Its source, and which one it is among the blocks with the same source: the same block in another version. */
  key: string;
  /** Something in it is not in the text it is compared with. The HTML marks which item or row with `class="changed"`. */
  changed: boolean;
  /** Source of a mermaid fence. */
  mermaid: string | null;
};

export type Link = { kind: "web"; url: string } | { kind: "doc"; path: string } | { kind: "none" };

const md = new MarkdownIt({ html: false, linkify: true });
// `plan.md` is a file name, not the domain of Moldova.
md.linkify.set({ fuzzyLink: false, fuzzyEmail: false, fuzzyIP: false });

const SCHEME = /^[a-z][a-z0-9+.-]*:/i;
const WEB = /^https?:\/\//i;

/** A path in the same checkout as the document, as written: no scheme, and not from the root of a host or the disk. */
const isRelative = (href: string) => href !== "" && !SCHEME.test(href) && !href.startsWith("/") && !href.includes("\\");

md.renderer.rules.link_open = (tokens, idx, options, _env, self) => {
  const token = tokens[idx];
  const href = String(token.attrGet("href") ?? "");
  // The address is kept for the click to route; `#` is what a click would follow if nobody did.
  const attrs: [string, string][] = WEB.test(href) || isRelative(href) ? [["href", "#"], ["data-href", href]] : [];
  token.attrs = attrs;
  return self.renderToken(tokens, idx, options);
};

md.renderer.rules.image = (tokens, idx, options, env, self) => {
  const token = tokens[idx];
  const src = String(token.attrGet("src") ?? "");
  const alt = md.utils.escapeHtml(self.renderInlineAsText(token.children ?? [], options, env));
  if (!isRelative(src)) return `<span class="alt">${alt}</span>`;
  return `<img alt="${alt}" data-src="${md.utils.escapeHtml(src)}">`;
};

// `- [x] done` is a checked box that cannot be changed here: the document is read, not edited.
md.core.ruler.after("inline", "task_lists", ({ tokens, Token }) => {
  for (let i = 2; i < tokens.length; i++) {
    const item = tokens[i - 2];
    const inline = tokens[i];
    if (inline.type !== "inline" || tokens[i - 1].type !== "paragraph_open" || item.type !== "list_item_open") continue;
    const first = inline.children?.[0];
    const marker = first?.type === "text" ? /^\[([ xX])\]\s+/.exec(first.content) : null;
    if (!first || !marker) continue;
    first.content = first.content.slice(marker[0].length);
    const box = new Token("html_inline", "", 0);
    box.content = `<input type="checkbox" disabled${marker[1] === " " ? "" : " checked"}>`;
    inline.children!.unshift(box);
    item.attrJoin("class", "task");
  }
});

// The pane is too narrow for the columns of a table: each row is drawn as a card, and each cell says its column.
md.core.ruler.after("inline", "column_labels", ({ tokens, md, env }) => {
  let labels: string[] = [];
  let column = 0;
  tokens.forEach((token, i) => {
    if (token.type === "thead_open") labels = [];
    else if (token.type === "tr_open") column = 0;
    else if (token.type === "th_open") labels.push(md.renderer.renderInlineAsText(tokens[i + 1].children ?? [], md.options, env));
    else if (token.type === "td_open") token.attrSet("data-label", labels[column++] ?? "");
  });
});
md.renderer.rules.td_open = (tokens, idx, options, _env, self) => `${self.renderToken(tokens, idx, options)}<div class="value">`;
md.renderer.rules.td_close = (tokens, idx, options, _env, self) => `</div>${self.renderToken(tokens, idx, options)}`;

const eol = (text: string) => text.replace(/\r\n?/g, "\n");

type Group = { tokens: Token[]; lines: [number, number] | null };

/** The tokens of each top-level block. */
function groups(tokens: Token[]): Group[] {
  const found: Group[] = [];
  for (let i = 0; i < tokens.length; ) {
    let end = i;
    if (tokens[i].nesting === 1) {
      while (tokens[end].nesting !== -1 || tokens[end].level !== tokens[i].level) end++;
    }
    const group = tokens.slice(i, end + 1);
    found.push({ tokens: group, lines: group[0].map });
    i = end + 1;
  }
  return found;
}

/** What is compared: the tokens that open each item of a list or each row of a table, else the block itself. */
function units(group: Group): Token[] {
  const [head] = group.tokens;
  const inside = (type: string, depth: number) =>
    group.tokens.filter((token) => token.type === type && token.level === head.level + depth);
  if (head.type === "bullet_list_open" || head.type === "ordered_list_open") return inside("list_item_open", 1);
  if (head.type === "table_open") return inside("tr_open", 2);
  return [head];
}

const sourceOf = (token: Token, lines: string[]) => (token.map ? lines.slice(token.map[0], token.map[1]).join("\n").trimEnd() : "");

function counted(text: string): Map<string, number> {
  const lines = eol(text).split("\n");
  const seen = new Map<string, number>();
  for (const group of groups(md.parse(eol(text), {}))) {
    for (const unit of units(group)) {
      const source = sourceOf(unit, lines);
      seen.set(source, (seen.get(source) ?? 0) + 1);
    }
  }
  return seen;
}

/**
 * The blocks of `text`. A block, or each item or row of a list or table, is changed when its source is not among the
 * blocks of `before`, counting repetitions: a paragraph written twice where there was one is one change. With
 * `before == null` there is nothing to compare with, and nothing is changed.
 */
export function renderBlocks(text: string, before: string | null): Block[] {
  const source = eol(text);
  const lines = source.split("\n");
  const env = {};
  const left = before === null ? null : counted(before);
  const times = new Map<string, number>();
  return groups(md.parse(source, env)).map((group) => {
    let changed = false;
    for (const unit of units(group)) {
      const key = sourceOf(unit, lines);
      const available = left?.get(key) ?? 0;
      if (left === null) continue;
      if (available > 0) left.set(key, available - 1);
      else {
        unit.attrJoin("class", "changed");
        changed = true;
      }
    }
    const [head] = group.tokens;
    const own = sourceOf(head, lines);
    const nth = times.get(own) ?? 0;
    times.set(own, nth + 1);
    const info = head.type === "fence" ? head.info.trim().split(/\s+/)[0] : "";
    return {
      html: md.renderer.render(group.tokens, md.options, env),
      key: `${nth} ${own}`,
      changed,
      mermaid: info === "mermaid" ? head.content.replace(/\n$/, "") : null,
    };
  });
}

/** Where the block `index` of `before` is in `after`: the nearest one with the same content, else the same number. */
export function samePlace(before: Block[], after: Block[], index: number): number {
  // Its source, without which one it is: the HTML also says whether it changed.
  const content = (block: Block | undefined) => block?.key.slice(block.key.indexOf(" "));
  const wanted = content(before[index]);
  for (let away = 0; away < Math.max(before.length, after.length); away++) {
    for (const at of [index - away, index + away]) if (after[at] && content(after[at]) === wanted) return at;
  }
  return Math.max(0, Math.min(index, after.length - 1));
}

/** What is said while the text is there and some of its pictures are not; null when none is missing. */
export function pendingText(diagrams: number, images: number): string | null {
  const count = (n: number, name: "diagram" | "image") =>
    n === 0 ? [] : [t(n === 1 ? `docs.pending.${name}.one` : `docs.pending.${name}.many`, { n })];
  const parts = [...count(diagrams, "diagram"), ...count(images, "image")];
  return parts.length === 0 ? null : t("docs.pending", { parts: parts.join(t("docs.pending.and")) });
}

/** `path` joined to `base`, without `.` and `..`; null when it climbs out of the checkout. */
function joined(base: string, path: string): string | null {
  const parts: string[] = [];
  for (const part of `${base}/${path}`.split("/")) {
    if (part === "" || part === ".") continue;
    if (part !== "..") parts.push(part);
    else if (parts.pop() === undefined) return null;
  }
  return parts.join("/");
}

/**
 * What a click on a link does. `fromPath`: the document it is in. `docs`: the paths in the list. Only http and https
 * leave the app, and only a document that is in the list opens in place; anything else does nothing.
 */
export function linkTarget(href: string, fromPath: string, docs: string[]): Link {
  const none: Link = { kind: "none" };
  if (WEB.test(href)) return { kind: "web", url: href };
  if (!isRelative(href)) return none;
  const target = href.split(/[?#]/)[0];
  let path: string;
  try {
    path = decodeURIComponent(target);
  } catch {
    return none;
  }
  const resolved = target === "" || path.includes("\\") ? null : joined(fromPath.slice(0, fromPath.lastIndexOf("/") + 1), path);
  // The list holds composed Unicode; a link may not.
  const found = resolved === null ? undefined : docs.find((doc) => doc === resolved.normalize("NFC"));
  return found === undefined ? none : { kind: "doc", path: found };
}
