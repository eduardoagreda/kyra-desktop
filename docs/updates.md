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

## Not confirmed yet

Check both in the first real key and release:

- that `tauri signer generate -w <path>` writes the public key to `<path>.pub`;
- how the content of the `.sig` file (and of the `.pub` file) is encoded: minisign's text as it
  is, or that text in base64. Whatever verifies a package has to decode it.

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
| `signing.keychain-db` | a keychain that holds the key, and is not among the ones macOS searches |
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

## Read back of a real release

_Not done yet: to be filled in after the first release that carries these files._
