// @vitest-environment happy-dom
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { composeAtEnd, typeCommitted } from "./composition";

/** WebKitGTK with an input method: the letter arrives composed, with no `compositionstart` before it. */
describe("a letter an input method composed by itself", () => {
  let term: Terminal;
  let textarea: HTMLTextAreaElement;
  let sent: string[];

  function open(linux: boolean) {
    term = new Terminal();
    term.open(document.body.appendChild(document.createElement("div")));
    textarea = term.textarea!;
    composeAtEnd(textarea);
    typeCommitted(term, linux);
    sent = [];
    // xterm also says when a composition left nothing: no byte of the terminal.
    term.onData((data) => data !== "" && sent.push(data));
  }

  beforeEach(() => void vi.useFakeTimers());

  afterEach(() => {
    term.dispose();
    document.body.replaceChildren();
    vi.useRealTimers();
  });

  const fire = (type: string, data: string) => textarea.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
  const edit = (type: string, inputType: string, data: string) =>
    textarea.dispatchEvent(new InputEvent(type, { inputType, data, bubbles: true }));

  const press = (key: string, keyCode: number) =>
    textarea.dispatchEvent(new KeyboardEvent("keydown", { key, keyCode, bubbles: true, cancelable: true }));

  /** The events in the order WebKitGTK fires them inside Kyra; no timer of xterm runs, as when the next key is quick. */
  function commit(letter: string, { key = true, inputType = "insertFromComposition" } = {}) {
    if (key) press("Unidentified", 229);
    edit("beforeinput", inputType, letter);
    textarea.setRangeText(letter, textarea.selectionStart, textarea.selectionEnd, "end");
    edit("input", inputType, letter);
    if (inputType === "insertFromComposition") fire("compositionend", letter);
  }
  const settled = () => (vi.runAllTimers(), sent);

  for (const pause of [true, false]) {
    const typed = (letters: string[], key: boolean) => {
      for (const letter of letters) {
        commit(letter, { key });
        if (pause) vi.runAllTimers();
      }
      return settled();
    };
    const pace = pause ? "slowly" : "with no wait";

    it(`is sent once, however many came before it, typed ${pace}`, () => {
      open(true);
      expect(typed(["á", "ñ", "ü", "'"], true)).toEqual(["á", "ñ", "ü", "'"]);
    });

    it(`is sent once when its keys never reached the page, typed ${pace}`, () => {
      open(true);
      expect(typed(["á", "ñ", "ü"], false)).toEqual(["á", "ñ", "ü"]);
    });
  }

  for (const before of [[], ["á", "ñ"]]) {
    for (const [name, key, code, bytes] of [
      ["a plain key", "b", 66, "b"],
      ["an arrow", "ArrowLeft", 37, "\x1b[D"],
      ["Enter", "Enter", 13, "\r"],
    ] as const) {
      it(`goes before ${name} pressed right after it, with ${before.length} letters typed earlier`, () => {
        open(true);
        for (const letter of before) commit(letter);
        vi.runAllTimers();
        commit("ü");
        press(key, code);
        expect(settled()).toEqual([...before, "ü", bytes]);
      });
    }
  }

  it("is sent alone when the textarea keeps what a right click selected", () => {
    open(true);
    textarea.value = "selected";
    textarea.select();
    commit("á");
    press("Enter", 13);
    expect(settled()).toEqual(["á", "\r"]);
  });

  it("is sent once when the input method gives it as plain text", () => {
    open(true);
    commit("¿", { inputType: "insertText" });
    press("b", 66);
    expect(settled()).toEqual(["¿", "b"]);
  });

  it("is sent once when the composition did say it started", () => {
    open(true);
    for (const letter of ["á", "ñ"]) {
      fire("compositionstart", "");
      fire("compositionupdate", "´");
      commit(letter, { key: false });
      vi.runAllTimers();
    }
    expect(sent).toEqual(["á", "ñ"]);
  });

  /** Without an input method the dead key is a composition of its own, which ends empty before the letter comes. */
  function deadKey(letter: string) {
    press("Unidentified", 229);
    fire("compositionstart", "");
    fire("compositionupdate", "´");
    const { value } = textarea;
    textarea.value += "´";
    press("Unidentified", 229);
    textarea.value = value;
    fire("compositionend", "");
    commit(letter);
  }

  for (const drawn of [true, false]) {
    it(`is sent once without an input method, ${drawn ? "with" : "without"} a pause after each letter`, () => {
      open(true);
      for (const letter of ["á", "é", "ó"]) {
        deadKey(letter);
        if (drawn) vi.runAllTimers();
      }
      press("b", 66);
      deadKey("ñ");
      press("Enter", 13);
      deadKey("ü");
      expect(settled()).toEqual(["á", "é", "ó", "b", "ñ", "\r", "ü"]);
    });
  }

  it("goes after the text of a composition that ended just before it", () => {
    open(true);
    fire("compositionstart", "");
    fire("compositionupdate", "に");
    commit("に");
    commit("á");
    press("b", 66);
    expect(settled()).toEqual(["に", "á", "b"]);
  });

  it("sends nothing of a long composition that is cancelled, and what comes next once", () => {
    open(true);
    fire("compositionstart", "");
    for (const data of ["n", "ni", "ni h"]) {
      press("Unidentified", 229);
      fire("compositionupdate", data);
      textarea.value = data;
      vi.runAllTimers();
    }
    fire("compositionupdate", "");
    textarea.value = "";
    fire("compositionend", "");
    expect(settled()).toEqual([]);
    commit("á");
    expect(settled()).toEqual(["á"]);
  });

  it("is left to xterm outside Linux", () => {
    open(false);
    const seen: string[] = [];
    for (const type of ["keydown", "input", "compositionend"]) textarea.addEventListener(type, () => seen.push(type));
    commit("á");
    expect(settled()).toEqual(["á"]);
    expect(seen).toEqual(["keydown", "input", "compositionend"]);
  });
});
