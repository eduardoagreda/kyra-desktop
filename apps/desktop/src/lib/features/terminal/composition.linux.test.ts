// @vitest-environment happy-dom
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { composeAtEnd } from "./composition";

/** WebKitGTK with an input method: the letter arrives composed, with no `compositionstart` before it. */
describe("a letter an input method composed by itself", () => {
  let term: Terminal;
  let textarea: HTMLTextAreaElement;
  let sent: string[];

  function open(linux: boolean) {
    term = new Terminal();
    term.open(document.body.appendChild(document.createElement("div")));
    textarea = term.textarea!;
    composeAtEnd(textarea, linux);
    sent = [];
    term.onData((data) => sent.push(data));
  }

  beforeEach(() => void vi.useFakeTimers());

  afterEach(() => {
    term.dispose();
    document.body.replaceChildren();
    vi.useRealTimers();
  });

  const fire = (type: string, data: string) => textarea.dispatchEvent(new CompositionEvent(type, { data }));
  const edit = (type: string, inputType: string, data: string) =>
    textarea.dispatchEvent(new InputEvent(type, { inputType, data, bubbles: true }));

  /** The events in the order WebKitGTK fires them inside Kyra. */
  function commit(letter: string, { key }: { key: boolean }) {
    if (key) textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "Unidentified", keyCode: 229 }));
    edit("beforeinput", "insertFromComposition", letter);
    textarea.setRangeText(letter, textarea.selectionStart, textarea.selectionEnd, "end");
    edit("input", "insertFromComposition", letter);
    fire("compositionend", letter);
    vi.runAllTimers();
  }

  it("is sent once, however many came before it", () => {
    open(true);
    for (const letter of ["á", "ñ", "ü", "'"]) commit(letter, { key: true });
    expect(sent).toEqual(["á", "ñ", "ü", "'"]);
  });

  it("is sent once when its keys never reached the page", () => {
    open(true);
    for (const letter of ["á", "ñ", "ü"]) commit(letter, { key: false });
    expect(sent).toEqual(["á", "ñ", "ü"]);
  });

  it("is sent once when the composition did say it started", () => {
    open(true);
    for (const letter of ["á", "ñ"]) {
      fire("compositionstart", "");
      fire("compositionupdate", "´");
      commit(letter, { key: false });
    }
    expect(sent).toEqual(["á", "ñ"]);
  });

  it("starts no composition of its own outside Linux", () => {
    open(false);
    const started = vi.fn();
    textarea.addEventListener("compositionstart", started);
    commit("á", { key: true });
    expect(started).not.toHaveBeenCalled();
  });
});
