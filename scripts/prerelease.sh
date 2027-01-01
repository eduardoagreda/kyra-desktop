#!/usr/bin/env bash
# Publishes what CI built of a pull request as a pre-release, for others to try.
#   scripts/prerelease.sh --version <n>      prints the version of build number <n>: the one the files say, or its next
#                                            patch when that one is released already, and -rc.<n>
#   scripts/prerelease.sh --deb <file.deb>   writes the package's version as Debian orders it, before the final one
#   scripts/prerelease.sh --publish <dir>    creates the pre-release with the two .deb, the installer of Windows and its
#                                            .sha256 in <dir>, which may hold nothing else; run again for the same
#                                            build, it replaces them. It reads GITHUB_SHA, HEAD_SHA and PR, which may
#                                            be empty
set -euo pipefail

usage() { echo "usage: $0 --version <n> | --deb <file.deb> | --publish <dir>" >&2; exit 64; }
[ $# -eq 2 ] || usage

next_version() { # build number
  [[ "$1" =~ ^[0-9]+$ ]] || usage
  cd "$(dirname "$0")/.."
  local version
  version="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' apps/desktop/package.json)"
  [[ "$version" =~ ^([0-9]+\.[0-9]+)\.([0-9]+)$ ]] || { echo "prerelease: '$version' is not x.y.z" >&2; exit 1; }
  if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    version="${BASH_REMATCH[1]}.$((BASH_REMATCH[2] + 1))"
  fi
  echo "$version-rc.$1"
}

order_deb() { # file
  local tree
  tree="$(mktemp -d)"
  dpkg-deb -R "$1" "$tree"
  sed -i '/^Version: /s/-/~/' "$tree/DEBIAN/control"
  dpkg-deb --root-owner-group -Zgzip -b "$tree" "$1"
  rm -rf "$tree"
}

publish() { # folder
  local first version tag released arch setup
  first="$(cd "$1" && ls Kyra-*-linux-x86_64.deb)" || { echo "prerelease: there is no x86_64 package in $1" >&2; exit 1; }
  version="${first#Kyra-}"
  version="${version%-linux-x86_64.deb}"
  # The build runs the pull request's code, so the names it left are checked before they reach GitHub.
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]] || { echo "prerelease: '$version' is not x.y.z-rc.n" >&2; exit 1; }
  local files=()
  for arch in x86_64 aarch64; do
    files+=("$1/Kyra-$version-linux-$arch.deb")
    [ -f "$1/Kyra-$version-linux-$arch.deb" ] || { echo "prerelease: there is no $arch package in $1" >&2; exit 1; }
  done
  for setup in "Kyra_${version}_x64-setup.exe" "Kyra_${version}_x64-setup.exe.sha256"; do
    files+=("$1/$setup")
    [ -f "$1/$setup" ] || { echo "prerelease: there is no $setup in $1" >&2; exit 1; }
  done
  [ "$(ls -A "$1" | wc -l)" -eq 4 ] || { echo "prerelease: there is something else in $1" >&2; exit 1; }

  tag="v$version"
  # Asked as a list, so that GitHub not answering is a failure and never "not published yet".
  released="$(gh release list --limit 1000 --json tagName --jq '.[].tagName')"
  if grep -qxF -- "$tag" <<<"$released"; then
    gh release upload "$tag" "${files[@]}" --clobber
  else
    notes | gh release create "$tag" "${files[@]}" --prerelease --latest=false --target "$GITHUB_SHA" \
      --title "Kyra $version${PR:+ (#$PR)}" --notes-file -
  fi
  echo "https://github.com/$GITHUB_REPOSITORY/releases/tag/$tag"
}

notes() {
  local site="https://github.com/$GITHUB_REPOSITORY"
  echo "**A build to try, not a finished version.** It was made from a change that is still being reviewed."
  echo
  [ -z "${PR:-}" ] || echo "- What it tries: $site/pull/$PR"
  echo "- Built from: $site/commit/$HEAD_SHA (the source code attached below is that of \`main\`, not of this build)"
  cat <<'MD'

On Ubuntu 24.04 or later, download the `.deb` of your computer's processor, `x86_64` (Intel or AMD) or `aarch64` (ARM),
and in the folder where it is:

```sh
sudo apt install ./Kyra-*-linux-*.deb
```

On Windows 11, download the `x64-setup.exe`. It is a trial and it is not signed: when Windows says it protected your PC,
choose "More info" and "Run anyway". To check the download first, in PowerShell where it is, this prints a number that has
to be the one in the `.sha256` beside it (capital letters do not matter):

```powershell
(Get-FileHash .\Kyra_*_x64-setup.exe).Hash
```

When you report a problem, say this version, your system and its version, what you did, what you expected and what
happened.
MD
}

case "$1" in
  --version) next_version "$2" ;;
  --deb) order_deb "$2" ;;
  --publish) publish "$2" ;;
  *) usage ;;
esac
