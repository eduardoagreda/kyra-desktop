# How a release is signed

A release carries the app built once for Apple Silicon, with no signing identity. So that Kyra can
later update itself from inside the app, that package is signed with a key of the project: what
does not verify against the public key is not the release's build. It also carries a `.deb` for
Ubuntu 24.04 or later on x86_64 and another on ARM, which are not signed, and an installer for Windows 11, not signed either.

## What a release carries

| File | What it is |
| --- | --- |
| `Kyra-<version>-macos-aarch64.app.tar.gz` | `Kyra.app`, signed ad hoc (no identity) |
| `Kyra-<version>-macos-aarch64.app.tar.gz.sig` | the signature of that package, in minisign's format, with the version bound into it |
| `update.json` | the version, the session service version, the macOS package's name and signature, and the notes in English and Spanish |
| `Kyra-<version>-linux-x86_64.deb` | Kyra for Ubuntu on x86_64, not signed |
| `Kyra-<version>-linux-aarch64.deb` | Kyra for Ubuntu on ARM, not signed |
| `Kyra_<version>_x64-setup.exe` | Kyra's installer for Windows 11, not signed, on trial |
| `Kyra_<version>_x64-setup.exe.sha256` | its SHA-256, for whoever downloads it to check |

A release carries what was built for every system or is not made.

This signature is not Apple's. It only says that the package is the one the release published.

The `.deb` files and the installer of Windows carry no signature of the project. What you can rely on is where they come from:
the release page of this repository, over HTTPS. CI builds them and publishes them as built.

## What CI does

On a push to `main` that changes the version, `.github/workflows/ci.yml` runs five jobs for the release:

1. `package` builds the macOS app and packs it. It has no secret.
2. `deb` builds the `.deb` of each processor, installs and removes it on a clean Ubuntu with
   `scripts/check-deb.sh`, and names it as the release does. It has no secret. It also runs on
   every pull request.
3. `windows` (`.github/workflows/windows-build.yml`) runs the tests of Windows, builds the installer, installs it on
   the runner, installs it again over a running Kyra, upgrades it through its windows and removes it
   (`scripts/try-installer.ps1`), and writes its SHA-256. It has no secret. It also runs on every pull request.
4. `sign` checks that both secrets are there, takes the macOS package, signs it with `tauri signer
   sign` and writes `update.json` with `scripts/update-manifest.sh`. It takes the two `.deb` and the
   installer of Windows as they are.
5. `release` creates the release with `scripts/release.sh --assets`, which gives it the seven
   files.

Beside them, `windows-git` (`.github/workflows/windows-git.yml`) installs Git on a Windows that has none, as the app
does. It downloads Git from the internet: it runs on every push and pull request, and the release does not wait for it.

A push that does not change the version builds, signs and publishes nothing.

Signing is apart from the build because the build runs the code of every dependency (install
scripts, Cargo build scripts, a shared cache), and any of it could take the key. `sign` installs
nothing of the project: it fetches only the Tauri CLI, checks that its bytes are the ones
`apps/desktop/pnpm-lock.yaml` names, and unpacks it without running any script. Only the step
that signs is given the key. This does not protect the package itself: what the build makes is
what gets signed.

## The keys

| Piece | Where it lives |
| --- | --- |
| Private key | the repository's Actions secret `KYRA_UPDATE_KEY`, and the key holder's own copy |
| Its password | the Actions secret `KYRA_UPDATE_KEY_PASSWORD`, and the key holder's password manager |
| Public key | committed as `apps/desktop/src-tauri/update.pub`, and embedded in the app when it is built |

The private key and its password are never committed, pasted into an issue or a log, or given to
an agent.

## Setting it up

**Do this before merging a new version.** The `release` job needs the `sign` job, and `sign`
fails without the two secrets, so nothing is published. If that happens, add the secrets and use
**Re-run failed jobs** on that same run: the app is not built again.

Only the maintainer who holds the key does this, by hand.

1. Generate the key pair. Give it a password when asked: an empty one is refused by CI.

   ```sh
   cd apps/desktop
   pnpm install
   pnpm tauri signer generate -w ~/.kyra-update.key
   ```

   This writes the private key to `~/.kyra-update.key` and the public key to
   `~/.kyra-update.key.pub`.

2. In the repository on GitHub, under Settings, Secrets and variables, Actions, create:
   - `KYRA_UPDATE_KEY`: the whole content of `~/.kyra-update.key` (the key itself, not its path).
   - `KYRA_UPDATE_KEY_PASSWORD`: its password.

3. Commit the public key:

   ```sh
   cp ~/.kyra-update.key.pub src-tauri/update.pub
   ```

4. Keep a copy of the private key and its password somewhere safe that is not this repository.
   Without them no later release can be signed with this key.

CI does not check that `update.pub` belongs to the secret key, so change the three together.

## Rotating the key

A Kyra that checks packages trusts the public key it was built with, and refuses a package signed
with any other. So the new public key has to reach people in a release signed with the old one.

1. Generate the new pair in another file, with its own password:
   `pnpm tauri signer generate -w ~/.kyra-update-new.key`. Before anything else, keep a copy of
   the new private key and its password somewhere safe that is not this repository.
2. Commit the new public key as `apps/desktop/src-tauri/update.pub`, and publish a version while
   the secrets still hold the **old** key.
3. Once that release is out, replace both secrets with the new key and its password. Every release
   from then on is signed with it.

Whoever skips the release of step 2 cannot verify the later ones, and has to build Kyra from
source once, as the README says. So leave that release as the latest for a while.

If the private key leaked, do the same without the wait, and say in the changelog of the release
of step 2 why it matters. If the key or its password is lost, step 2 is not possible: commit a new
public key, set the new secrets and tell people to build from source once.

## When signing or publishing fails

The files are given to GitHub as the release is created: it stays a draft until all are there, so
a failed upload publishes nothing. `release.sh` names the tag.

Use **Re-run failed jobs** on that run. It keeps what the earlier jobs made: after a failed `sign`
it signs the package already built, after a failed `release` it publishes the files already
signed. **Re-run all jobs** builds and signs them again, and on a release that is already there it
replaces its files with the new ones, so use it only when the built files are gone.

On a release that exists, the files are uploaded only when its tag is on the commit of that run.
Otherwise the job fails and says they were not attached.

## The format of the keys and signatures

Read from `tauri signer` with a throwaway key: `generate -w <path>` writes the public key to
`<path>.pub`, and both the `.pub` and the `.sig` file are minisign's text in base64. The signature
is pre-hashed, and `sign --app-version` writes a trusted comment, which the signature covers, of
three fields separated by tabs: `timestamp:<seconds>`, `file:<the package's name>` and
`version:<version>`. Read from `@tauri-apps/cli` 2.13.1.

## How Kyra checks a package

The public key is embedded in the app: `PROJECT_KEY` in
`apps/desktop/src-tauri/src/update/download.rs` reads `update.pub` when the app is built.

When the person chooses "Update", Kyra reads the `update.json` of the release of that version and
downloads its package into `update/download` of its data folder. Nothing of `update.json` is
trusted as it comes: the package's name must be a bare file name, the version must be newer than
the one that runs, and the signature must be one the embedded key can check. Otherwise the package
is not asked for.

The package arrives under another name, `~partial`, and gets its own only once it has verified: the
bytes on disk, synced, against the public key, with that same version and that same file name in
what was signed, so that neither the package of an earlier release nor another file of the same one
is taken for it. A package over 200 MiB, cut short or that does not verify is removed. What an
earlier download left goes only after the new package has its name. The whole download is given 10
minutes. Which check refused a package is printed to the app's standard error; the dialog has one
sentence for all of them.

Every update restarts the session service at the first opening of the new version, whatever
service version `update.json` states: a service left running would go on from a copy of the app
that is no longer installed.

The package of an update that was not completed stays there, also when Kyra closes. "Update" reads
`update.json` again and checks that package against it as if it had just arrived: when it verifies
it is not downloaded again, and when it is damaged, cut or of another version it is.

A package that is already here when the install starts is verified again before it is unpacked,
and downloaded again when it no longer verifies.

The download runs while the agents keep working. Once the package is here, Kyra goes through the
agents in the lanes (see the design), gets the new version ready, pauses, and then swaps and ends.
A dialog shows the steps and
can be hidden; a failure of any of them brings it back, says why and leaves Kyra as it was. One
download or install runs at a time.

## How Kyra updates on Windows

Kyra downloads and installs nothing on Windows. The notice of a new version has "Download", which opens the page of the
release. The person downloads the installer and runs it. Before it changes a file, the installer says that open
terminals will close, asks Kyra and then its session service to end, so that they save, waits, and ends what is left
(`apps/desktop/src-tauri/windows/hooks.nsh`, `crates/kyra-os/src/installer`). It ends only Kyra's programs that run
from the folder it changes. When one cannot be ended, or a program cannot be written over, it changes nothing and
says so. When its own helper does not run, it cannot tell whether Kyra does and does not ask: whether the programs can
be written over decides.

Removing Kyra tries for 10 s more to delete what of its files, or its folder, something else has open at that moment,
as Windows' Explorer does. A file that is not Kyra's stays, and so does the folder with it. What is still held after
the 10 s stays, with Kyra already out of Windows' list of programs: the text at the end names it, for the person to
delete once nothing uses it. Silent, with `/S`, no text is shown and the exit code does not tell, as the uninstaller works
from a copy of itself, `Un.exe`, and its first process ends at once. To know, wait until no `Un.exe` runs and look for
`kyra-desktop.exe`, `kyra-sessiond.exe` and `uninstall.exe` in the program's folder, and for the folder itself. An
installer started while a removal still tries waits for it, so that the new Kyra is not deleted.

When something else has that copy of the uninstaller open as it starts, as an antivirus may, the uninstaller shows "NSIS
Error: Error launching installer" and changes nothing. That is NSIS's own limit: opening it again removes Kyra.

Over an older version, the installer chooses beforehand not to uninstall it first, so that its shortcuts and its pin
to the taskbar stay. A person who chooses to uninstall first is not told that Kyra was removed: that text, which says
where what Kyra kept is, is only for removing Kyra, also with "Uninstall Kyra" over the same version.

## How Kyra updates on Linux

Kyra downloads and installs nothing on Linux. It tells that there is a newer version, with its
changes, as on a Mac.

- **Installed from its `.deb`** (dpkg lists the program that runs among the files of `kyra`), the
  notice has "Download", which opens the page of that release in the browser. The person downloads
  the `.deb` of their processor, installs it with `sudo apt install ./<file>`, closes Kyra and opens it again.
  The terminals stay open meanwhile. If the session service that holds them is of another version
  than the new Kyra expects, Kyra says so and asks before restarting it. With the same version, the service goes on as it was.
- **On Arch, or built from source,** the notice only says there is a new version. It is built again
  the way it was installed.

## What the person sees

- **A newer version.** Kyra asks for one when it starts, when the network comes back and when its window
  comes to the front, at most once an hour, unless the check is off in Settings, where it can also be asked for. The dialog shows both versions and the notes of every
  version in between; closing it decides nothing, and the version stays named in Settings and at
  the foot of the lane list.
- **Test versions,** only with "Include test versions" on in Settings (`prereleases`, off by default). Kyra then also
  asks GitHub for the list of releases and offers the newest pre-release, `x.y.z-rc.<n>`, when it is newer than the
  one that runs and than the latest release. It installs none, since they carry no signed package: from a `.deb`, the
  notice has "Download". On a Mac, a release Kyra can install is offered before any pre-release. The list is of every
  pull request, so the newest may not hold what an earlier one tried. Whoever turns it off keeps the version they
  have until a newer release.
- **Update**, offered only on a computer Kyra can install on (macOS on Apple Silicon). Elsewhere the
  dialog says Kyra cannot install the version by itself, except on a Kyra installed from its `.deb`
  (see [How Kyra updates on Linux](#how-kyra-updates-on-linux)). What follows, from the progress on, is only where Kyra can
  install.
- **The progress** of four steps: download (its check included), save what was learned, sign and get
  ready. Each one stays on screen for a moment, however fast it goes. It is a card at the bottom right that leaves Kyra free. Hiding it leaves a notice that
  brings it back; the update goes on. It also comes back by itself once the agents have saved.
- **The agents.** While some are working, the person chooses to wait for them or to stop them. Then
  each recognized agent is asked to save what it learned, with a request that can be edited in
  Settings. The card shows how each one is doing, and names one that could not be asked, which the
  person can go on without. The new version is got ready once they have. Settings shows that request only on a
  computer Kyra can install on.
- **The pause.** With the new version ready, Kyra says that it will restart in ten seconds and how
  many terminals that closes, with "Restart now" and "Later". The count stops while the pause cannot
  be seen. With a program or a working agent in a lane there is no count, and none starts by itself
  afterwards: Kyra waits for the person. After "Later" the mark at the foot of the lane list says the
  version is ready and brings the pause back; closing Kyra and opening it again opens the new version,
  with no question. An agent that worked since it saved is asked again before a restart from Kyra.
- **The lanes.** The restart ends what runs in the terminals. The new version opens again the lanes
  that were running, each in the folder it was in, with a shell: a command a lane was opened to run is
  not run again. A lane that had ended or was lost before stays as it was. A conversation with an agent is not resumed by itself.
- **A failure** says which step ended and why, in a sentence, and that Kyra is as it was. "Update"
  starts over.
- **Report this failure** opens a new issue of the repository in the browser, already written; the
  person reads it and sends it. Nothing is sent from Kyra. In what the program said, a home folder
  is written `~`, so the user name in its path never shows, and the name of a signing identity is
  left out. Elsewhere the person's user name is replaced by `<user>`, however short it is,
  unless it is a common word such as `admin` or `user`.
- **An update that was undone** is said once by the version put back.

## What was measured about signing on the Mac

With 0.2.9, on a Mac whose installed Kyra (0.2.8) is signed with an Apple Development identity:

- A bundle built with no identity (ad hoc) and signed again with the installed app's identity
  (`codesign --force --options runtime`, the session service first, then the bundle) passes
  `codesign --verify --strict --deep` and has the same designated requirement as the installed
  app. Signing takes about 0.2 s.
- That copy, opened from a scratch folder with data and a session service of its own, starts,
  runs a terminal and an agent in it, and macOS asks for no permission again.

- A copy signed ad hoc, and one signed with a self-signed identity, each opened beside the
  installed app, were asked for the Documents folder again and again, after access was given too.
  That says nothing about those signatures: macOS keeps one permission record per bundle
  identifier together with the signature it was given to, and its log shows the record of
  `dev.kyra.desktop` failing to match in both directions (`-67050`), the installed app against
  the copy's certificate and the copy against the installed app's. Two apps with one identifier
  and different signatures, both in use, undo each other's permission. Never run a test copy
  signed differently under the installed app's identifier.

## Which identity signs an update on a Mac

An update is signed on the Mac with the identity that signed the installed app: an identity of an
Apple account of the person's own (an Apple Development certificate, for example). Nothing is
tied to one shared developer account. A Mac with no such identity, whose Kyra is signed ad hoc,
gets a self-signed identity that Kyra makes on that Mac, kept in a keychain of Kyra's own and not
in the person's, and its updates are signed with it.

Measured: the 0.2.9 build under a bundle identifier of its own, signed with a
self-signed identity, opens; macOS asks for the Documents folder once and not again in that run.
Replaced in place by another version (0.2.8) with the same identifier and the same identity, it
opens and is not asked again: the permission follows the identifier and the certificate, not the
code.

### Kyra's own identity

Kyra signs with the identity that signed the installed app. When that is one of the person's and it
is no longer in the keychain, nothing is signed with another one. An installed app signed ad hoc,
or with Kyra's own identity, is signed with Kyra's own.

It lives in the `signing` folder of Kyra's data folder (`$KYRA_HOME`, else
`~/Library/Application Support/Kyra`), which only the person's user can open:

| File | What it is |
| --- | --- |
| `signing.keychain-db` | a keychain that holds the key; it is among the ones macOS searches only while Kyra signs with it (a Kyra that is ended while it signs leaves it there until the next signing). When the list of searched keychains cannot be read, it is not written and nothing is signed |
| `password` | the keychain's password, random, readable by the person's user alone |
| `certificate.pem` | the certificate, self-signed, `Kyra Local Signing`, valid for twenty years |

One signing at a time uses the folder: a Kyra waits up to 2 minutes for another one that is
signing, and then stops as busy.

A new identity is made when one of the three is missing, the certificate has expired, or what is
there cannot sign: the password does not open the keychain, or the keychain does not hold the
certificate with its key. A check that could not be run changes nothing, and the update stops with
its reason.

**What the key is worth.** It signs nothing another Mac trusts, and it publishes no update: that
takes the project's key. On this Mac, whoever can read the folder can sign a program that macOS
takes for Kyra, with the permissions Kyra was given. A program that can do that already runs as the
person's user. Kyra gives the password to `security` as an argument, so while Kyra uses it, it can be
read in the list of processes by whoever can see that list; alone it opens nothing, since the
keychain is in a folder only the person's user can read.

**To start over,** delete the `signing` folder. Kyra makes a new identity at the next update, and
macOS asks for its permissions once more.

None of this applies to Linux, where Kyra signs and installs nothing (see [How Kyra updates on
Linux](#how-kyra-updates-on-linux)), or to Windows, which is decided apart.

## The version that is ready

Once the agents have saved, the package is unpacked beside the installed app, signed and verified,
and `update/ready.json` of Kyra's data folder notes it. Nothing of the installed Kyra changes. It is
put in place by the restart, or at the next start of Kyra before any window opens. The note is
taken before the new version is put in place, so one that cannot be is tried once, and Kyra opens
as it was. While that goes on it is `ready.trying.json`: a Kyra that finds it was ended half way,
removes what was unpacked and says that the version was not installed. A version that is no longer newer than the one that runs, that was made ready for another
installed app, or whose signature no longer verifies or is not the one Kyra made is not put in place. When Kyra was opening, it
says once that the version was not installed.

## What an update keeps, and how the app is swapped

Before the swap, the files a new version may rewrite are copied, with their modes, into
`update/state` of Kyra's data folder: `preferences.json`, `worktrees.json` and `lost.json` of the
app's config folder, and `sessions.json` and `reviewed.json` of the data folder. A file that is not
there is noted by its absence, so going back removes the one the new version made.

The package is unpacked into a folder beside the installed app, so on the same volume. Before
anything is extracted it is listed, and it is refused when an entry is not inside `Kyra.app`, a
link leaves it, or an entry is neither a file, a folder nor a link. The swap is two renames:
`Kyra.app` becomes `Kyra.app.previous`, and the new one becomes `Kyra.app`. When the folder cannot
be written, nothing is moved; when the second rename fails, the first is undone. A leftover
`Kyra.app.previous` is removed only when `update/pending.json` does not exist, and then the swap
also clears the other things earlier updates left beside the app: `Kyra.app.undone`, the
`.kyra-discard-*` entries (those of another Kyra or watcher that is still running stay) and the
`.kyra-unpack-*` folders of processes that are gone.

## The first opening, and going back

Installing keeps the state, starts a watcher and then swaps the app; Kyra ends after that. The
watcher is `update/watch.sh`, run in a process group of its own, so it outlives Kyra. It waits for
that Kyra to end (only while that process number is still that Kyra's), opens the installed app and gives it 60 seconds to say that it opened, which the
new version does once it has listed the lanes and drawn them.

| Found by the watcher | What it does |
| --- | --- |
| the new version said it opened | removes `Kyra.app.previous`, the copy of the state and `pending.json` |
| it did not, after 60 seconds | ends the new app, puts the earlier one and its state back, writes `undone.json` and opens it |
| the swap was never made, or was cut between its two renames (a new app that is gone from where it was unpacked proves no swap unless the app that was installed is at `Kyra.app.previous`) | puts the earlier app where it belongs, leaves the state alone, writes `undone.json` and opens it. When the new app is gone and nothing proves the swap, the copy of the state is kept as `update/state.unrestored-<n>` |

When an app cannot be moved while undoing, the watcher opens what is installed, keeps the earlier
app and the copy of the state, and says why in `update/watch.log`. The log is added to; past 1 MiB
it is renamed `update/watch.log.old`, in place of the one renamed before.

The version put back says once that the update was undone and why, and does not open the dialog of
that version by itself again. The new version restarts the session service after it
said it opened, so an update that is undone never closes a terminal. For the same reason
`sessions.json` is not put back while the service that ran before the update still runs: the list
is that service's own. A service the new version started is stopped first.

**One at a time.** `update/lock` is held by whoever installs and then by the watcher, so a second
install is refused while an update is under way.

**When the watcher is lost,** to a power cut or because it was killed, nothing starts it again,
with one exception: the next opening of the new version. What Kyra does when it starts and nothing
holds the lock:

| What runs | What is left | What Kyra does |
| --- | --- | --- |
| the new version | a pending update | once it has drawn: takes it as opened and starts the watcher to remove what was kept. While an undo had begun (`undoing`), nothing |
| an earlier one | a swap that was made (`pending.json`; or a new app no longer where it was unpacked, with the app that was installed now at `Kyra.app.previous`), or an undo that had begun | before the window opens, puts the state back and says the update was undone. A state that cannot be put back stays in `update/state`, and it says that |
| an earlier one | a swap that was not made (`pending.next.json`) | clears it, leaves the state alone and says the new version was not installed. When the new app is gone from where it was unpacked, the copy of the state is kept as `update/state.unrestored-<n>` |
| an earlier one | a new version that had said it opened | clears it and says nothing |

A state that cannot be put back leaves the update pending: the cause is written to
`update/restore-failed` and `update/watch.log`, it is said once and it is tried again at each start
of the earlier version. A late restore replaces what was written since, so the files that differ
from the kept copy are first copied to `update/replaced-<n>`: one folder for that update, however
often it is tried, and nothing is copied over what is kept there: what a file holds by a later try is
kept beside it, as `<name>.2`, `<name>.3`, with the mode of the file it was read from. While it is pending this way, the new version, put there
again, restarts nothing and removes nothing.

So after a power cut, open Kyra. If it does not open and `Kyra.app.previous` is beside it, the new
version is in place and cannot run: delete `Kyra.app`, rename `Kyra.app.previous` to `Kyra.app` and
open that. It puts its state back and says so. If there is no `Kyra.app`, only the renaming is
needed.

The watcher itself can be run again by hand with the same arguments, after it was killed at any
point. An undo that began ends as one, and what it had put back is not put back again.

The next install clears what an earlier update left before it keeps the state again, and replaces
the copy in `update/state`. A copy that could not be put back is moved to
`update/state.unrestored-<n>` first, and stays there.

The script's cases are in `apps/desktop/scripts/update-watch.test.sh`, which `cargo test` runs on
macOS.

## Read back of a real release

_Not done yet: to be filled in after the first release that carries these files._
