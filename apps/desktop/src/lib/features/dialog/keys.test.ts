import { describe, expect, it } from "vitest";
import { dialogKey, dialogKeydown } from "./keys";

describe("dialogKey", () => {
  it("Enter on a focused button lets that button act, so Cancel cancels", () => {
    expect(dialogKey("Enter", "BUTTON")).toBe("pass");
  });

  it("Enter anywhere else in the dialog quits", () => {
    expect(dialogKey("Enter", "DIV")).toBe("confirm");
    expect(dialogKey("Enter", "INPUT")).toBe("confirm");
  });

  it("Escape cancels even from a button; other keys pass", () => {
    expect(dialogKey("Escape", "BUTTON")).toBe("cancel");
    expect(dialogKey("a", "DIV")).toBe("pass");
  });
});

describe("dialogKeydown", () => {
  /** A stand-in for the dialog element and key events: `contains` is true only for nodes made by `inside`. */
  function setup() {
    const inner = new Set<object>();
    const dialog = { contains: (n: object) => inner.has(n) } as unknown as HTMLElement;
    const node = (tagName: string, isInside: boolean) => {
      const n = { tagName };
      if (isInside) inner.add(n);
      return n;
    };
    const calls: string[] = [];
    const handler = dialogKeydown(() => dialog, () => calls.push("confirm"), () => calls.push("cancel"));
    const press = (key: string, target: object) => {
      const flags = { prevented: 0, stopped: 0 };
      handler({
        key,
        target,
        preventDefault: () => void flags.prevented++,
        stopPropagation: () => void flags.stopped++,
      } as unknown as KeyboardEvent);
      return flags;
    };
    return { node, calls, press };
  }

  it("Enter on a button outside the dialog (the lane ×) accepts and never reaches that button", () => {
    const { node, calls, press } = setup();
    expect(press("Enter", node("BUTTON", false))).toEqual({ prevented: 1, stopped: 1 });
    expect(calls).toEqual(["confirm"]);
  });

  it("Enter on a button inside the dialog is left to that button", () => {
    const { node, calls, press } = setup();
    expect(press("Enter", node("BUTTON", true))).toEqual({ prevented: 0, stopped: 0 });
    expect(calls).toHaveLength(0);
  });

  it("Esc from the terminal behind cancels and is kept from the terminal", () => {
    const { node, calls, press } = setup();
    expect(press("Escape", node("TEXTAREA", false))).toEqual({ prevented: 1, stopped: 1 });
    expect(calls).toEqual(["cancel"]);
  });
});
