import { expect, test } from "vitest";
import { downloaded, failed, reported, startProgress } from "./progress";
import { failureReport, reportOf } from "./report";

const failure = {
  installed: "0.2.9",
  version: "0.3.0",
  step: "sign",
  code: "sign",
  detail: "codesign --sign failed (exit status: 1): no identity found",
} as const;

const parts = (address: string) => {
  const url = new URL(address);
  return { page: url.origin + url.pathname, title: url.searchParams.get("title")!, body: url.searchParams.get("body")! };
};

test("the report is the project's new-issue page with a title and a body in English", () => {
  const { page, title, body } = parts(failureReport(failure));
  expect(page).toBe("https://github.com/eduardoagreda/kyra-desktop/issues/new");
  expect(title).toBe("Update to 0.3.0 failed at sign: sign");
  expect(body).toContain("Installed version: 0.2.9");
  expect(body).toContain("Version being installed: 0.3.0");
  expect(body).toContain("Step: sign");
  expect(body).toContain("Failure: sign");
  expect(body).toContain("```\ncodesign --sign failed (exit status: 1): no identity found\n```");
});

test("the address has no blank nor control character, which the opener refuses", () => {
  const address = failureReport({ ...failure, detail: "one line\nand\tanother" });
  expect(address).not.toMatch(/[\s\u0000-\u001f]/);
  expect(parts(address).body).toContain("one line\nand\tanother");
});

test("the name of the person's user is not in the report", () => {
  const detail = 'could not write "/Users/maria.perez/Library/Application Support/Kyra/update": denied (/home/juan/x)';
  const { body } = parts(failureReport({ ...failure, detail }));
  expect(body).not.toContain("maria.perez");
  expect(body).not.toContain("juan");
  expect(body).toContain('"~/Library/Application Support/Kyra/update"');
  expect(body).toContain("(~/x)");
});

test("what the program said is cut, and says so, so that the address stays short", () => {
  const address = failureReport({ ...failure, detail: "x".repeat(20_000) });
  expect(address.length).toBeLessThan(6000);
  expect(parts(address).body).toContain("(cut)");
});

test("a failure with nothing said by the program has no empty block", () => {
  const { body } = parts(failureReport({ ...failure, detail: null }));
  expect(body).not.toContain("```");
});

test("the macOS version is a line only when it is known", () => {
  expect(parts(failureReport(failure)).body).not.toContain("macOS");
  expect(parts(failureReport({ ...failure, os: "26.2" })).body).toContain("macOS: 26.2");
});

test("the report of a dialog is of the step that failed, with what the failure holds", () => {
  const signing = reported(downloaded(startProgress("0.3.0")), { step: "sign", done: 0, total: 0 });
  const view = failed(signing, { message: "update.failed.sign", code: "sign", detail: "no identity found" });
  expect(reportOf(view, "0.2.9")).toEqual({ installed: "0.2.9", version: "0.3.0", step: "sign", code: "sign", detail: "no identity found" });
});

test("an update that did not fail has no report", () => {
  expect(reportOf(startProgress("0.3.0"), "0.2.9")).toBeNull();
});

test("a cut that falls inside an emoji still gives an address", () => {
  const detail = "x".repeat(1499) + "😀".repeat(10);
  expect(() => failureReport({ ...failure, detail })).not.toThrow();
});

test("what the program said in accented letters is cut further, so that the address stays short", () => {
  const address = failureReport({ ...failure, detail: "ñ".repeat(20_000) });
  expect(address.length).toBeLessThan(6000);
  expect(parts(address).body).toContain("(cut)");
});

test("a user whose name has a blank is not in the report", () => {
  const { body } = parts(failureReport({ ...failure, detail: "cannot open /Users/John Smith/Library/x: denied" }));
  expect(body).not.toContain("John");
  expect(body).not.toContain("Smith");
  expect(body).toContain("~/Library/x: denied");
});
