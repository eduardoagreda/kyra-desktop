#!/usr/bin/env bash
# Tests scripts/bump-version.sh on a copy of the files it changes, in a temporary folder.
#   bash scripts/bump-version.test.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
failures=0
check() { # name, condition...
  local name="$1"; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; failures=$((failures + 1)); fi
}

fresh() {
  local dir; dir="$(mktemp -d)"
  for file in apps/desktop/package.json apps/desktop/src-tauri/tauri.conf.json apps/desktop/src-tauri/Cargo.toml \
    crates/kyra-gitdir/Cargo.toml crates/kyra-mcp-proxy/Cargo.toml crates/kyra-os/Cargo.toml \
    crates/kyra-protocol/Cargo.toml crates/kyra-sessiond/Cargo.toml packaging/arch/PKGBUILD README.md CHANGELOG.md; do
    mkdir -p "$dir/$(dirname "$file")"
    cp "$repo/$file" "$dir/$file"
  done
  mkdir -p "$dir/scripts"
  cp "$repo/scripts/bump-version.sh" "$dir/scripts/"
  echo "$dir"
}
version_in() { sed -n 's/^  "version": "\(.*\)",$/\1/p' "$1/apps/desktop/package.json"; }
# The version each of the eleven places holds, one per line; the README's examples are not among them.
places() {
  sed -n 's/^  "version": "\(.*\)",$/\1/p' "$1/apps/desktop/package.json" "$1/apps/desktop/src-tauri/tauri.conf.json"
  for toml in apps/desktop/src-tauri crates/kyra-gitdir crates/kyra-mcp-proxy crates/kyra-os crates/kyra-protocol crates/kyra-sessiond; do
    sed -n '1,/^version = /s/^version = "\(.*\)"$/\1/p' "$1/$toml/Cargo.toml"
  done
  sed -n 's/^pkgver=//p; s/.*printf .\([0-9.]*\)\.r.*/\1/p' "$1/packaging/arch/PKGBUILD"
  sed -n 's/.*early, version \([0-9.]*\)\..*/\1/p' "$1/README.md"
}
count() { places "$1" | grep -cxF "$2" || true; }
bump() { KYRA_BUMP_SKIP_LOCK=1 bash "$1/scripts/bump-version.sh" "$2" >/dev/null 2>&1; }

current="$(version_in "$repo")"
IFS=. read -r major minor patch <<<"$current"
next_patch="$major.$minor.$((patch + 1))"
next_minor="$major.$((minor + 1)).0"

# Puts a "## <version>" section on top of the copy's CHANGELOG.md.
with_section() { # dir, version
  printf '# Changelog\n\n## %s\n\nNews.\n\n' "$2" > "$1/CHANGELOG.new"
  tail -n +2 "$1/CHANGELOG.md" >> "$1/CHANGELOG.new" && mv "$1/CHANGELOG.new" "$1/CHANGELOG.md"
}

dir="$(fresh)"
before="$(count "$dir" "$current")"
check "a new middle number without its section is refused" bash -c "! KYRA_BUMP_SKIP_LOCK=1 bash '$dir/scripts/bump-version.sh' $next_minor >/dev/null 2>&1"
check "and leaves every file as it was" test "$(count "$dir" "$current")" = "$before"
check "a new last number without its section is refused too" bash -c "! KYRA_BUMP_SKIP_LOCK=1 bash '$dir/scripts/bump-version.sh' $next_patch >/dev/null 2>&1"
check "and leaves every file as it was too" test "$(count "$dir" "$current")" = "$before"
check "a version that is not x.y.z is refused" bash -c "! bash '$dir/scripts/bump-version.sh' 1.0 >/dev/null 2>&1"
rm -rf "$dir"

# Refused for want of its section, and not for any other reason.
refused_for_section() { # dir, version
  if KYRA_BUMP_SKIP_LOCK=1 bash "$1/scripts/bump-version.sh" "$2" >/dev/null 2>"$1/stderr"; then return 1; fi
  grep -qF "has no '## $2' section" "$1/stderr"
}

dir="$(fresh)"
with_section "$dir" "${next_patch}0"
check "a section of a longer version does not count" refused_for_section "$dir" "$next_patch"
rm -rf "$dir"

dir="$(fresh)"
with_section "$dir" "${next_patch//./x}"
check "a section with other characters for its dots does not count" refused_for_section "$dir" "$next_patch"
rm -rf "$dir"

dir="$(fresh)"
with_section "$dir" "$next_patch"
check "a new last number with its section is written" bump "$dir" "$next_patch"
check "in all eleven places" test "$(count "$dir" "$next_patch")" = "11"
check "with the old one left nowhere" test "$(count "$dir" "$current")" = "0"
rm -rf "$dir"

dir="$(fresh)"
with_section "$dir" "$next_minor"
check "a new middle number with its section is written" bump "$dir" "$next_minor"
check "in all eleven places, too" test "$(count "$dir" "$next_minor")" = "11"
check "and the PKGBUILD's pkgver() follows it" grep -q "printf '$next_minor.r" "$dir/packaging/arch/PKGBUILD"
rm -rf "$dir"

dir="$(fresh)"
check "a pre-release is written with no section of its own" bump "$dir" "$next_patch-rc.29"
check "in the app, its crates and the PKGBUILD" test "$(count "$dir" "$next_patch-rc.29")" = "9"
rm -rf "$dir"
check "a pre-release that is not rc.<n> is refused" bash -c "! KYRA_BUMP_SKIP_LOCK=1 bash '$repo/scripts/bump-version.sh' $next_patch-beta >/dev/null 2>&1"

[ "$failures" -eq 0 ] && echo "all passed" || { echo "$failures failed"; exit 1; }
