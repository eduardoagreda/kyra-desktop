#!/usr/bin/env bash
# Tests scripts/release.sh on a small copy of the files it reads, with a stand-in for `gh`.
#   bash scripts/release.test.sh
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
cp "$repo/scripts/release.sh" "$dir/scripts/"
version() { printf '{\n  "name": "kyra",\n  "version": "%s",\n}\n' "$1" > "$dir/apps/desktop/package.json"; }
in_repo() { git -C "$dir" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
# A push to main: what it held before is $before, what it holds now is $now.
push() { before="$(in_repo rev-parse HEAD)"; in_repo add -A apps; in_repo commit -q --allow-empty -m push; now="$(in_repo rev-parse HEAD)"; }
cat > "$dir/CHANGELOG.md" <<'MD'
# Changelog

About this file.

## 1.2.10

### Ten

- The tenth.

## 1.2.1

- The first one.

## 1.2.0

- The oldest.
MD

# Answers `gh release list` with $dir/releases, fails it when $dir/offline exists, and writes down what is created,
# unless $dir/refused exists.
cat > "$dir/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$1 $2" in
  "release list") [ ! -e "$HERE/offline" ] || exit 1; cat "$HERE/releases" ;;
  "release create") [ ! -e "$HERE/refused" ] || exit 1; shift 2; printf '%s\n' "$@" > "$HERE/created"; cat > "$HERE/notes" ;;
  *) exit 9 ;;
esac
GH
chmod +x "$dir/bin/gh"
run() { rm -f "$dir/created" "$dir/notes"; HERE="$dir" PATH="$dir/bin:$PATH" GITHUB_REPOSITORY=me/kyra GITHUB_SHA="$now" BEFORE="$before" bash "$dir/scripts/release.sh" "$@" > "$dir/out" 2>&1; }
created() { [ -e "$dir/created" ]; }
says() { grep -qxF -- "$2" "$dir/$1"; }

version 1.2.0
in_repo init -q
in_repo add -A apps
in_repo commit -qm start
version 1.2.1
push
printf 'v1.2.10\nv1.2.0\n' > "$dir/releases"
check "a version with no release is published" run
check "with its own tag" says created v1.2.1
check "on the commit that was tested" says created "$now"
check "with its name" says created "Kyra 1.2.1"
check "and the text it is given, not one GitHub writes" says created --notes-file
check "with its own text" says notes "- The first one."
check "without the text of the version after it" not says notes "- The tenth."
check "without the text of the version before it" not says notes "- The oldest."
check "with a link to what changed since the version before" says notes "Every change: https://github.com/me/kyra/compare/v1.2.0...v1.2.1"

touch "$dir/refused"
check "a release GitHub refuses is a failure" not run
rm "$dir/refused"

in_repo tag v1.2.1 "$before"
check "a tag of that name on another commit is a failure" not run
check "and that tag is not published" not created
in_repo tag -f v1.2.1 "$now" >/dev/null
check "a tag left on this same commit is published" run
check "with its release" created
in_repo tag -d v1.2.1 >/dev/null

push
check "a push that does not change the version is no failure" run
check "and leaves an unpublished version to the push that raised it" not created

in_repo reset -q --hard HEAD^
now="$(in_repo rev-parse HEAD)"; before="$(in_repo rev-parse HEAD^)"
echo v1.2.1 >> "$dir/releases"
check "a version already released is no failure" run
check "and is not published again" not created

touch "$dir/offline"
check "not knowing what is released is a failure" not run
check "and publishes nothing" not created
rm "$dir/offline"

version 1.3.0
push
check "a version with no text is refused" not run
check "and publishes nothing either" not created
check "a pull request is told of the missing text too" not run --notes

version 1.2.0
push
check "the oldest version has text" run --notes
check "and no link, for there is nothing before it" not grep -q "Every change" "$dir/out"
check "printing the text publishes nothing" not created

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
