# Kyra updates itself from inside the app

Design, 2026-12-27. Built. Installing works on macOS on Apple Silicon, in a build that carries the
project's public key; see [how an update is checked and installed](../updates.md).

## Intent and why

Kyra has no installer to download: each person builds it from source on their own Mac and signs it
with an identity of that Mac. Updating means asking an agent to run that build again. The person
has to know a new version exists, and the build takes minutes and needs Rust, Node and pnpm.

Kyra should say that a new version exists when it opens, show what it brings, and install it with
one click, in seconds, without a build and without a paid Apple account. Because Kyra is where
agents work, an update must not cost the person what those agents learned.

## Goals

- A person learns of a new version the next time they open Kyra, and reads what changed before
  deciding.
- One click downloads, checks, signs and installs it. No toolchain, no terminal command.
- Nothing is tied to an Apple Developer account: the published build carries no identity, and each
  Mac signs it with its own, so macOS keeps treating it as the same app. A Mac with no identity
  of an Apple account gets a self-signed one, made on that Mac at no cost.
- Before installing, every agent Kyra recognizes in a lane is asked to save what it learned.
- An update closes the terminals only after a pause that says so, and opens them again in their
  folders.
- A failed update leaves the installed Kyra exactly as it was.

## Non-goals

- Automatic install on Linux and Windows. On those, this version only announces the new version.
  The check, the dialog and the notes are written so that an install step for them can be added.
- Building from source inside the app when the download fails.
- A first install. Someone without Kyra still builds it once.
- Updating without asking, or in the background with no dialog.
- Any other app. The mechanism is designed for Kyra alone.

## Anti-goals

- Typing into an agent that waits for a permission answer, unless the person chose to stop it:
  what Kyra types could be taken as that answer.
- Closing terminals without having said so first.
- Asking for a release by itself when the person turned the check off.
- Installing something that is not the build Kyra's release published.

## Constraints

- Kyra is two programs in one bundle: the app (`kyra-desktop`) and the session service
  (`kyra-sessiond`), which holds the terminals and outlives the app. A service that restarts loses
  its sessions; their lanes stay listed in gray.
- Today the app connects to whatever service answers, with no check that the two are of the same
  version.
- Kyra makes no network request today.
- The repository is public; a release has no files attached. CI creates the tag and the release on
  a push to `main`.
- macOS identifies the installed app by its bundle identifier and the certificate that signed it.
  Measured on 2026-12-27 with 0.2.9: a build signed ad hoc, packed, unpacked and signed again with
  the installed app's identity (`codesign --force --options runtime`, the service first with
  identifier `kyra-sessiond`, then the bundle) passes `codesign --verify --strict --deep` and has
  the same designated requirement as the installed app, for both programs. It took 0.2 s; the
  package was 7.2 MB. `codesign` ships with macOS. Measured on 2026-12-28: that copy of 0.2.9,
  opened from a scratch folder with data and a session service of its own beside an installed
  0.2.8 signed with the same identity, starts, runs a terminal and an agent in it, and macOS asks
  for no permission. That is the way an update is installed on a Mac that has one: with the identity of
  an Apple account of the person's own, the one that signed the installed app. A self-signed
  identity, measured under a bundle identifier of its own, is asked for the Documents folder once,
  and not again in that run nor after another version signed with it took its place: it is what a
  Mac with no identity of an Apple account signs with.
- Kyra knows, for each lane, the program in front and, for `claude` and `codex`, what it says it is
  doing: idle, working, done, error, or blocked on a permission, a question or a sign-in.
- Kyra can write input to a lane's terminal. It can also stop an agent, which ends its process:
  that is not what "stop" means in this design.
- Everything a person reads is in English and Spanish.

## Approaches

1. **Build from source on each Mac, started from the app.** Works today with no new
   infrastructure, but takes minutes, needs the toolchain and fails when a tool is out of date.
2. **The standard updater with a Developer ID.** The usual way on a Mac: one signed and notarized
   build for everyone. Not chosen: it ties the app to a paid Apple account, and nobody is
   required to have one.
3. **CI builds once, each Mac signs (chosen).** The release carries one build with no identity; the
   app downloads it, checks it is the release's, signs it with the identity the installed app
   already has, and replaces itself. Seconds instead of minutes, no toolchain, no Apple account,
   and permissions are kept because the signature is still that Mac's. Chosen after the
   measurement above.

## The design

### Finding a new version

- Kyra asks the public repository for its latest release when it opens, when the network comes
  back and when its window comes to the front, at most once an hour (see
  [its design](2026-12-29-kyra-look-on-network-design.md)). One request, no credentials, nothing about the person in it.
- When a check Kyra makes by itself fails, it says nothing and asks again after 1, 5 and 30
  minutes, then leaves it to the next of those moments, so that an app opened with no network learns of a
  release soon after the network is back; turning the switch off cancels those tries.
- Settings has a switch for the check, on by default, and a "Check for updates" button. With the
  switch off Kyra never asks by itself; asking from Settings still works.
- A version is offered when it is newer than the running one and its release has a build for this
  platform.
- A version found is pending for as long as the app runs, and nothing dismisses it. While one is,
  a line at the foot of the lane list says "Kyra {version} available" and opens Settings, and
  Settings names it with "See what changed", which opens its dialog. It is there when the dialog is
  closed and when the dialog waits for another one to close.
- Turning the switch off stops Kyra asking by itself. A version already found stays pending: it is
  still true and can still be acted on.

### The dialog

- The dialog is a notice, and it opens by itself once per version: when a check of its own
  finds a version that was not announced yet. It never opens over another dialog. It reuses the look of
  the "What's new" dialog: the new version, the running one, and the changelog section of every
  version in between, in the language on screen. The notes come with the release, since the
  running app's own changelog does not hold them.
- Closing it, by **Later**, Enter or Esc, only closes it and records that the version was
  announced: it does not open by itself again for that one, and does for a newer one. It can come up
  while the person types in a terminal, so a keystroke must never decide for them; Settings is where
  a pending version lives.
- **Update** starts the download.
- The dialog says before the person chooses that the restart closes the terminals, that Kyra tells
  before it, and that they are opened again.

### Downloading

- Download and check start at once and run in the background; agents keep working. A card at
  the bottom right shows the steps, each with a mark, and can be hidden. It blocks nothing: Kyra is
  used as always, and the card takes no focus and no key.
- The package is checked against a signature made in CI with a key of the project; the app holds
  the public key. A package that does not verify is deleted and the update ends with that reason.
- An update that is not completed keeps its package, and the next "Update" to that version uses it
  once it has been checked again. It is downloaded again only when it does not verify.

### Before installing: the agents

When the package is ready Kyra looks at every lane again.

- **No recognized agent is working or blocked**: Kyra goes on to "Saving what was learned".
- **Some are**: the dialog lists each lane with its agent and state, and offers:
  - **Wait for them to finish.** The dialog closes. It comes back when no agent is working in any
    lane, or when the waiting time runs out (30 minutes; it may become a setting),
    whichever is first. When it comes back because time ran out, it shows the same list and the
    same two choices again.
  - **Stop and install.** Kyra interrupts the turn of each working or blocked agent, the way the
    person would with the agent's own key. The agent stays open with its conversation.

**Saving what was learned.** Once no agent is working, Kyra types one request into every lane with
a recognized agent, all at once: to save now what it learned in this session, because the app is
about to update. The text is the same for every agent, each saves with what it has, and Settings
lets the person edit it. Kyra takes an agent as done when it goes from working back to done or
idle. One that has not finished after 2 minutes is named in the card, which lets the person go
on. Every agent must have been asked before the install starts, but for those the person goes on
without: the ones of unknown state and the ones Kyra could not write to.

A program Kyra does not recognize as an agent, or an agent the shell runs in the background, has
no place to be asked: Kyra cannot type to it. The card lists what it can see of them and says
they were not asked.

An agent recognized by its name that reports no state could be waiting for an answer, so Kyra
types nothing to it by itself: the card lists it as "state unknown" with an "Ask it too" choice
the person makes for those lanes. It is taken as done when the 2 minutes pass.

Kyra cannot see a prompt the person left half written in an agent: the request is typed after it
and sent with it. The dialog says, before "Update", that every agent will be written to.

**How the looks and the writes are kept safe.** The lanes are looked at with the refresh that
runs every 5 seconds while Kyra is visible, and again before a choice that writes. Right before
each write (the interruption, the text, the Enter) Kyra looks once more: a lane that is busy or
gone by then is not written to, and counts as not asked, so it is asked or listed again later. A
lane whose write failed is tried again at each look; meanwhile the card names it as one that could
not be asked, and lets the person go on without it. The lanes are written to whether or not their
terminal is on screen. Two looks less than 4 seconds apart count as one for deciding
that an agent finished. The request is typed as one line, and its Enter is sent 150 ms after the
text. While the lanes cannot be listed nothing is written; only the 30 minutes of waiting still
run out. A minimized or hidden Kyra does not look, so it goes on when it is seen again. Nothing
of these steps is kept on disk: when Kyra closes in the middle of them, the offer starts over. Once
the new version is ready, it is kept (see the pause).

**Keys and the way back.** No key stops an agent or goes on: in the list of working agents Esc
waits and Enter does nothing. A failure is told in a dialog that Esc closes and Enter does not: it
can come up while the person types.

While they save, a card in the place of the progress keeps every agent with its state (saving,
saved, not finished, could not be asked), and Kyra stays free, so that the person can go and look at
each one. "Hide" takes the card away and leaves a notice that brings it back. It comes back by
itself when something new needs the person, or when nothing is left but their answer. When every
agent has saved, the card closes and the new version is made ready; the card of the progress comes back then if
it was hidden. When the lanes cannot be listed
as these steps begin, the update ends with that failure and "Update" starts it over.

### Before installing: Kyra's own state

After the agents, Kyra copies its own files: preferences, the list of lanes, the memory of
worktrees and what was marked as reviewed. If the install fails the copy is put back.

### Installing

- The package is unpacked beside the installed app, signed with the identity that signed the
  installed one, and verified. Then the installed app is swapped for it in one step, the old one
  kept until the new one is in place.
- When the identity that signed the installed app is no longer in the keychain, the update ends and
  says so. It never signs with another identity on its own: that would make macOS ask for every
  permission again.
- An installed app signed for this computer only (ad hoc, as the README's build command does) has
  no certificate, and signed the same way macOS would take each version for another app. For it
  Kyra makes a self-signed identity on that Mac and signs the new version with it. The identity
  lives in a keychain of Kyra's own, a file in its data folder: the person's own keychain is not
  written to. It is among the keychains macOS searches only while Kyra signs with it, since
  `codesign` signs with no identity of a keychain that is not searched, and the list is then left
  as it was. Its password is a random one in
  a file beside it that only the person's user can read, so that Kyra opens it without asking.
  The key is worth only what Kyra's permissions on that Mac are worth: it signs nothing another
  Mac trusts and publishes no update. When the keychain or its password is gone, Kyra makes a new
  identity and macOS asks for the permissions once more. macOS asks for
  its permissions once more, for that first version, and not for the ones after; the dialog says
  so before the person chooses.
- When it ends well, Kyra opens again by itself in the new version.
- The earlier version and the copy of Kyra's state are kept until the new version has opened well
  once. When it does not open, the earlier version and its state are put back by themselves, Kyra
  opens in it and says the update was undone and why. Only then, or after that first good opening,
  is what was kept deleted. The dialog does not open by itself again for that version; it stays
  pending like any version not installed.

### The pause before the restart

- Each step stays on screen for about a second, however fast it goes: a person has to see that the
  version was signed and made ready.
- Then Kyra says that it restarts in ten seconds and how many terminals that closes, with
  **Restart now** and **Later**. Enter does nothing and Esc is Later: it can come up while the person
  types. It counts only while it can be seen.
- With something at work in a lane there is no count. It does not begin by itself when that ends:
  the person restarts.
- **Later** keeps the new version, signed, beside the installed one. The mark of the version says it
  is ready and brings the pause back. The next time Kyra is opened it opens in the new version, with
  no question and no pause: closing Kyra was the person's own choice of the moment.
- An agent that worked after it saved is asked again before a restart from Kyra.

### The session service

- The service gains a version of its own, raised when a release changes what the service does or
  how the app talks to it. The app asks the running service for it; a service too old to answer
  counts as older than any.
- A release says which service version it carries. Every update restarts the service, also when that
  version does not change. A service left running goes on from the copy of the app that the update
  removed, and macOS can then stop recognizing it as the app the person gave access to their folders.
- Once the new version has opened, it restarts the service and opens again the terminals that were
  running, each in the folder it was in, with a shell. What ran in them ended and is not run again; what the agents learned was saved
  before. Lanes that had ended or were lost before stay as they were.
- An app that finds a service of another version outside an update keeps working with it and shows
  one notice, with a "Restart the session service" action that says it closes the terminals. It
  never refuses to open and never restarts the service by itself. The first version with this
  design meets a service with no version on every Mac: that counts as this case.

### When it fails

Every failure names its reason in the dialog (no network, a package that does not verify, no
identity to sign with, no permission to write where Kyra is installed) and leaves the installed
Kyra, its state and its terminals as they were. Nothing is retried without the person.

### Publishing

- CI builds the app for macOS on Apple Silicon with no identity, packs it, signs the package with
  the project's key and attaches to the release: the package, its signature, the notes in both
  languages and the service version.
- The private key lives in the repository's CI secrets only.

## Open implementation choices

- The names of files, commands, settings and messages, and where each piece lives.
- The format of what the release carries and of the signature, and the library that checks it. The
  framework's own updater may be used for the download and the check if it allows signing locally
  before the swap; otherwise the app does these steps itself.
- How a turn is interrupted for each recognized agent, proven for `claude` and `codex` before it
  is relied on. An agent whose interruption is not proven is listed and not interrupted.
- How the swap is done so that a crash between its steps leaves a working app.
- What watches the first opening of the new version and puts the earlier one back, and what
  counts as having opened well.
- Where the copy of Kyra's state is kept and when it is deleted.
