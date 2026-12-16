import { describe, expect, it } from "vitest";
import {
  clampSizes,
  effectiveLayout,
  MAX_SHARE,
  MIN_SHARE,
  MIN_STRIP_PX,
  NARROW_PX,
  panesOf,
  shareAt,
  shownPane,
  stepShare,
  stepStrip,
  stripAt,
} from "./layout";

describe("effectiveLayout", () => {
  it("under 900 px the layout is one at a time without changing the preference", () => {
    const preferred = "side-by-side" as const;
    expect(effectiveLayout(preferred, NARROW_PX - 1)).toBe("one-at-a-time");
    expect(preferred).toBe("side-by-side");
    expect(effectiveLayout(preferred, NARROW_PX)).toBe("side-by-side");
    expect(effectiveLayout(preferred, 1280)).toBe("side-by-side");
  });

  it("one at a time stays one at a time at any width", () => {
    expect([100, 899, 900, 2000].map((width) => effectiveLayout("one-at-a-time", width))).toEqual(
      Array(4).fill("one-at-a-time"),
    );
  });

  it("a width not measured yet does not decide anything", () => {
    expect(effectiveLayout("side-by-side", 0)).toBe("side-by-side");
  });
});

describe("clampSizes", () => {
  const sizes = { docsShare: 0.45, terminalStripPx: 200 };

  it("the strip never goes below 8 rows nor over half the area", () => {
    expect(clampSizes({ ...sizes, terminalStripPx: 20 }, 1000).terminalStripPx).toBe(MIN_STRIP_PX);
    expect(clampSizes({ ...sizes, terminalStripPx: 900 }, 1000).terminalStripPx).toBe(500);
    expect(clampSizes({ ...sizes, terminalStripPx: 300 }, 1000).terminalStripPx).toBe(300);
  });

  it("in an area too short for both limits, the 8 rows win", () => {
    expect(clampSizes({ ...sizes, terminalStripPx: 100 }, 200).terminalStripPx).toBe(MIN_STRIP_PX);
  });

  it("the document keeps a share between the limits, so neither pane disappears", () => {
    expect(clampSizes({ ...sizes, docsShare: 0 }, 800).docsShare).toBe(MIN_SHARE);
    expect(clampSizes({ ...sizes, docsShare: 1 }, 800).docsShare).toBe(MAX_SHARE);
    expect(clampSizes({ ...sizes, docsShare: Number.NaN }, 800).docsShare).toBe(0.45);
  });

  it("an area not measured yet leaves the strip as it is", () => {
    expect(clampSizes(sizes, 0)).toEqual(sizes);
  });
});

describe("dragging", () => {
  it("the document's share is what is to the right of the pointer", () => {
    expect(shareAt(700, { left: 100, width: 1000 })).toBeCloseTo(0.4);
    expect(shareAt(0, { left: 100, width: 1000 })).toBe(MAX_SHARE);
    expect(shareAt(5000, { left: 100, width: 1000 })).toBe(MIN_SHARE);
  });

  it("the strip is what is under the pointer", () => {
    expect(stripAt(600, { top: 0, height: 800 })).toBe(200);
    expect(stripAt(790, { top: 0, height: 800 })).toBe(MIN_STRIP_PX);
    expect(stripAt(10, { top: 0, height: 800 })).toBe(400);
  });

  it("the arrows move each divider one step, towards where the arrow points", () => {
    expect(stepShare(0.45, "ArrowLeft")).toBeCloseTo(0.47);
    expect(stepShare(0.45, "ArrowRight")).toBeCloseTo(0.43);
    expect(stepShare(0.45, "ArrowUp")).toBeNull();
    expect(stepStrip(200, "ArrowUp", 1000)).toBe(216);
    expect(stepStrip(200, "ArrowDown", 1000)).toBe(184);
    expect(stepStrip(MIN_STRIP_PX, "ArrowDown", 1000)).toBe(MIN_STRIP_PX);
    expect(stepStrip(200, "ArrowLeft", 1000)).toBeNull();
  });
});

describe("panes", () => {
  it("the switch offers the terminal, and code and documents only when there is code to look at", () => {
    expect(panesOf({ hasCode: true })).toEqual(["terminal", "code", "docs"]);
    expect(panesOf({ hasCode: false })).toEqual(["terminal", "docs"]);
  });

  it("a pane that is gone gives way to the terminal, and the choice itself is not lost", () => {
    const withCode = panesOf({ hasCode: true });
    const without = panesOf({ hasCode: false });
    expect(shownPane("code", withCode)).toBe("code");
    expect(shownPane("code", without)).toBe("terminal");
    expect(shownPane(undefined, withCode)).toBe("terminal");
  });
});
