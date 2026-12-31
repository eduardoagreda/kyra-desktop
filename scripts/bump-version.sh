#!/usr/bin/env bash
# Sets Kyra's version in every place that writes it, and refreshes Cargo.lock.
#   scripts/bump-version.sh <x.y.z>
#   scripts/bump-version.sh <x.y.z-rc.n>   a pre-release, which CI builds and nobody commits: it needs no section
# Every new version needs its own section in CHANGELOG.md first ("## x.y.z"); Kyra shows them when the middle or the
# first number changes.
# Which number changes is in docs/versioning.md: a new feature is a middle number, a patch only fixes.
# Run it from anywhere; it changes files only, never git.
set -euo pipefail

usage() { echo "usage: $0 <x.y.z[-rc.n]>" >&2; exit 64; }
[ $# -eq 1 ] || usage
next="$1"
[[ "$next" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)(-rc\.[0-9]+)?$ ]] || { echo "bump-version: '$next' is not x.y.z or x.y.z-rc.n" >&2; exit 64; }

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
current="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' apps/desktop/package.json)"
[ -n "$current" ] || { echo "bump-version: cannot read the version in apps/desktop/package.json" >&2; exit 1; }
refresh_lock() {
  [ -n "${KYRA_BUMP_SKIP_LOCK:-}" ] || cargo update --workspace --offline -q
}
# Run again after a failed `cargo update`: the files already say the version, so only Cargo.lock is refreshed.
if [ "$current" = "$next" ]; then
  if [ -n "${KYRA_BUMP_SKIP_LOCK:-}" ]; then
    echo "bump-version: already $next"
  else
    refresh_lock
    echo "bump-version: already $next, Cargo.lock refreshed"
  fi
  exit 0
fi
# The version as a pattern: each dot escaped, so it matches only a dot; the heading must not go on with a digit, so a
# "## 0.2.10" section does not count for 0.2.1. sed escapes it, not `${next//./\\.}`: how bash keeps the backslash of
# that expansion inside double quotes changed between its versions.
version_pattern="$(printf '%s' "$next" | sed 's/\./\\./g')"
if [[ "$next" != *-rc.* ]] && ! grep -Eq "^## \[?${version_pattern}\]?([^0-9]|$)" CHANGELOG.md; then
  echo "bump-version: CHANGELOG.md has no '## ${next}' section; write what this version changes first" >&2
  exit 1
fi

# Every file is checked before any is changed, so a version not found leaves them all as they were. Cargo.lock comes
# last: if its refresh fails, run the script again with the same version.
edit() { # file, sed expression
  local file="$1" expr="$2" out
  out="$(sed -E "$expr" "$file")"
  [ "$out" != "$(cat "$file")" ] || { echo "bump-version: $current not found in $file" >&2; exit 1; }
}
apply() { local tmp; tmp="$(mktemp)"; sed -E "$2" "$1" > "$tmp" && cat "$tmp" > "$1" && rm -f "$tmp"; }

v="${current//./\\.}"
plan=(
  "apps/desktop/package.json|s/^  \"version\": \"$v\",$/  \"version\": \"$next\",/"
  "apps/desktop/src-tauri/tauri.conf.json|s/^  \"version\": \"$v\",$/  \"version\": \"$next\",/"
  "apps/desktop/src-tauri/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "crates/kyra-gitdir/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "crates/kyra-mcp-proxy/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "crates/kyra-os/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "crates/kyra-protocol/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "crates/kyra-sessiond/Cargo.toml|1,/^version = /s/^version = \"$v\"$/version = \"$next\"/"
  "packaging/arch/PKGBUILD|s/^pkgver=$v$/pkgver=$next/"
  "packaging/arch/PKGBUILD|s/printf '$v\.r/printf '$next.r/"
  "README.md|s/version $v\./version $next./"
)
for step in "${plan[@]}"; do edit "${step%%|*}" "${step#*|}"; done
for step in "${plan[@]}"; do apply "${step%%|*}" "${step#*|}"; done

refresh_lock
echo "bump-version: $current -> $next"
