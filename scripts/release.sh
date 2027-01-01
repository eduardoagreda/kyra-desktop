#!/usr/bin/env bash
# Publishes the version the files say, with its section of CHANGELOG.md: its tag and its release on GitHub.
#   scripts/release.sh                 publishes it when this push changed it; CI runs it on each push to main, with
#                                      the commit pushed in GITHUB_SHA and the one main was at before in BEFORE
#   scripts/release.sh --assets <dir>  the same, and attaches to the release every file in <dir>, which has to hold
#                                      what was built for every system; when the release of this commit is there
#                                      already, it uploads them over the ones it has, and when the release there is not
#                                      known to be of this commit, it fails
#   scripts/release.sh --changed       exits 0 when this push changed the version, 1 when it did not and 2 when it
#                                      cannot tell; it reads BEFORE
#   scripts/release.sh --notes         prints the text it would publish, and fails when the version has none
# A version goes out by merging a pull request that changes the number (scripts/bump-version.sh).
set -euo pipefail

usage() { echo "usage: $0 [--assets <dir> | --changed | --notes]" >&2; exit 64; }
mode="${1:-}"
assets=
# The folder is the caller's, so it is resolved before moving to the repository.
case "$mode" in
  "" | --changed | --notes) [ $# -le 1 ] || usage ;;
  --assets)
    [ $# -eq 2 ] || usage
    assets="$(cd "$2" 2>/dev/null && pwd)" || { echo "release: there is no folder $2" >&2; exit 1; }
    [ -n "$(ls "$assets")" ] || { echo "release: there are no files in $2" >&2; exit 1; }
    ;;
  *) usage ;;
esac
# With --changed, 1 is an answer, so not being able to give one is 2.
failed=1
[ "$mode" != --changed ] || failed=2

cd "$(dirname "$0")/.."
version_of() { sed -n 's/^  "version": "\(.*\)",$/\1/p'; }
version="$(version_of < apps/desktop/package.json)"
[ -n "$version" ] || { echo "release: cannot read the version in apps/desktop/package.json" >&2; exit "$failed"; }
tag="v$version"

# What main held before this push.
version_before() {
  git show "$BEFORE:apps/desktop/package.json" | version_of
}

if [ "$mode" = --changed ]; then
  was="$(version_before)" || { echo "release: cannot read what main held before, $BEFORE" >&2; exit 2; }
  [ "$was" != "$version" ]
  exit
fi

# The section between this version's heading and the next one.
section="$(awk -v heading="## $version" '$0 == heading { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md)"
[ -n "${section//[[:space:]]/}" ] || { echo "release: CHANGELOG.md has no text under '## $version'" >&2; exit 1; }
previous="$(awk -v heading="## $version" 'on && /^## / { print $2; exit } $0 == heading { on = 1 }' CHANGELOG.md)"

notes() {
  if [ -n "$assets" ]; then
    echo "To install on Ubuntu, take the .deb for your computer. The macOS package is for Kyra to update itself: to install Kyra the first time on a Mac, build it from source as the README says. On Windows 11, take the x64-setup.exe: it is a trial, and the README says what Windows warns when you open it and how to check the download."
  else
    echo "Nothing to download yet: build it from source as the README says."
  fi
  printf '%s\n' "$section"
  if [ -n "$previous" ]; then
    printf '\nEvery change: https://github.com/%s/compare/v%s...%s\n' \
      "${GITHUB_REPOSITORY:-eduardoagreda/kyra-desktop}" "$previous" "$tag"
  fi
}

[ "$mode" != --notes ] || { notes; exit 0; }

# Only the push that changed the version publishes it. If its checks failed, run them again: were a later push to
# publish it, the version would hold changes that are not its own.
was="$(version_before)"
if [ "$was" = "$version" ]; then
  echo "release: this push leaves the version at $version, nothing to publish"
  exit 0
fi

# A release carries what was built for every system or is not made.
if [ -n "$assets" ]; then
  missing=
  for file in "Kyra-$version-macos-aarch64.app.tar.gz" "Kyra-$version-macos-aarch64.app.tar.gz.sig" update.json \
    "Kyra-$version-linux-x86_64.deb" "Kyra-$version-linux-aarch64.deb" \
    "Kyra_${version}_x64-setup.exe" "Kyra_${version}_x64-setup.exe.sha256"; do
    [ -f "$assets/$file" ] || { echo "release: there is no file $file in $assets" >&2; missing=yes; }
  done
  [ -z "$missing" ] || exit 1
fi

# Asked as a list, so that GitHub not answering is a failure and never "not published yet".
released="$(gh release list --limit 1000 --exclude-drafts --json tagName --jq '.[].tagName')"
published=
! grep -qxF -- "$tag" <<<"$released" || published=yes
# GitHub publishes a tag it already has wherever it is, whatever commit it is given.
tagged="$(git rev-parse -q --verify "refs/tags/$tag^{commit}" || true)"
if [ -n "$published" ]; then
  if [ -n "$assets" ]; then
    # Only the release of this same commit takes its files: another one holds another build.
    if [ "$tagged" != "$GITHUB_SHA" ]; then
      where="is not in this clone"
      [ -z "$tagged" ] || where="is on another commit, $tagged"
      echo "release: the files were NOT attached to $tag: its tag $where" >&2
      exit 1
    fi
    if ! gh release upload "$tag" "$assets"/* --clobber; then
      echo "release: $tag is published and its files could not all be uploaded: run this job again" >&2
      exit 1
    fi
  fi
  echo "release: $tag is published already"
  exit 0
fi
if [ -n "$tagged" ] && [ "$tagged" != "$GITHUB_SHA" ]; then
  echo "release: the tag $tag is already on another commit, $tagged" >&2
  exit 1
fi
# Given its files as it is created, the release is a draft until they are all there, never public without them.
files=()
[ -z "$assets" ] || files=("$assets"/*)
if ! notes | gh release create "$tag" ${files[@]+"${files[@]}"} --target "$GITHUB_SHA" --title "Kyra $version" --notes-file -; then
  echo "release: $tag was not published: run this job again" >&2
  exit 1
fi
echo "release: $tag published"
