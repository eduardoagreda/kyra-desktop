import { describe, expect, it } from "vitest";
import { notesToShow, onStart, parseChangelog } from "./notes";

const CHANGELOG = `# Changelog

Intro text that is not a version.

## 1.0.0

Everything is stable.

## 0.3.1

A small fix.

## 0.3.0

Gate documents of the run.

## 0.2.0

The live review.

## 0.1.0

The foundation.
`;

const versions = (notes: { version: string }[] | null) => notes?.map((note) => note.version) ?? null;

describe("parseChangelog", () => {
  it("reads one section per version heading, newest first, without the text before the first one", () => {
    const sections = parseChangelog(CHANGELOG);
    expect(versions(sections)).toEqual(["1.0.0", "0.3.1", "0.3.0", "0.2.0", "0.1.0"]);
    expect(sections[2]).toEqual({ version: "0.3.0", body: "Gate documents of the run." });
  });

  it("accepts a heading with brackets and a date after the version", () => {
    expect(parseChangelog("## [0.4.0] - 2026-12-20\n\nNotes.\n")).toEqual([{ version: "0.4.0", body: "Notes." }]);
  });
});

describe("notesToShow", () => {
  const sections = parseChangelog(CHANGELOG);

  it("shows nothing on the first run: there is no version seen before to compare with", () => {
    expect(notesToShow(sections, null, "0.2.0")).toEqual([]);
  });

  it("shows nothing when only the last number changed", () => {
    expect(notesToShow(sections, "0.3.0", "0.3.1")).toEqual([]);
    expect(notesToShow(sections, "0.3.1", "0.3.1")).toEqual([]);
  });

  it("shows the new version when the middle number changed", () => {
    expect(versions(notesToShow(sections, "0.2.0", "0.3.0"))).toEqual(["0.3.0"]);
  });

  it("shows every version since the one seen when the first number changed, or when versions were skipped", () => {
    expect(versions(notesToShow(sections, "0.2.0", "1.0.0"))).toEqual(["1.0.0", "0.3.1", "0.3.0"]);
    expect(versions(notesToShow(sections, "0.1.0", "0.3.1"))).toEqual(["0.3.1", "0.3.0", "0.2.0"]);
  });

  it("shows nothing after going back to an older version", () => {
    expect(notesToShow(sections, "0.3.0", "0.2.0")).toEqual([]);
  });

  it("shows nothing for a version it cannot read", () => {
    expect(notesToShow(sections, "garbage", "0.3.0")).toEqual([]);
    expect(notesToShow(sections, "0.2.0", "garbage")).toEqual([]);
  });
});

describe("onStart", () => {
  const sections = parseChangelog(CHANGELOG);

  it("records the version on the first run and shows nothing", () => {
    expect(onStart(sections, null, "0.2.0")).toEqual({ show: [], record: "0.2.0" });
  });

  it("shows the news of a new middle number and records it", () => {
    expect(versions(onStart(sections, "0.2.0", "0.3.0").show)).toEqual(["0.3.0"]);
    expect(onStart(sections, "0.2.0", "0.3.0").record).toBe("0.3.0");
  });

  it("records a new last number without showing anything", () => {
    expect(onStart(sections, "0.3.0", "0.3.1")).toEqual({ show: [], record: "0.3.1" });
  });

  it("writes nothing when the version is the one seen, or an older one: a newer seen version is kept", () => {
    expect(onStart(sections, "0.3.0", "0.3.0")).toEqual({ show: [], record: null });
    expect(onStart(sections, "0.3.0", "0.2.0")).toEqual({ show: [], record: null });
  });
});
