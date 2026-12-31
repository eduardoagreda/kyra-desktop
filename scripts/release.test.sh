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
# unless $dir/refused exists. Writes down what `gh release upload` is given, and then fails it when $dir/no-upload exists.
cat > "$dir/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$1 $2" in
  "release list") [ ! -e "$HERE/offline" ] || exit 1; cat "$HERE/releases" ;;
  "release create") [ ! -e "$HERE/refused" ] || exit 1; shift 2; printf '%s\n' "$@" > "$HERE/created"; cat > "$HERE/notes" ;;
  "release upload") shift 2; printf '%s\n' "$@" > "$HERE/uploaded"; [ ! -e "$HERE/no-upload" ] || exit 1 ;;
  *) exit 9 ;;
esac
GH
chmod +x "$dir/bin/gh"
run() { rm -f "$dir/created" "$dir/notes" "$dir/uploaded"; HERE="$dir" PATH="$dir/bin:$PATH" GITHUB_REPOSITORY=me/kyra GITHUB_SHA="$now" BEFORE="$before" bash "$dir/scripts/release.sh" "$@" > "$dir/out" 2>&1; }
created() { [ -e "$dir/created" ]; }
says() { grep -qxF -- "$2" "$dir/$1"; }
uploaded() { [ -e "$dir/uploaded" ]; }
first() { [ "$(head -n 1 "$dir/$1")" = "$2" ]; }
exits() { local want="$1" status=0; shift; "$@" || status=$?; [ "$status" -eq "$want" ]; }

# What the sign job leaves for the release.
today="Nothing to download yet: build it from source as the README says."
with_files="To install on Ubuntu, take the .deb for your computer. The macOS package is for Kyra to update itself: to install Kyra the first time on a Mac, build it from source as the README says. On Windows 11, take the x64-setup.exe: it is a trial, and the README says what Windows warns when you open it and how to check the download."
files="Kyra-1.2.1-macos-aarch64.app.tar.gz Kyra-1.2.1-macos-aarch64.app.tar.gz.sig update.json Kyra-1.2.1-linux-x86_64.deb Kyra-1.2.1-linux-aarch64.deb Kyra_1.2.1_x64-setup.exe Kyra_1.2.1_x64-setup.exe.sha256"
mkdir "$dir/assets" "$dir/empty"
for file in $files; do echo "$file" > "$dir/assets/$file"; done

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

check "with no files given, nothing is uploaded" not uploaded
check "and the text says there is nothing to download" first notes "$today"

check "a release with its files is published" run --assets "$dir/assets"
check "created on the tag" first created v1.2.1
for file in $files; do check "and given $file as it is created" says created "$dir/assets/$file"; done
check "those seven and no other" test "$(grep -c "^$dir/assets/" "$dir/created")" -eq 7
check "so nothing is uploaded after it" not uploaded
check "its text says what the files are" first notes "$with_files"
check "and not that there is nothing to download" not says notes "$today"

check "a folder with no files is refused" not run --assets "$dir/empty"
check "before anything is created" not created
check "a folder that is not there is refused" not run --assets "$dir/nowhere"
check "before anything is created either" not created
check "--assets with no folder is a usage error" exits 64 run --assets
check "which creates nothing" not created

# A release carries what was built for every system or is not made. GitHub does not answer meanwhile: the file that is
# missing is told before it is asked anything.
one_missing() {
  for file in $files; do
    mv "$dir/assets/$file" "$dir/aside"
    check "without $file it fails" not run --assets "$dir/assets"
    check "naming it" says out "release: there is no file $file in $dir/assets"
    check "creating nothing" not created
    check "and uploading nothing" not uploaded
    mv "$dir/aside" "$dir/assets/$file"
  done
}
touch "$dir/offline"
one_missing
rm "$dir/offline"

touch "$dir/refused"
check "a release GitHub refuses is a failure" not run
check "a release with files that GitHub refuses is a failure" not run --assets "$dir/assets"
check "and uploads nothing" not uploaded
check "and the tag is named, with how to run it again" grep -qF "v1.2.1 was not published: run this job again" "$dir/out"
rm "$dir/refused"

check "a push that raised the version says it changed" run --changed
check "without creating anything" not created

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
check "nor does it with files" run --assets "$dir/assets"
check "which uploads nothing" not uploaded
check "nor creates anything" not created
check "and it says the version did not change" exits 1 run --changed
was="$before"; before=0000000000000000000000000000000000000000
check "not knowing what main held before is neither answer" exits 2 run --changed
before="$was"

in_repo reset -q --hard HEAD^
now="$(in_repo rev-parse HEAD)"; before="$(in_repo rev-parse HEAD^)"
echo v1.2.1 >> "$dir/releases"
check "a version already released is no failure" run
check "and is not published again" not created
check "and without files is left alone" not uploaded

# Nothing says the release there is of this commit, so its files are not touched, and the job must not pass.
check "a release whose tag is not in this clone is a failure when there are files" exits 1 run --assets "$dir/assets"
check "which says they were not attached, and why" grep -qF "the files were NOT attached to v1.2.1: its tag is not in this clone" "$dir/out"
check "and uploads none" not uploaded

# The job run again: GitHub has the release, and its tag on the commit pushed.
in_repo tag v1.2.1 "$now"
upload_to_tag() {
  check "into the tag that is there" first uploaded v1.2.1
  for file in $files; do check "among them $file" says uploaded "$dir/assets/$file"; done
  check "replacing what is there" says uploaded --clobber
  check "those seven and no other" test "$(wc -l < "$dir/uploaded")" -eq 9
  check "without a second release" not created
}
touch "$dir/no-upload"
check "an upload that fails again is a failure" not run --assets "$dir/assets"
check "and names the tag" grep -qF "v1.2.1 is published and its files could not all be uploaded: run this job again" "$dir/out"
rm "$dir/no-upload"
check "running it again uploads the files" run --assets "$dir/assets"
upload_to_tag
check "and once more, with nothing to mend, is harmless" run --assets "$dir/assets"
upload_to_tag
one_missing

in_repo tag -f v1.2.1 "$before" >/dev/null
check "a release of another commit is a failure when there are files" exits 1 run --assets "$dir/assets"
check "which says they were not attached, and why" grep -qF "the files were NOT attached to v1.2.1: its tag is on another commit, $before" "$dir/out"
check "and is not given the files of this one" not uploaded
check "nor created again" not created
check "with no files it is left alone as before" run
in_repo tag -d v1.2.1 >/dev/null

touch "$dir/offline"
check "not knowing what is released is a failure" not run
check "and publishes nothing" not created
rm "$dir/offline"

version 1.3.0
push
check "a version with no text is refused" not run
check "and publishes nothing either" not created
check "a pull request is told of the missing text too" not run --notes
check "and the version still counts as changed, not as unchanged" run --changed
printf '{}\n' > "$dir/apps/desktop/package.json"
check "a version that cannot be read is neither answer" exits 2 run --changed

version 1.2.0
push
check "the oldest version has text" run --notes
check "and no link, for there is nothing before it" not grep -q "Every change" "$dir/out"
check "printing the text publishes nothing" not created

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
