import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { FakeWorker } from "./fakeworker";
import { IDLE_MS, LIMIT_MS, START_MS, tokenize, type Token } from "./highlight";
import type { Request } from "./tokenizer";

beforeEach(() => void vi.stubGlobal("Worker", FakeWorker));
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const textOf = (line: Token[]) => line.map((token) => token.text).join("");
const colorOf = (line: Token[], text: string) => line.find((token) => token.text.includes(text))?.color;

const samples: Record<string, string[]> = {
  "a.ts": ["/* one", "two */ const a: string = `x", "${a} y`;", "", "export default a;"],
  "a.rs": ["/// Doc.", "pub fn main() -> Option<u8> {", '    println!("{}", 1);', "}"],
  "a.py": ['"""doc', 'end"""', "def f(x: int) -> str:", "    return 'a'  # why"],
  "A.svelte": ['<script lang="ts">', "  let a = $state(1);", "</script>", "<p class:a>{a}</p>"],
  "package.json": ["{", '  "a": [1, true, null]', "}"],
  "ci.yml": ["on: push", "jobs:", "  - run: echo 1 # why"],
  "q.sql": ["-- why", "SELECT a FROM t WHERE b = 'c';"],
  "run.sh": ["#!/bin/bash", 'for f in *; do echo "$f"; done'],
  "main.go": ["package main", "", "func main() { x := `a", "b` }"],
  "README.md": ["# Title", "", "- **bold** `code`", "```ts", "const a = 1;", "```"],
};

test("typescript, rust, python, svelte, json, yaml, sql, bash, go and markdown are tokenized per line", async () => {
  for (const [path, lines] of Object.entries(samples)) {
    const tokens = (await tokenize(lines.join("\n"), path))!;
    expect(tokens, path).toHaveLength(lines.length);
    expect(new Set(tokens.flat().map((token) => token.color)).size, path).toBeGreaterThan(1);
  }
});

test("an unknown extension gives null", async () => {
  expect(await tokenize("a", "data.xyz")).toBeNull();
  expect(await tokenize("a", "some.ts/LICENSE")).toBeNull();
  expect(await tokenize("a", "src/constructor")).toBeNull();
  expect(await tokenize("a", "a.constructor")).toBeNull();
});

test("the extension is read whatever its case, and a name that is only an extension counts", async () => {
  expect(await tokenize("let a", "dir.x/A.TS")).not.toBeNull();
  expect(await tokenize("a: 1", ".yaml")).not.toBeNull();
});

test("tokens of a line add up to that line", async () => {
  const odd = ["\tlet a = 1;  ", "let b = 2;\r", "", "\r", "// ñ 日本 🐶", `let c = "${"x".repeat(5000)}";`, "let d"];
  for (const [path, lines] of [...Object.entries(samples), ["odd.ts", odd] as const]) {
    expect((await tokenize(lines.join("\n"), path))!.map(textOf), path).toEqual(lines);
  }
});

test("a comment or a string keeps its color over many lines", async () => {
  const inside = Array.from({ length: 500 }, (_, i) => `const n${i} = ${i};`);
  const lines = (await tokenize(["/*", ...inside, "*/", "const after = 1;"].join("\n"), "a.ts"))!;
  expect(new Set(lines.slice(0, 502).flat().map((token) => token.color)).size).toBe(1);
  expect(colorOf(lines[502], "const")).not.toBe(lines[0][0].color);
});

test("a canceled request ends at once and the worker drops it", async () => {
  const stop = new AbortController();
  const code = "const a = 1;\n".repeat(20_000);
  const result = tokenize(code, "a.ts", stop.signal);
  setTimeout(() => stop.abort(), 10);
  expect(await result).toBeNull();
  expect(FakeWorker.started.at(-1)!.requests.at(-1)).toMatchObject({ cancel: true });
  expect(await tokenize("let a", "a.ts")).toHaveLength(1);
});

test("a language is sent to the worker once", async () => {
  await tokenize("a = 1", "a.py");
  await tokenize("a = 2", "b.py");
  const sent = FakeWorker.started.at(-1)!.requests.slice(-2);
  expect(sent[1]).toMatchObject({ language: "python", grammar: null });
});

test("the worker goes away when nothing was colored for a while, and comes back", async () => {
  await tokenize("let a", "a.ts");
  vi.useFakeTimers();
  const stop = new AbortController();
  void tokenize("let a", "a.ts", stop.signal);
  await vi.advanceTimersByTimeAsync(10);
  stop.abort();
  const worker = FakeWorker.started.at(-1)!;
  await vi.advanceTimersByTimeAsync(IDLE_MS - 100);
  expect(worker.terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(200);
  expect(worker.terminated).toBe(true);
  vi.useRealTimers();
  expect(await tokenize("let b", "a.ts")).toHaveLength(1);
  expect(FakeWorker.started.at(-1)).not.toBe(worker);
});

test("a worker that fails rejects what was asked, and the next file starts another", async () => {
  await tokenize("let a", "a.ts");
  const worker = FakeWorker.started.at(-1)!;
  worker.postMessage = () => worker.onerror!({ message: "gone" });
  await expect(tokenize("let a", "a.ts")).rejects.toThrow("gone");
  expect(worker.terminated).toBe(true);
  expect(await tokenize("let a", "a.ts")).toHaveLength(1);
});

/** A worker that never gets to the end of anything. */
class StuckWorker extends FakeWorker {
  postMessage(request: Request) {
    this.requests.push(request);
  }
}
const newest = () => FakeWorker.started.at(-1)!;

test("a file that takes too long stays plain and is not tried again; the next one gets another worker", async () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  await tokenize("let a", "a.ts");
  const worker = newest();
  worker.postMessage = StuckWorker.prototype.postMessage;
  vi.useFakeTimers();
  const result = tokenize("let secret", "a.ts");
  await vi.advanceTimersByTimeAsync(LIMIT_MS - 100);
  expect(worker.terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(200);
  expect(worker.terminated).toBe(true);
  expect(await result).toBeNull();
  expect(logged.mock.calls.flat().join(" ")).toContain("a.ts");
  expect(logged.mock.calls.flat().join(" ")).not.toContain("secret");
  vi.useRealTimers();

  const started = FakeWorker.started.length;
  expect(await tokenize("let secret", "b.ts")).toBeNull();
  expect(FakeWorker.started).toHaveLength(started);
  expect(await tokenize("let secret = 1", "a.ts")).toHaveLength(1);
  expect(newest()).not.toBe(worker);
});

test("a file that waited behind a stuck one is colored, though the stuck one was no longer wanted", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  await tokenize("let a", "a.ts");
  const worker = newest();
  worker.postMessage = StuckWorker.prototype.postMessage;
  vi.useFakeTimers();
  const stop = new AbortController();
  const stuck = tokenize("let stuck", "a.ts", stop.signal);
  await vi.advanceTimersByTimeAsync(10);
  stop.abort();
  expect(await stuck).toBeNull();
  const next = tokenize("let next", "a.ts");
  await vi.advanceTimersByTimeAsync(LIMIT_MS + 100);
  expect(worker.terminated).toBe(true);
  expect(await next).toHaveLength(1);
  vi.useRealTimers();
  expect(await tokenize("let next", "a.ts")).toHaveLength(1);
  expect(await tokenize("let stuck", "a.ts")).toBeNull();
});

test("what waits with the content that got stuck is not tried either", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  await tokenize("let a", "a.ts");
  newest().postMessage = StuckWorker.prototype.postMessage;
  const started = FakeWorker.started.length;
  vi.useFakeTimers();
  const twice = Promise.all([tokenize("let again", "a.ts"), tokenize("let again", "a.ts")]);
  await vi.advanceTimersByTimeAsync(LIMIT_MS + 100);
  expect(FakeWorker.started).toHaveLength(started);
  expect(await twice).toEqual([null, null]);
});

test("a worker that is starting gets more time", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  await tokenize("let a", "a.ts");
  newest().onerror!({ message: "gone" });
  vi.stubGlobal("Worker", StuckWorker);
  vi.useFakeTimers();
  const result = tokenize("let slow", "a.ts");
  await vi.advanceTimersByTimeAsync(START_MS + LIMIT_MS - 100);
  expect(newest().terminated).toBe(false);
  await vi.advanceTimersByTimeAsync(200);
  expect(newest().terminated).toBe(true);
  expect(await result).toBeNull();
});
