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
  /** The macOS version. Nothing in the app sets it yet, so no report carries the line. */
  os?: string;
  /** The name of the person's user, to leave it out of `detail`. */
  user?: string;
};

/** What to report of the update `view` shows, on a Kyra of version `installed`; `null` when it did not fail.
 * `home` is the person's home folder, empty while it is not known. */
export function reportOf(view: Progress, installed: string, home = ""): FailedUpdate | null {
  const step = steps(view).find(({ state }) => state === "failed")?.step;
  if (!view.failure || !step) return null;
  const user = home.split("/").filter(Boolean).at(-1);
  return { installed, version: view.version, step, code: view.failure.code, detail: view.failure.detail, ...(user && { user }) };
}

export type ReportDeps = {
  /** The version of this Kyra. */
  installed: () => Promise<string>;
  home: string;
  open: (address: string) => Promise<void>;
};

/** Opens the issue of the failure `view` shows, for the person to read and send; rejects when it cannot be opened. */
export async function sendReport(view: Progress | null, deps: ReportDeps): Promise<void> {
  const report = view && reportOf(view, await deps.installed(), deps.home);
  if (report) await deps.open(failureReport(report));
}

/** A home folder, up to the next slash or delimiter: the name it is after may hold blanks. */
const HOME = /\/(?:Users|home)\/([^/\n"'():]+)/g;
/** The certificates of Apple are named after a person or their address. */
const IDENTITY = /((?:Apple (?:Development|Distribution)|Developer ID Application|Mac Developer|iPhone Developer): )[^\n"'():]*[^\n"'():\s]/g;

/** Account names that are also words of what the tools say. */
const COMMON_NAMES = new Set("admin administrator app apple build dev developer guest kyra mac owner root sign test user".split(" "));
/** Whether `name` can be left out wherever it stands: a very short or common one would blank the words of the report,
 * and names no one. A home folder is left out whatever its name. */
const tellsWho = (name: string) => Array.from(name).length > 2 && !COMMON_NAMES.has(name.toLowerCase());

/** The repository is public: a home folder is written as `~`, and neither the person's user name nor the name of a
 * signing identity stays. */
function withoutNames(text: string, user: string | undefined): string {
  const name = user?.normalize("NFC");
  const paths = text.normalize("NFC").replace(HOME, (found: string, folder: string, at: number, all: string) => {
    // Words after the name are kept only where they cannot be the rest of it: a folder's name does not end in a blank,
    // so "name words /..." is this person's home and then another path.
    const another = /\s$/.test(folder) && all[at + found.length] === "/";
    return name && another && folder.toLowerCase().startsWith(`${name.toLowerCase()} `) ? `~${folder.slice(name.length)}` : "~";
  });
  const unsigned = paths.replace(IDENTITY, "$1…");
  if (!name || !tellsWho(name)) return unsigned;
  const alone = new RegExp(`(?<![\\p{L}\\p{N}])${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![\\p{L}\\p{N}])`, "giu");
  return unsigned.replace(alone, "<user>");
}

/** The first `length` of `characters`, marked when some are left out. */
const cut = (characters: string[], length: number) =>
  length < characters.length ? `${characters.slice(0, length).join("")}\n… (cut)` : characters.join("");

/** The most of what the program said that is tried: enough for the errors of the tools, and halved from here while
 * the address does not fit. */
const SAID_LIMIT = 1500;
/** The most of each of the other fields. They are short by nature; this is what keeps the address under its limit
 * whatever they hold. By code point, so that none is left in half. */
const FIELD_LIMIT = 40;
const field = (value: string) => Array.from(value).slice(0, FIELD_LIMIT).join("");

/** The address that opens the issue of `failure`, in English as the repository is. What the program said is cut
 * until the address, as it is sent, is short enough. */
export function failureReport(failure: FailedUpdate): string {
  const version = field(failure.version);
  const step = field(failure.step);
  const code = field(failure.code);
  const title = `Update to ${version} failed at ${step}: ${code}`;
  // Split by code point here: `cut` never leaves half of one, which `encodeURIComponent` refuses.
  const said = failure.detail ? Array.from(withoutNames(failure.detail, failure.user)) : [];
  const address = (length: number) => {
    const lines = [
      "<!-- Please add what you were doing when the update failed. -->",
      "",
      `Installed version: ${field(failure.installed)}`,
      `Version being installed: ${version}`,
      ...(failure.os ? [`macOS: ${field(failure.os)}`] : []),
      `Step: ${step}`,
      `Failure: ${code}`,
      ...(said.length ? ["", "What the program said:", "", "```", cut(said, length), "```"] : []),
    ];
    return `${NEW_ISSUE}?title=${encodeURIComponent(title)}&body=${encodeURIComponent(lines.join("\n"))}`;
  };
  let length = Math.min(said.length, SAID_LIMIT);
  while (length > 0 && address(length).length >= ADDRESS_LIMIT) length = Math.floor(length / 2);
  return address(length);
}
