// @vitest-environment happy-dom
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { composeAtEnd } from "./composition";

/** What WebKit leaves in xterm's hidden textarea after a few spaces were typed. */
const TYPED = "   ";

describe("a letter composed with a dead key", () => {
  let term: Terminal;
  let textarea: HTMLTextAreaElement;
  let sent: string[];

  beforeEach(() => {
    vi.useFakeTimers();
    const host = document.body.appendChild(document.createElement("div"));
    term = new Terminal();
    term.open(host);
    textarea = term.textarea!;
    composeAtEnd(textarea);
    sent = [];
    term.onData((data) => sent.push(data));
    textarea.value = TYPED;
  });

  afterEach(() => {
    term.dispose();
    document.body.replaceChildren();
    vi.useRealTimers();
  });

  /** The events of one accented letter in the order WKWebView fires them, edits going where the caret is. */
  function compose(letter: string) {
    const fire = (type: string, data: string) => textarea.dispatchEvent(new CompositionEvent(type, { data }));
    fire("compositionstart", "");
    fire("compositionupdate", "´");
    textarea.setRangeText(letter, textarea.selectionStart, textarea.selectionEnd, "end");
    fire("compositionend", letter);
    vi.runAllTimers();
  }

  it("is sent as typed with the caret at the end", () => {
    textarea.setSelectionRange(TYPED.length, TYPED.length);
    compose("á");
    expect(sent).toEqual(["á"]);
  });

  it("is sent as typed after Cmd+Left or Cmd+Up took the caret to the start", () => {
    textarea.setSelectionRange(0, 0);
    compose("á");
    compose("í");
    expect(sent).toEqual(["á", "í"]);
  });

  it("is sent as typed with the text selected, as Cmd+Shift+Left and a right click leave it", () => {
    textarea.select();
    compose("á");
    expect(sent).toEqual(["á"]);
  });
});
