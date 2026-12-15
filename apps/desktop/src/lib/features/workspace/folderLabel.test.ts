import { describe, expect, it } from "vitest";
import { folderLabel } from "./folderLabel";

const HOME = "/Users/e";

describe("folderLabel", () => {
  it("splits a deep suggestion into its folder name and a ~-shortened parent", () => {
    expect(folderLabel("/Users/e/Documents/Simplit/kyra/", HOME)).toEqual({
      name: "kyra/",
      parent: "~/Documents/Simplit/",
    });
  });

  it("a direct child of home has ~/ as its parent", () => {
    expect(folderLabel("/Users/e/Documents/", HOME)).toEqual({ name: "Documents/", parent: "~/" });
  });

  it("a folder outside home keeps its absolute parent", () => {
    expect(folderLabel("/opt/homebrew/", HOME)).toEqual({ name: "homebrew/", parent: "/opt/" });
  });

  it("a home that is only a prefix of the folder's owner is not shortened", () => {
    expect(folderLabel("/Users/eduardo/x/", HOME)).toEqual({ name: "x/", parent: "/Users/eduardo/" });
  });

  it("a suggestion typed from ~ stays as typed", () => {
    expect(folderLabel("~/p01/", HOME)).toEqual({ name: "p01/", parent: "~/" });
  });
});
