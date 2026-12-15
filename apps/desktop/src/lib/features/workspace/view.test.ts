import { describe, expect, it } from "vitest";
import { initialView, mountedSessions, viewReducer, type ViewState } from "./view";

const lanes9 = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
const showing = (id: string): ViewState => viewReducer(initialView, { kind: "show", sessionId: id });

describe("viewReducer", () => {
  it("restoring shows only the newest running lane", () => {
    const s = viewReducer(initialView, { kind: "restored", runningIds: lanes9 });
    expect(s.shown).toBe("i");
    expect(mountedSessions(s)).toHaveLength(1);
  });

  it("restoring with no running lane shows nothing", () => {
    const s = viewReducer(initialView, { kind: "restored", runningIds: [] });
    expect(s.shown).toBeNull();
    expect(mountedSessions(s)).toHaveLength(0);
  });

  it("showing a lane on an empty view shows it", () => {
    expect(showing("c").shown).toBe("c");
  });

  it("showing another lane replaces the shown one, so exactly one terminal stays mounted", () => {
    let s = initialView;
    for (const id of lanes9) s = viewReducer(s, { kind: "show", sessionId: id });
    expect(s.shown).toBe("i");
    expect(mountedSessions(s)).toEqual(["i"]);
  });

  it("closing clears the shown view and unmounts its terminal", () => {
    const s = viewReducer(showing("c"), { kind: "close" });
    expect(s.shown).toBeNull();
    expect(mountedSessions(s)).toHaveLength(0);
  });

  it("closing with nothing shown is a no-op", () => {
    expect(viewReducer(initialView, { kind: "close" })).toBe(initialView);
  });

  it("forgetting the shown lane empties the view", () => {
    expect(viewReducer(showing("c"), { kind: "forgotten", sessionId: "c" }).shown).toBeNull();
  });

  it("forgetting a lane that is not shown keeps the view", () => {
    const s = showing("c");
    expect(viewReducer(s, { kind: "forgotten", sessionId: "d" })).toBe(s);
  });
});
