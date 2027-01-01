#!/usr/bin/env bash
# Tests scripts/prerelease.sh on a small copy of the files it reads, with a stand-in for `gh`.
#   bash scripts/prerelease.test.sh
# Where there is no dpkg-deb, as on a Mac, what the package itself says is not tested.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
failures=0
check() { # name, condition...
  local name="$1"; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; failures=$((failures + 1)); fi
}
not() { ! "$@"; }

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/scripts" "$dir/apps/desktop" "$dir/bin"
cp "$repo/scripts/prerelease.sh" "$dir/scripts/"
version() { printf '{\n  "name": "kyra",\n  "version": "%s",\n}\n' "$1" > "$dir/apps/desktop/package.json"; }
in_repo() { git -C "$dir" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }

# Answers `gh release list` with $dir/releases, and writes down what is created or uploaded.
cat > "$dir/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$1 $2" in
  "release list") [ ! -e "$HERE/offline" ] || exit 1; cat "$HERE/releases" ;;
  "release create") shift 2; printf '%s\n' "$@" > "$HERE/created"; cat > "$HERE/notes" ;;
  "release upload") shift 2; printf '%s\n' "$@" > "$HERE/uploaded" ;;
  *) exit 9 ;;
esac
GH
chmod +x "$dir/bin/gh"
run() {
  rm -f "$dir/created" "$dir/notes" "$dir/uploaded"
  HERE="$dir" PATH="$dir/bin:$PATH" GITHUB_REPOSITORY=me/kyra GITHUB_SHA=ma1n HEAD_SHA=c0de \
    PR="${pr-14}" bash "$dir/scripts/prerelease.sh" "$@" > "$dir/out" 2>&1
}
says() { grep -qxF -- "$2" "$dir/$1"; }
mentions() { grep -qF -- "$2" "$dir/$1"; }
created() { [ -e "$dir/created" ]; }
uploaded() { [ -e "$dir/uploaded" ]; }

version 1.2.9
in_repo init -q
in_repo add -A apps
in_repo commit -qm start
check "a version not released yet is the one tried" run --version 29
check "with the number of the build" says out 1.2.9-rc.29
in_repo tag v1.2.9
check "after a released version comes its next patch" run --version 30
check "whose number is counted, not written after" says out 1.2.10-rc.30
check "a build with no number is refused" not run --version
check "and one that is not a number" not run --version 3x

mkdir "$dir/debs"
files="Kyra-1.2.10-rc.30-linux-x86_64.deb Kyra-1.2.10-rc.30-linux-aarch64.deb Kyra_1.2.10-rc.30_x64-setup.exe Kyra_1.2.10-rc.30_x64-setup.exe.sha256"
for file in $files; do echo "$file" > "$dir/debs/$file"; done
echo v1.2.9 > "$dir/releases"
check "a build is published" run --publish "$dir/debs"
check "on its own tag" says created v1.2.10-rc.30
check "as a pre-release" says created --prerelease
check "never as the latest version" says created --latest=false
check "named after its pull request" says created "Kyra 1.2.10-rc.30 (#14)"
for file in $files; do check "with $file" says created "$dir/debs/$file"; done
check "and says how to check the installer of Windows" mentions notes "Get-FileHash"
check "and that capitals do not matter there" mentions notes "capital letters do not matter"
check "and which commit it was built from" mentions notes "https://github.com/me/kyra/commit/c0de"
check "and which pull request it tries" mentions notes "https://github.com/me/kyra/pull/14"

pr='' check "a build whose pull request is not known is published too" run --publish "$dir/debs"
check "with no number in its name" says created "Kyra 1.2.10-rc.30"

echo v1.2.10-rc.30 >> "$dir/releases"
check "the same build run again is no failure" run --publish "$dir/debs"
check "and replaces its files" says uploaded --clobber
check "without a second pre-release" not created
echo v1.2.9 > "$dir/releases"

touch "$dir/offline"
check "not knowing what is published is a failure" not run --publish "$dir/debs"
check "and publishes nothing" not created
rm "$dir/offline"

for file in $files; do
  mv "$dir/debs/$file" "$dir/aside"
  check "without $file nothing is published" not run --publish "$dir/debs"
  check "nor created" not created
  mv "$dir/aside" "$dir/debs/$file"
done
echo other > "$dir/debs/other.sh"
check "a file that is not one of them is refused" not run --publish "$dir/debs"
check "and nothing is created with it" not created
rm "$dir/debs/other.sh"
mkdir "$dir/final"
for arch in x86_64 aarch64; do echo x > "$dir/final/Kyra-1.2.10-linux-$arch.deb"; done
for file in Kyra_1.2.10_x64-setup.exe Kyra_1.2.10_x64-setup.exe.sha256; do echo x > "$dir/final/$file"; done
check "a version that is no pre-release is refused" not run --publish "$dir/final"
check "and is not created" not created

if command -v dpkg-deb >/dev/null 2>&1; then
  mkdir -p "$dir/tree/DEBIAN" "$dir/tree/usr/bin"
  printf 'Package: kyra\nVersion: 1.2.10-rc.30\nArchitecture: all\nMaintainer: t\nDescription: t\n' > "$dir/tree/DEBIAN/control"
  echo program > "$dir/tree/usr/bin/kyra-desktop"; chmod 755 "$dir/tree/usr/bin/kyra-desktop"
  dpkg-deb --root-owner-group -b "$dir/tree" "$dir/a.deb" >/dev/null
  check "a package is given the version Debian orders right" run --deb "$dir/a.deb"
  got="$(dpkg-deb -f "$dir/a.deb" Version)"
  check "written with ~" test "$got" = "1.2.10~rc.30"
  check "older than the final version" dpkg --compare-versions "$got" lt 1.2.10
  check "and newer than the one before" dpkg --compare-versions "$got" gt 1.2.9
  check "keeping its program, of root and executable" bash -c "dpkg-deb -c '$dir/a.deb' | grep -q '^-rwxr-xr-x root/root .*kyra-desktop'"
else
  echo "skip the package itself: there is no dpkg-deb here"
fi

[ "$failures" -eq 0 ] && echo "all passed" || { echo "$failures failed"; exit 1; }
