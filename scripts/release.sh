#!/usr/bin/env bash
# Publishes the version the files say, with its section of CHANGELOG.md: its tag and its release on GitHub.
#   scripts/release.sh          publishes it when this push changed it; CI runs it on each push to main, with the
#                               commit pushed in GITHUB_SHA and the one main was at before in BEFORE
#   scripts/release.sh --notes  prints the text it would publish, and fails when the version has none
# A version goes out by merging a pull request that changes the number (scripts/bump-version.sh).
set -euo pipefail

cd "$(dirname "$0")/.."
version_of() { sed -n 's/^  "version": "\(.*\)",$/\1/p'; }
version="$(version_of < apps/desktop/package.json)"
[ -n "$version" ] || { echo "release: cannot read the version in apps/desktop/package.json" >&2; exit 1; }
tag="v$version"

# The section between this version's heading and the next one.
section="$(awk -v heading="## $version" '$0 == heading { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md)"
[ -n "${section//[[:space:]]/}" ] || { echo "release: CHANGELOG.md has no text under '## $version'" >&2; exit 1; }
previous="$(awk -v heading="## $version" 'on && /^## / { print $2; exit } $0 == heading { on = 1 }' CHANGELOG.md)"

notes() {
  echo "Nothing to download yet: build it from source as the README says."
  printf '%s\n' "$section"
  if [ -n "$previous" ]; then
    printf '\nEvery change: https://github.com/%s/compare/v%s...%s\n' \
      "${GITHUB_REPOSITORY:-eduardoagreda/kyra-desktop}" "$previous" "$tag"
  fi
}

case "${1:-}" in
  --notes) notes; exit 0 ;;
  "") ;;
  *) echo "usage: $0 [--notes]" >&2; exit 64 ;;
esac

# Only the push that changed the version publishes it. If its checks failed, run them again: were a later push to
# publish it, the version would hold changes that are not its own.
was="$(git show "$BEFORE:apps/desktop/package.json" | version_of)"
if [ "$was" = "$version" ]; then
  echo "release: this push leaves the version at $version, nothing to publish"
  exit 0
fi

# Asked as a list, so that GitHub not answering is a failure and never "not published yet".
released="$(gh release list --limit 1000 --exclude-drafts --json tagName --jq '.[].tagName')"
if grep -qxF -- "$tag" <<<"$released"; then
  echo "release: $tag is published already"
  exit 0
fi
# GitHub publishes a tag it already has wherever it is, whatever commit it is given.
tagged="$(git rev-parse -q --verify "refs/tags/$tag^{commit}" || true)"
if [ -n "$tagged" ] && [ "$tagged" != "$GITHUB_SHA" ]; then
  echo "release: the tag $tag is already on another commit, $tagged" >&2
  exit 1
fi
notes | gh release create "$tag" --target "$GITHUB_SHA" --title "Kyra $version" --notes-file -
echo "release: $tag published"
