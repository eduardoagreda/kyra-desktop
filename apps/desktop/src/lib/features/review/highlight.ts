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

/** How long the worker stays with nothing to do: it takes memory, and a new one over a second to warm up. */
export const IDLE_MS = 60_000;
/** How long one file may take. The slowest seen took a fraction of this; more is a grammar that got stuck. */
export const LIMIT_MS = 10_000;
/** What the first file of a worker may take besides: until then nothing is loaded or warm. */
export const START_MS = 20_000;

type Job = {
  path: string;
  code: string;
  language: string;
  grammar: LanguageRegistration[];
  resolve: (tokens: Token[][] | null) => void;
  reject: (error: Error) => void;
};

/** `grammars`: the languages the worker is known to have. */
let shiki: { worker: Worker; grammars: Set<string> } | null = null;
/** One job at a time is in the worker, so that when it gets stuck it is known on what. */
let working: { id: number; job: Job } | null = null;
let waiting: Job[] = [];
let lastId = 0;
/** Ends the worker: when a job takes too long, or when there have been none for a while. */
let timer: ReturnType<typeof setTimeout> | undefined;

/** The last files that got the worker stuck; each would take it again for the whole limit. */
const stuck: Pick<Job, "code" | "language">[] = [];
const MAX_STUCK = 10;
const isStuck = (code: string, language: string) =>
  stuck.some((file) => file.language === language && file.code === code);

function stop() {
  clearTimeout(timer);
  shiki?.worker.terminate();
  shiki = null;
}

function start() {
  const worker = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
  worker.onmessage = ({ data }: MessageEvent<Answer>) => {
    if (data.id !== working?.id) return;
    const { job } = working;
    if ("error" in data) {
      job.reject(new Error(data.error));
    } else {
      shiki?.grammars.add(job.language);
      job.resolve(data.tokens);
    }
    next();
  };
  worker.onerror = (event) => {
    if (worker === shiki?.worker) workerFailed(new Error(event.message || "the worker did not start"));
  };
  return { worker, grammars: new Set<string>() };
}

/** Ends what it was working on; the next job starts another one. */
function workerFailed(error: Error) {
  stop();
  working?.job.reject(error);
  next();
}

function tookTooLong() {
  const { job } = working!;
  console.error(`coloring ${job.path} took too long`);
  stuck.push({ code: job.code, language: job.language });
  if (stuck.length > MAX_STUCK) stuck.shift();
  stop();
  job.resolve(null);
  next();
}

/** The worker is done with a job: gives it the next one. */
function next() {
  clearTimeout(timer);
  while (waiting.length > 0 && isStuck(waiting[0].code, waiting[0].language)) waiting.shift()!.resolve(null);
  const job = waiting.shift();
  working = job ? { id: ++lastId, job } : null;
  if (!working || !job) {
    if (shiki) timer = setTimeout(stop, IDLE_MS);
    return;
  }
  timer = setTimeout(tookTooLong, shiki ? LIMIT_MS : START_MS + LIMIT_MS);
  try {
    const { worker, grammars } = (shiki ??= start());
    const { code, language } = job;
    const grammar = grammars.has(language) ? null : job.grammar;
    worker.postMessage({ id: working.id, code, language, grammar } satisfies Request);
  } catch (error) {
    workerFailed(error as Error);
  }
}

/**
 * The tokens of each line of `code`, the ones of a line adding up to it; null when the language of `path` is not
 * known, `signal` aborts or it takes too long. The work is done in a worker, so it never holds back what is typed
 * meanwhile.
 */
export async function tokenize(code: string, path: string, signal?: AbortSignal): Promise<Token[][] | null> {
  const language = languageOf(path);
  if (!language) return null;
  const grammar = (await language.load()).default;
  if (signal?.aborted) return null;

  return new Promise((resolve, reject) => {
    const job: Job = { path, code, language: language.name, grammar, resolve, reject };
    signal?.addEventListener("abort", () => {
      resolve(null);
      waiting = waiting.filter((other) => other !== job);
      // It stays at work until the worker says that it let go of it.
      if (working?.job === job) shiki?.worker.postMessage({ id: working.id, cancel: true } satisfies Request);
    });
    waiting.push(job);
    if (!working) next();
  });
}
