# Reporting a failed update: design

## Intent

When an update fails, the maintainers learn of it only if the person tells them, and the person
has nothing to copy: the dialog shows a translated sentence and no technical detail. This gives
the person one button that opens a GitHub issue already written, so that a failure reaches the
project with what is needed to diagnose it.

It is the first step toward collecting failures. Later an HTTP service receives them, and after
that a web portal shows them together. The text of a report is built once, here, so that the later
steps change only where it is sent.

## Goals

- From the dialog of a failed update, one click opens the browser at the project's new-issue page
  with the title and the body filled in.
- The body holds what a maintainer needs: the versions, the step that failed, the kind of failure,
  and what the program said.
- The person reads the report in the browser and sends it with their own GitHub account.

## Non-goals

- No HTTP service and no web portal.
- No report of failures other than a failed update (a terminal that does not start, a review that
  does not load, an update that was undone at the first opening). They can use the same report
  later.
- No search for an issue that already reports the same failure.
- No report sent without the person, and no way to turn that on.

## Anti-goals

- Nothing leaves the computer until the person sends the issue in the browser.
- No credential of the project is in the app.
- The name of the person's user is not published: the home folder in a path is written as `~`, and
  the name is taken out wherever else the program printed it, unless it is very short or a common
  word, which would blank the words of the report and names no one.

## Constraints

- The webview reaches no network. The browser is opened by the existing `open_url` command, which
  takes only `http` and `https` addresses with no blank and no control character.
- The repository is public: whatever the body holds is read by anyone.
- GitHub refuses an address that is too long, so what the program said is cut to a length that
  keeps the whole address under about 6,000 characters, and the cut is marked.
- Everything the person reads in Kyra is in English and Spanish. The issue itself is in English,
  the language of the repository.

## Approaches

1. **The browser opens with the issue written (chosen).** No credential and no server; the person
   sees what becomes public before it does. It needs a GitHub account and one click.
2. **Kyra creates the issue with a credential inside the app.** Automatic, but the app is public
   and so is its binary: the credential can be taken out of it and used to write to the
   repository. Rejected.
3. **Kyra uses the person's `gh`, when it is installed and signed in.** Automatic only for those
   who have it, and it publishes under the person's account without showing them the text.
   Rejected.

The first was chosen: it is the only one that needs neither a secret nor a server, and it builds
the text the later service will receive.

## Design

- A pure function builds the report from the failure the dialog already holds: the version being
  installed, the installed version, the step that failed, the code of the failure, and what the
  program said. It returns the address of the new-issue page with `title` and `body`.
- Title: `Update to <version> failed at <step>: <code>`.
- Body, in English: a line asking the person to add what they were doing, then the installed
  version, the version being installed, the macOS version when Kyra knows it, the step, the code,
  and what the program said in a code block.
- Before the address is built, every `/Users/<name>` and `/home/<name>` in what the program said
  becomes `~`, the person's user name becomes `<user>` wherever it stands alone (not when it is one
  or two characters or a common word such as `admin` or `user`), and the name of an Apple signing
  identity is left out. A folder name may hold blanks, so the words after a home
  folder go with it, except when they cannot be part of the name.
- The other fields are cut to a fixed length, so that the address stays short whatever they hold.
- The dialog of a failed update gains a second button, "Report this failure" / "Reportar este
  fallo", beside "Close", and a line under the sentences: "It opens a GitHub issue already
  written, for you to read and send." / "Abre un issue de GitHub ya escrito, para que lo leas y
  lo envíes." Pressing it opens the address and leaves the dialog open.
- An address that could not be opened says so in the dialog, in both languages, and changes
  nothing else.

```
Kyra was not updated

Download · done
Check the package · done
Sign · failed
Install · waiting

The new version could not be signed.
Your Kyra is as it was.
It opens a GitHub issue already written, for you to read and send.

                         [ Report this failure ]  [ Close ]
```

## Left to the builder

- Where the address of the repository comes from (one constant, not repeated).
- How the macOS version is read, with what the app already has; without a way that adds no
  dependency, the line is left out.
- The exact length at which what the program said is cut.
- No label is put in the address: GitHub applies one only for a person who may label issues.
