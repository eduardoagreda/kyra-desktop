import { expect, test, vi } from "vitest";
import { downloaded, failed, reported, startProgress } from "./progress";
import { failureReport, reportOf, sendReport } from "./report";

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

test("the name of the person's user is not in the report, wherever the program prints it", () => {
  const detail = "no keychain for Maria; maria.keychain-db of MARIA is locked; mariana stays";
  const { body } = parts(failureReport({ ...failure, detail, user: "maria" }));
  expect(body).toContain("no keychain for <user>; <user>.keychain-db of <user> is locked; mariana stays");
});

test.each(["", " ", undefined])("with no account name (%j) nothing but a home folder is left out", (user) => {
  const { body } = parts(failureReport({ ...failure, detail: "no keychain for a b; (locked) in /Users/maria/Library", user }));
  // A blank between two signs is where a name made of a blank would be found.
  expect(body).toContain("no keychain for a b; (locked) in ~/Library");
});

test.each(["a", "jo"])("an account named %s is left out wherever it stands, however short", (user) => {
  const said = `no keychain for ${user}; ${user}.keychain-db is locked; ${user}nas stays`;
  const { body } = parts(failureReport({ ...failure, detail: `${said} in /Users/${user}/Library`, user }));
  expect(body).toContain("no keychain for <user>; <user>.keychain-db is locked; " + `${user}nas stays in ~/Library`);
});

test.each(["admin", "Kyra", "sign", "user"])("an account named %s does not blank that word, only its home folder", (user) => {
  const said = `${user}: codesign could not sign for this user; Kyra, admin, a jo`;
  const { body } = parts(failureReport({ ...failure, detail: `${said} in /Users/${user}/Library`, user }));
  expect(body).toContain(`${said} in ~/Library`);
});

test("the name of a signing identity is not in the report", () => {
  const detail = "Apple Development: Some One (AB12CD34EF): ambiguous; Developer ID Application: some@one.example";
  const { body } = parts(failureReport({ ...failure, detail }));
  expect(body).not.toMatch(/some/i);
  expect(body).toContain("Apple Development: … (AB12CD34EF): ambiguous");
});

test("words between the person's home folder and a second path are kept", () => {
  const detail = "cannot move /Users/maria to /Volumes/x";
  expect(parts(failureReport({ ...failure, detail, user: "maria" })).body).toContain("cannot move ~ to /Volumes/x");
  // Without knowing the name there is no telling where it ends: the words go with it.
  expect(parts(failureReport({ ...failure, detail })).body).toContain("cannot move ~/Volumes/x");
});

test("a longer name that starts as the person's does is not left in part", () => {
  const detail = "cannot open /Users/maria del Carmen/x and /Users/maria Lopez";
  const { body } = parts(failureReport({ ...failure, detail, user: "maria" }));
  expect(body).toContain("cannot open ~/x and ~");
  expect(body).not.toMatch(/Carmen|Lopez/);
});

test("the address stays short whatever the fields hold", () => {
  const long = "ñ".repeat(20_000);
  const address = failureReport({ installed: long, version: long, step: long, code: long, os: long, detail: long });
  expect(address.length).toBeLessThan(6000);
  expect(parts(address).body).toContain("What the program said:");
});

test("sending opens the address of the report, with the user taken from the home folder", async () => {
  const open = vi.fn(async (_url: string) => {});
  const view = failed(startProgress("0.3.0"), { message: "update.failed.other", code: "other", detail: "maria is not allowed" });
  await sendReport(view, { installed: async () => "0.2.9", home: "/Users/maria", open });
  expect(parts(open.mock.calls[0][0]).body).toContain("<user> is not allowed");
});

test("sending opens nothing for an update that did not fail, and rejects when the address cannot be opened", async () => {
  const open = vi.fn(() => Promise.reject(new Error("no browser")));
  const deps = { installed: async () => "0.2.9", home: "", open };
  await sendReport(startProgress("0.3.0"), deps);
  await sendReport(null, deps);
  expect(open).not.toHaveBeenCalled();
  const view = failed(startProgress("0.3.0"), { message: "update.failed.other", code: "other", detail: null });
  await expect(sendReport(view, deps)).rejects.toThrow("no browser");
});
