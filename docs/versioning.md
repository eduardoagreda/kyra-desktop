# How versions are numbered

A version of Kyra is three numbers, `major.minor.patch`. The number that changes says what kind of
change the version holds, so that a person offered an update can tell from the number alone what
to expect.

| Number | It changes when | Example |
| --- | --- | --- |
| Major (`X.0.0`) | The app is redesigned, or its architecture changes | A new way of laying out the workspace |
| Minor (`x.Y.0`) | There is a new feature, or Kyra needs a newer system than before | Updating from inside the app |
| Patch (`x.y.Z`) | Something is fixed: a bug, a security problem, stability | A crash under load |

A version takes the highest number its changes call for: one new feature among ten fixes is a
minor version. When a number changes, those to its right go back to zero.

## What follows from the number

- A patch adds nothing to learn. It can be taken without reading its notes.
- A minor or a major version shows "What's new" the first time Kyra opens after it, with the notes
  of every version since the one last seen. A patch shows nothing by itself; its notes are in the
  changelog and in the update dialog.
- A version that needs a newer system says so first in its notes, and the last version that runs
  on the older system is named there.

## Before 1.0.0

While the first number is zero, Kyra is in beta: a minor version may still change how something
works. Such a change is said first in the version's notes.

Versions up to 0.2.9 were numbered before these rules, and several of them added features as
patches. They keep their numbers.

## Setting the number

A release that changes `kyra-sessiond`, or what it and the app say to each other, raises `SERVICE_VERSION` in
`crates/kyra-protocol/src/lib.rs`. On Linux the service outlives an update, and that number is all that tells Kyra to
restart it.

`scripts/bump-version.sh <x.y.z>` writes the version in every file that carries it. The version
needs its section in `CHANGELOG.md` and `CHANGELOG.es.md` first. The tag and the release are made
by CI when the change of version reaches `main`; see [How a release is signed](updates.md).

## Pre-releases

Every build of a pull request that passes CI is published as a pre-release, for people to try it before it is merged:
`x.y.z-rc.<n>`. `x.y.z` is the version the pull request sets, or the next patch when it sets none, and `<n>` is the
number of the CI run, so it always grows and is not repeated. It does not start at 1, and builds of different pull
requests take numbers of the same count: the name of the pre-release says which pull request it is of.

- A pre-release is older than its final version, for Kyra and for `apt`: whoever tried `0.7.2-rc.30` is told of `0.7.2`
  and installs it over. Inside the `.deb` it is written `0.7.2~rc.30`, since Debian orders `0.7.2-rc.30` after `0.7.2`.
- GitHub never gives it as the latest release, so no Kyra offers it as an update.
- It carries the two `.deb` and the installer of Windows with its SHA-256, unsigned, and nothing for macOS.
- Nobody commits its number. `ci.yml` writes it while it builds, with no permission to publish, and
  `.github/workflows/prerelease.yml` publishes what was built without running any of the pull request's code. That
  workflow runs as it is on `main`, so a change to it is not tried by its own pull request.
- A pull request from a fork is built and not published.
