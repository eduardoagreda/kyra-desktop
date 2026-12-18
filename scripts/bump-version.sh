#!/usr/bin/env bash
# Sets Kyra's version in every place that writes it, and refreshes Cargo.lock.
#   scripts/bump-version.sh <x.y.z>
# A new middle or first number needs its news in CHANGELOG.md first (a "## x.y.0" section): Kyra shows it once.
# Run it from anywhere; it changes files only, never git.
set -euo pipefail

usage() { echo "usage: $0 <x.y.z>" >&2; exit 64; }
[ $# -eq 1 ] || usage
next="$1"
[[ "$next" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { echo "bump-version: '$next' is not x.y.z" >&2; exit 64; }
major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}"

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
if ! grep -Eq "^## \[?${major}\.${minor}\.0\]?([^0-9]|$)" CHANGELOG.md; then
  echo "bump-version: CHANGELOG.md has no '## ${major}.${minor}.0' section; write the news of this version first" >&2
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
