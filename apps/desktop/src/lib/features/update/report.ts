// A failed update as an issue already written: the address of the project's new-issue page, which the person reads
// and sends in the browser. Nothing is sent from here.

import { steps, type Progress } from "./progress";

/** The one place that says where a failure is reported. */
const NEW_ISSUE = "https://github.com/eduardoagreda/kyra-desktop/issues/new";

/** The whole address stays under this, which GitHub takes. */
const ADDRESS_LIMIT = 6000;

export type FailedUpdate = {
  /** The version of this Kyra. */
  installed: string;
  /** The version it was installing. */
  version: string;
  step: string;
  /** The kind of failure: the code of the refusal, or `other`. */
  code: string;
  /** What the program said, if anything. */
  detail: string | null;
  /** The macOS version, when it is known. */
  os?: string;
};

/** What to report of the update `view` shows, on a Kyra of version `installed`; `null` when it did not fail. */
export function reportOf(view: Progress, installed: string): FailedUpdate | null {
  const step = steps(view).find(({ state }) => state === "failed")?.step;
  if (!view.failure || !step) return null;
  return { installed, version: view.version, step, code: view.failure.code, detail: view.failure.detail };
}

/** A home folder is written as `~`: the repository is public, and the folder is named after the person's user,
 * which may hold blanks. */
const withoutUser = (text: string) => text.replace(/\/(?:Users|home)\/[^/\n"'():]+/g, "~");

/** The first `length` characters of `text`, never half of one, marked when some are left out. */
const cut = (characters: string[], length: number) =>
  length < characters.length ? `${characters.slice(0, length).join("")}\n… (cut)` : characters.join("");

/** The address that opens the issue of `failure`, in English as the repository is. What the program said is cut
 * until the address, as it is sent, is short enough. */
export function failureReport(failure: FailedUpdate): string {
  const title = `Update to ${failure.version} failed at ${failure.step}: ${failure.code}`;
  const said = failure.detail ? Array.from(withoutUser(failure.detail)) : [];
  const address = (length: number) => {
    const lines = [
      "<!-- Please add what you were doing when the update failed. -->",
      "",
      `Installed version: ${failure.installed}`,
      `Version being installed: ${failure.version}`,
      ...(failure.os ? [`macOS: ${failure.os}`] : []),
      `Step: ${failure.step}`,
      `Failure: ${failure.code}`,
      ...(said.length ? ["", "What the program said:", "", "```", cut(said, length), "```"] : []),
    ];
    return `${NEW_ISSUE}?title=${encodeURIComponent(title)}&body=${encodeURIComponent(lines.join("\n"))}`;
  };
  let length = Math.min(said.length, 1500);
  while (length > 0 && address(length).length >= ADDRESS_LIMIT) length = Math.floor(length / 2);
  return address(length);
}
