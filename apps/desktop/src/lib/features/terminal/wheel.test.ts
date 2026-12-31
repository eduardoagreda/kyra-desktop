// @vitest-environment happy-dom
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { wheelSideways } from "./wheel";

const LEFT = "\x1b[<66;3;2M";
const RIGHT = "\x1b[<67;3;2M";
const CELL = { width: 8, height: 16 };

describe("the wheel moved sideways over a terminal", () => {
  let term: Terminal;
  let sent: string[];

  const write = (text: string) => new Promise<void>((done) => term.write(text, done));
  /** happy-dom's WheelEvent has no place nor modifiers. */
  function wheel(deltas: WheelEventInit) {
    const event = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...deltas });
    for (const [name, value] of Object.entries({ clientX: 20, clientY: 20, shiftKey: false, ...deltas })) {
      Object.defineProperty(event, name, { value });
    }
    term.element!.dispatchEvent(event);
  }
  /** A program that follows the mouse and wants it reported as Claude Code does. */
  const follow = () => write("\x1b[?1000h\x1b[?1006h");

  beforeEach(() => {
    term = new Terminal();
    term.open(document.body.appendChild(document.createElement("div")));
    // happy-dom lays nothing out, so letters have no size.
    const core = (term as any)._core;
    Object.assign(core._charSizeService, CELL);
    Object.assign(core._renderService.dimensions.css.cell, CELL);
    Object.assign(core._renderService.dimensions.device.cell, CELL);
    Object.assign(core._renderService.dimensions.css.canvas, { width: 640, height: 384 });
    Object.assign(core.screenElement.style, { paddingLeft: "0px", paddingTop: "0px" });
    wheelSideways(term);
    sent = [];
    term.onData((data) => sent.push(data));
  });
  afterEach(() => {
    term.dispose();
    document.body.replaceChildren();
  });

  it("reaches a program that follows the mouse, once for each column", async () => {
    await follow();
    wheel({ deltaX: 16 });
    wheel({ deltaX: -8 });
    expect(sent).toEqual([RIGHT, RIGHT, LEFT]);
  });

  it("adds up the small steps of a trackpad", async () => {
    await follow();
    for (let i = 0; i < 6; i++) wheel({ deltaX: 3 });
    expect(sent).toEqual([RIGHT, RIGHT]);
  });

  it("a change of direction starts again", async () => {
    await follow();
    wheel({ deltaX: 7 });
    wheel({ deltaX: -8 });
    expect(sent).toEqual([LEFT]);
  });

  it("is what Shift makes of a wheel that only goes up and down", async () => {
    await follow();
    wheel({ deltaY: 8, shiftKey: true });
    expect(sent).toEqual([RIGHT]);
  });

  it("counts lines as such, not as pixels", async () => {
    await follow();
    wheel({ deltaX: 2, deltaMode: WheelEvent.DOM_DELTA_LINE });
    expect(sent).toEqual([RIGHT, RIGHT]);
  });

  it("leaves up and down to xterm, also when the fingers drift", async () => {
    await follow();
    wheel({ deltaY: 120, deltaX: 40 });
    expect(sent).toEqual(["\x1b[<65;3;2M"]);
  });

  it("sends nothing to a program that does not follow the mouse", async () => {
    wheel({ deltaX: 80 });
    await write("\x1b[?1049h");
    wheel({ deltaX: 80 });
    expect(sent).toEqual([]);
    wheel({ deltaY: 120 });
    expect(sent).toEqual(["\x1b[B"]);
  });

  it("does nothing when xterm is not as it was", () => {
    let handler = (_: WheelEvent) => false;
    wheelSideways({ attachCustomWheelEventHandler: (given: typeof handler) => (handler = given) } as unknown as Terminal);
    expect(handler(new WheelEvent("wheel", { deltaX: 80 }))).toBe(true);
  });
});
