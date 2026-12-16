// Syntax color for code. Shiki and each language load on first use.

import type { LanguageRegistration } from "shiki/core";
import type { Answer, Request } from "./tokenizer";

export type Token = { text: string; color: string };

type Language = { name: string; load: () => Promise<{ default: LanguageRegistration[] }> };

const language = (name: string, load: () => Promise<{ default: LanguageRegistration[] }>): Language => ({ name, load });
const typescript = language("typescript", () => import("shiki/langs/typescript.mjs"));
const javascript = language("javascript", () => import("shiki/langs/javascript.mjs"));
const python = language("python", () => import("shiki/langs/python.mjs"));
const yaml = language("yaml", () => import("shiki/langs/yaml.mjs"));
const bash = language("bash", () => import("shiki/langs/bash.mjs"));
const markdown = language("markdown", () => import("shiki/langs/markdown.mjs"));

const languages = new Map<string, Language>([
  ["ts", typescript],
  ["mts", typescript],
  ["cts", typescript],
  ["tsx", language("tsx", () => import("shiki/langs/tsx.mjs"))],
  ["js", javascript],
  ["mjs", javascript],
  ["cjs", javascript],
  ["jsx", javascript],
  ["rs", language("rust", () => import("shiki/langs/rust.mjs"))],
  ["py", python],
  ["pyi", python],
  ["svelte", language("svelte", () => import("shiki/langs/svelte.mjs"))],
  ["json", language("json", () => import("shiki/langs/json.mjs"))],
  ["yaml", yaml],
  ["yml", yaml],
  ["toml", language("toml", () => import("shiki/langs/toml.mjs"))],
  ["sql", language("sql", () => import("shiki/langs/sql.mjs"))],
  ["sh", bash],
  ["bash", bash],
  ["zsh", bash],
  ["go", language("go", () => import("shiki/langs/go.mjs"))],
  ["md", markdown],
  ["markdown", markdown],
  ["css", language("css", () => import("shiki/langs/css.mjs"))],
  ["html", language("html", () => import("shiki/langs/html.mjs"))],
]);

function languageOf(path: string): Language | undefined {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot < 0 ? undefined : languages.get(name.slice(dot + 1).toLowerCase());
}

type Pending = { resolve: (tokens: Token[][] | null) => void; reject: (error: Error) => void };

/** How long the worker stays with nothing to do: it takes memory, and a new one over a second to warm up. */
export const IDLE_MS = 60_000;

/** A worker and what it has been given. */
type Shiki = { worker: Worker; grammars: Set<string>; pending: Map<number, Pending> };

let shiki: Shiki | null = null;
let lastId = 0;
let idle: ReturnType<typeof setTimeout> | undefined;

function stop(mine: Shiki) {
  mine.worker.terminate();
  if (shiki === mine) shiki = null;
}

function start(): Shiki {
  const worker = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
  const mine: Shiki = { worker, grammars: new Set(), pending: new Map() };
  worker.onmessage = ({ data }: MessageEvent<Answer>) => {
    const request = mine.pending.get(data.id);
    settled(mine, data.id);
    if ("error" in data) request?.reject(new Error(data.error));
    else request?.resolve(data.tokens);
  };
  worker.onerror = (event) => {
    // The next file starts another one.
    stop(mine);
    for (const { reject } of mine.pending.values()) reject(new Error(event.message || "the worker did not start"));
  };
  return mine;
}

function settled(mine: Shiki, id: number) {
  mine.pending.delete(id);
  if (mine !== shiki || mine.pending.size > 0) return;
  clearTimeout(idle);
  idle = setTimeout(() => stop(mine), IDLE_MS);
}

/**
 * The tokens of each line of `code`, the ones of a line adding up to it; null when the language of `path` is not
 * known or `signal` aborts. The work is done in a worker, so it never holds back what is typed meanwhile.
 */
export async function tokenize(code: string, path: string, signal?: AbortSignal): Promise<Token[][] | null> {
  const language = languageOf(path);
  if (!language) return null;
  const grammar = (await language.load()).default;
  if (signal?.aborted) return null;

  clearTimeout(idle);
  const mine = (shiki ??= start());
  const id = ++lastId;
  return new Promise((resolve, reject) => {
    mine.pending.set(id, { resolve, reject });
    const send = (request: Request) => mine.worker.postMessage(request);
    send({ id, code, language: language.name, grammar: mine.grammars.has(language.name) ? null : grammar });
    mine.grammars.add(language.name);
    signal?.addEventListener("abort", () => {
      if (!mine.pending.has(id)) return;
      send({ id, cancel: true });
      settled(mine, id);
      resolve(null);
    });
  });
}
