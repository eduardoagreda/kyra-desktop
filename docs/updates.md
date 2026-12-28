# How a release is signed

A release carries the app built once for Apple Silicon, with no signing identity. So that Kyra can
later update itself from inside the app, the package is signed with a key of the project: what
does not verify against the public key is not the release's build.

## What a release carries

| File | What it is |
| --- | --- |
| `Kyra-<version>-macos-aarch64.app.tar.gz` | `Kyra.app`, signed ad hoc (no identity) |
| `Kyra-<version>-macos-aarch64.app.tar.gz.sig` | the signature of that package, in minisign's format, with the version bound into it |
| `update.json` | the version, the session service version, the package's name and signature, and the notes in English and Spanish |

This signature is not Apple's. It only says that the package is the one the release published.

## What CI does

On a push to `main` that changes the version, `.github/workflows/ci.yml` runs three jobs:

1. `package` builds the app and packs it. It has no secret.
2. `sign` checks that both secrets are there, takes that package, signs it with `tauri signer
   sign` and writes `update.json` with `scripts/update-manifest.sh`.
3. `release` creates the release with `scripts/release.sh --assets`, which gives it the three
   files.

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
| Public key | committed as `apps/desktop/src-tauri/update.pub` |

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
`<path>.pub`, and both the `.pub` and the `.sig` file are minisign's text in base64. `sign
--app-version` puts `version:<version>` in the trusted comment, which the signature covers.

## How Kyra checks a package

The public key is embedded in the app (`PROJECT_KEY` in
`apps/desktop/src-tauri/src/update/download.rs`). **While it is `None`, Kyra downloads nothing and
says that this build cannot check an update.** So committing `update.pub` also takes changing that
one line to `Some(include_str!("../../update.pub"))`.

When the person chooses "Update", Kyra reads the `update.json` of the release of that version and
downloads its package into `update/download` of its data folder. Nothing of `update.json` is
trusted: the package's name must be a bare file name, the version must be newer than the one that
runs, and the package must verify against the public key with that same version in what was signed,
so that the package of an earlier release is not taken for a new one. A package over 200 MiB, cut
short or that does not verify leaves no file.

The download runs while the agents keep working. Once the package is here, Kyra goes through the
agents in the lanes (see the design), and then signs, swaps and ends. A dialog shows the steps and
can be hidden; a failure of any of them brings it back, says why and leaves Kyra as it was. One
download or install runs at a time.

## What the person sees

- **A newer version.** Kyra asks for one when it starts and once a day, unless the check is off in
  Settings, where it can also be asked for. The dialog shows both versions and the notes of every
  version in between; closing it decides nothing, and the version stays named in Settings and at
  the foot of the lane list.
- **Update**, offered only on a computer Kyra can install on (macOS on Apple Silicon). Elsewhere the
  dialog says Kyra cannot install the version by itself.
- **The progress** of four steps: download, check, sign and install. Hiding it leaves a notice that
  brings it back; the update goes on.
- **The agents.** While some are working, the person chooses to wait for them or to stop them. Then
  each recognized agent is asked to save what it learned, with a request that can be edited in
  Settings. The install starts once they have.
- **A failure** says which step ended and why, in a sentence, and that Kyra is as it was. "Update"
  starts over.
- **Report this failure** opens a new issue of the repository in the browser, already written; the
  person reads it and sends it. Nothing is sent from Kyra. What the program said goes in it without
  the home folder's name (written `~`), without the person's user name and without the name of a
  signing identity.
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
| `signing.keychain-db` | a keychain that holds the key; it is among the ones macOS searches only while Kyra signs with it (a Kyra that is ended while it signs leaves it there until the next signing) |
| `password` | the keychain's password, random, readable by the person's user alone |
| `certificate.pem` | the certificate, self-signed, `Kyra Local Signing`, valid for twenty years |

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

None of this applies to Linux or Windows: how an update is installed there is decided and tried
apart.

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
`Kyra.app.previous` is removed only when `update/pending.json` does not exist.

## The first opening, and going back

Installing keeps the state, starts a watcher and then swaps the app; Kyra ends after that. The
watcher is `update/watch.sh`, run in a process group of its own, so it outlives Kyra. It waits for
that Kyra to end, opens the installed app and gives it 60 seconds to say that it opened, which the
new version does once it has listed the lanes and drawn them.

| Found by the watcher | What it does |
| --- | --- |
| the new version said it opened | removes `Kyra.app.previous`, the copy of the state and `pending.json` |
| it did not, after 60 seconds | ends the new app, puts the earlier one and its state back, writes `undone.json` and opens it |
| the swap was never made, or was cut between its two renames | puts the earlier app where it belongs, leaves the state alone, writes `undone.json` and opens it |

The version put back says once that the update was undone and why, and does not open the dialog of
that version by itself again. A new version that restarts the session service does so after it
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
| an earlier one | a swap that was made (`pending.json`), or an undo that had begun | before the window opens, puts the state back and says the update was undone. A state that cannot be put back stays in `update/state`, and it says that |
| an earlier one | a swap that was not made (`pending.next.json`) | clears it, leaves the state alone and says the new version was not installed |
| an earlier one | a new version that had said it opened | clears it and says nothing |

So after a power cut, open Kyra. If it does not open and `Kyra.app.previous` is beside it, the new
version is in place and cannot run: delete `Kyra.app`, rename `Kyra.app.previous` to `Kyra.app` and
open that. It puts its state back and says so. If there is no `Kyra.app`, only the renaming is
needed.

The watcher itself can be run again by hand with the same arguments, after it was killed at any
point. An undo that began ends as one, and what it had put back is not put back again.

The next install clears what an earlier update left before it keeps the state again, and replaces
the copy in `update/state`, one that could not be put back included: take those files out first.

The script's cases are in `apps/desktop/scripts/update-watch.test.sh`, which `cargo test` runs on
macOS.

## Read back of a real release

_Not done yet: to be filled in after the first release that carries these files._
