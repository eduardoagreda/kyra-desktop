// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { keepFocusOffButtons } from "./buttonfocus";

describe("a click on a button", () => {
  let stop = () => {};
  const at = (id: string) => document.getElementById(id)!;
  /** Whether the browser would then give the focus to what was pressed. */
  const press = (id: string) => at(id).dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));

  beforeEach(() => {
    document.body.innerHTML = `
      <textarea id="terminal"></textarea>
      <button id="lane"><span id="name">tienda</span></button>
      <div id="document" tabindex="0"><button id="copy">Copy</button></div>`;
    at("terminal").focus();
  });
  afterEach(() => {
    stop();
    document.body.replaceChildren();
  });

  it("on Linux leaves the focus with nothing, as macOS does, for Kyra to give it back to the terminal", () => {
    stop = keepFocusOffButtons(document, true);
    expect(press("name")).toBe(false);
    expect(document.activeElement).toBe(document.body);
  });

  it("on Linux gives it to what the button is in, when that can have it", () => {
    stop = keepFocusOffButtons(document, true);
    expect(press("copy")).toBe(false);
    expect(document.activeElement).toBe(at("document"));
  });

  it("on Linux changes nothing where a button already kept the focus, nor outside of buttons", () => {
    stop = keepFocusOffButtons(document, true);
    at("lane").addEventListener("mousedown", (event) => event.preventDefault());
    press("lane");
    expect(document.activeElement).toBe(at("terminal"));
    expect(press("document")).toBe(true);
    expect(document.activeElement).toBe(at("terminal"));
  });

  it("on macOS is left to the system", () => {
    stop = keepFocusOffButtons(document, false);
    expect(press("lane")).toBe(true);
    expect(document.activeElement).toBe(at("terminal"));
  });
});
