#!/usr/bin/env bash
# Publishes the version the files say, with its section of CHANGELOG.md: its tag and its release on GitHub.
#   scripts/release.sh          publishes it, unless it is published already; CI runs it on each push to main
#   scripts/release.sh --notes  prints the text it would publish, and fails when the version has none
# A version goes out by merging a pull request that changes the number (scripts/bump-version.sh).
set -euo pipefail

cd "$(dirname "$0")/.."
version="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' apps/desktop/package.json)"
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

# Asked as a list, so that GitHub not answering is a failure and never "not published yet".
released="$(gh release list --limit 1000 --json tagName --jq '.[].tagName')"
if grep -qxF -- "$tag" <<<"$released"; then
  echo "release: $tag is published already"
  exit 0
fi
notes | gh release create "$tag" --target "$GITHUB_SHA" --title "Kyra $version" --notes-file -
echo "release: $tag published"
