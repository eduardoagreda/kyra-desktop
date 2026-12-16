// Shiki at work, inside the worker of `highlight.ts`: it holds its thread for long, above all the first time.

import { createHighlighterCore, type HighlighterCore, type LanguageRegistration } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import theme from "shiki/themes/catppuccin-mocha.mjs";
import type { Token } from "./highlight";

/** `grammar` comes until a request for its language was answered. A `cancel` drops the request of that id. */
export type Request =
  | { id: number; code: string; language: string; grammar: LanguageRegistration[] | null }
  | { id: number; cancel: true };
/** Every request gets one; without tokens, it was canceled. */
export type Answer = { id: number; tokens: Token[][] | null } | { id: number; error: string };

const THEME = "catppuccin-mocha";
/** How long it works before it looks for a `cancel`. */
const TURN_MS = 30;
const LINES_AT_ONCE = 20;
/** A longer line (a minified file) keeps one color. */
const MAX_LINE = 2000;

const messages = () => new Promise((resolve) => setTimeout(resolve, 0));

export function createTokenizer(answer: (answer: Answer) => void) {
  let highlighter: Promise<HighlighterCore> | null = null;
  const wanted = new Set<number>();

  async function tokenize(
    id: number,
    code: string,
    language: string,
    grammar: LanguageRegistration[] | null,
  ): Promise<Token[][] | null> {
    highlighter ??= createHighlighterCore({ themes: [theme], langs: [], engine: createJavaScriptRegexEngine() });
    const shiki = await highlighter.catch((error) => {
      // The next request tries again.
      highlighter = null;
      throw error;
    });
    if (grammar) await shiki.loadLanguage(grammar);

    const lines = code.split("\n");
    const plain = shiki.getTheme(THEME).fg;
    const tokens: Token[][] = [];
    let state: ReturnType<typeof shiki.getLastGrammarState> | undefined;
    let turn = performance.now();
    while (tokens.length < lines.length) {
      if (!wanted.has(id)) return null;
      const part = lines.slice(tokens.length, tokens.length + LINES_AT_ONCE);
      const found = shiki.codeToTokensBase(part.join("\n"), {
        lang: language,
        theme: THEME,
        grammarState: state,
        tokenizeMaxLineLength: MAX_LINE,
      });
      state = shiki.getLastGrammarState(found);
      part.forEach((line, i) => tokens.push(joined(line, found[i], plain)));
      if (performance.now() - turn < TURN_MS) continue;
      await messages();
      turn = performance.now();
    }
    return tokens;
  }

  return async (request: Request) => {
    if ("cancel" in request) return void wanted.delete(request.id);
    const { id, code, language, grammar } = request;
    wanted.add(id);
    try {
      answer({ id, tokens: await tokenize(id, code, language, grammar) });
    } catch (error) {
      answer({ id, error: String(error) });
    } finally {
      wanted.delete(id);
    }
  };
}

/** Shiki's tokens for `line`, neighbours of one color as one, and whatever it left out (a final `\r`) at the end. */
function joined(line: string, tokens: { content: string; color?: string }[], plain: string): Token[] {
  const result: Token[] = [];
  let length = 0;
  const add = (text: string, color: string) => {
    const last = result.at(-1);
    if (last?.color === color) last.text += text;
    else if (text) result.push({ text, color });
    length += text.length;
  };
  for (const { content, color } of tokens) add(content, color || plain);
  add(line.slice(length), plain);
  return result;
}
