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

  /** A to Z, which xterm sends from the keypress and lets through to the textarea. */
  function capital(letter: string) {
    press(letter, letter.charCodeAt(0));
    write(letter);
  }
  /** What follows a keydown nobody cancelled: the keypress, and the character in the textarea. */
  function write(letter: string) {
    const typed = new KeyboardEvent("keypress", { key: letter, bubbles: true, cancelable: true });
    Object.defineProperty(typed, "charCode", { value: letter.charCodeAt(0) });
    textarea.dispatchEvent(typed);
    edit("beforeinput", "insertText", letter);
    textarea.setRangeText(letter, textarea.selectionStart, textarea.selectionEnd, "end");
    edit("input", "insertText", letter);
  }
  /** What xterm does with a selection on Linux, and with a right click. */
  function select(text: string) {
    textarea.value = text;
    textarea.select();
  }
  /** A composition that shows each of `shown` and is then given up. */
  function givenUp(...shown: string[]) {
    fire("compositionstart", "");
    const { value } = textarea;
    for (const data of shown) {
      fire("compositionupdate", data);
      textarea.value = value + data;
    }
    textarea.value = value;
    fire("compositionend", "");
  }

  for (const [name, key, code, bytes] of [
    ["a plain key", "b", 66, "b"],
    ["Enter", "Enter", 13, "\r"],
  ] as const) {
    it(`does not send again the capitals before it when ${name} comes right after`, () => {
      open(true);
      capital("A");
      capital("B");
      vi.runAllTimers();
      deadKey("á");
      press(key, code);
      expect(settled()).toEqual(["A", "B", "á", bytes]);
    });
  }

  it("does not send what was selected before it", () => {
    open(true);
    select("rm -rf x");
    deadKey("á");
    press("b", 66);
    expect(settled()).toEqual(["á", "b"]);
  });

  it("does not send again a capital typed between two of them", () => {
    open(true);
    deadKey("á");
    capital("A");
    deadKey("é");
    expect(settled()).toEqual(["á", "A", "é"]);
  });

  it("sends nothing of a dead key given up after a capital", () => {
    open(true);
    capital("A");
    vi.runAllTimers();
    givenUp("´");
    press("b", 66);
    expect(settled()).toEqual(["A", "b"]);
  });

  it("does not send what is selected while a dead key waits, when it is given up", () => {
    open(true);
    fire("compositionstart", "");
    fire("compositionupdate", "´");
    vi.runAllTimers();
    select("rm -rf x");
    fire("compositionend", "");
    expect(settled()).toEqual([]);
  });

  it("does not send what is selected right after a dead key was given up", () => {
    open(true);
    givenUp("´");
    select("rm -rf x");
    expect(settled()).toEqual([]);
    givenUp("´");
    select("rm -rf x");
    press("b", 66);
    expect(settled()).toEqual(["b"]);
  });

  it("leaves a selection where Copy of the menu reads it until something is typed", () => {
    open(true);
    capital("A");
    select("copied");
    vi.runAllTimers();
    expect(textarea.value.slice(textarea.selectionStart, textarea.selectionEnd)).toBe("copied");
  });

  it("arrives in the order typed in any history", () => {
    let seed = 7;
    const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
    for (let history = 0; history < 100; history++) {
      open(true);
      const typed: string[] = [];
      const steps: string[] = [];
      for (let step = 0; step < 12; step++) {
        const letter = "áñü日"[random(4)];
        const [name, arrives, act] = (
          [
            ["b", "b", () => press("b", 66)],
            ["A", "A", () => capital("A")],
            ["Enter", "\r", () => press("Enter", 13)],
            ["ibus", letter, () => commit(letter)],
            ["no key", letter, () => commit(letter, { key: false })],
            ["dead key", letter, () => deadKey(letter)],
            ["given up", "", () => givenUp("n", "ni")],
            ["selection", "", () => select("selected")],
          ] as const
        )[random(8)];
        act();
        steps.push(name);
        if (arrives) typed.push(arrives);
        if (random(3) === 0) vi.runAllTimers();
      }
      expect(settled(), steps.join(", ")).toEqual(typed);
      term.dispose();
    }
  });

  const altGr = () => press("AltGraph", 0);
  const keyAfter = [
    ["Enter", 13, "\r"],
    ["ArrowLeft", 37, "\x1b[D"],
    ["Backspace", 8, "\x7f"],
    ["Tab", 9, "\t"],
    ["c", 67, "\x03"],
  ] as const;
  function after(key: string, keyCode: number) {
    const ctrlKey = key === "c";
    textarea.dispatchEvent(new KeyboardEvent("keydown", { key, keyCode, ctrlKey, bubbles: true, cancelable: true }));
  }
  /** A character of AltGr without an input method: as in a browser, a keydown that was cancelled writes nothing. */
  function altGrCharacter(character: string, keyCode: number) {
    altGr();
    if (press(character, keyCode)) write(character);
  }

  for (const [key, code, bytes] of keyAfter) {
    const name = key === "c" ? "Ctrl+C" : key;

    it(`lets ${name} through after a letter of AltGr that came through the input method`, () => {
      open(true);
      for (const letter of ["ñ", "€"]) {
        altGr();
        commit(letter);
        after(key, code);
      }
      expect(settled()).toEqual(["ñ", bytes, "€", bytes]);
    });

    it(`lets ${name} through after a character of AltGr without an input method`, () => {
      open(true);
      // With no key code, xterm sends the character from the keypress.
      for (const [character, keyCode] of [["@", 50], ["|", 220], ["€", 0]] as const) {
        altGrCharacter(character, keyCode);
        after(key, code);
      }
      expect(settled()).toEqual(["@", bytes, "|", bytes, "€", bytes]);
    });

    it(`lets ${name} through after AltGr alone`, () => {
      open(true);
      altGr();
      after(key, code);
      expect(settled()).toEqual([bytes]);
    });
  }

  it("leaves AltGr to xterm outside Linux", () => {
    open(false);
    const seen: string[] = [];
    textarea.addEventListener("keydown", (event) => seen.push(event.key));
    altGr();
    expect(seen).toEqual(["AltGraph"]);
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
