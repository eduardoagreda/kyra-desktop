#!/bin/sh
# Tests scripts/update-manifest.sh on a small copy of the files it reads.
#   sh scripts/update-manifest.test.sh
set -eu

repo="$(cd "$(dirname "$0")/.." && pwd)"
failures=0
check() { # name, condition...
  name="$1"; shift
  if "$@"; then echo "ok   $name"; return; fi
  echo "FAIL $name"; failures=$((failures + 1))
  # What the script last said, which is why most of these fail.
  [ ! -s "$dir/err" ] || sed 's/^/     stderr: /' "$dir/err"
}
not() { ! "$@"; }

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/scripts" "$dir/crates/kyra-protocol/src" "$dir/dist"
cp "$repo/scripts/update-manifest.sh" "$dir/scripts/"
# Where the app says what it accepts: the script reads its limits there.
app=apps/desktop/src-tauri/src/update
mkdir -p "$dir/$app"
cp "$repo/$app/mod.rs" "$repo/$app/manifest.rs" "$dir/$app/"
lib="$dir/crates/kyra-protocol/src/lib.rs"
echo 'pub const PROTOCOL: u32 = 7;' > "$lib"
package=Kyra-1.2.10-macos-aarch64.app.tar.gz
echo package > "$dir/dist/$package"
echo 'c2lnbmF0dXJl+/=' > "$dir/dist/$package.sig"
changelogs() {
  cat > "$dir/CHANGELOG.md" <<'MD'
# Changelog

About this file.

## 1.2.10

### Ten

- A "quoted" word, a back\slash and a \n that is not a newline.

## 1.2.1

- The first one.

## 1.2.0

- The oldest.
MD
  cat > "$dir/CHANGELOG.es.md" <<'MD'
# Cambios

Sobre este archivo.

## 1.2.10

- El décimo, "entre comillas" y con una \ barra.

## 1.2.1

- El primero.

## 1.2.0

- El más antiguo.
MD
}
without() { # file, version: drops that version's section
  awk -v heading="## $2" '/^## / { off = ($0 == heading) } !off' "$1" > "$1.new"
  mv "$1.new" "$1"
}
# Run from dist, with the files named as a caller there would.
run() { # [version]
  (cd "$dir/dist" && sh ../scripts/update-manifest.sh "${1:-1.2.10}" "$package" "$package.sig") > "$dir/out" 2> "$dir/err"
}
# The run is refused with exit 1, says why in these words and prints no manifest.
refused() { # words, [version]
  status=0; run "${2:-}" || status=$?
  [ "$status" -eq 1 ] && says err "$1" && [ ! -s "$dir/out" ]
}
json() { # python expression over the manifest, as m
  python3 -c 'import json,sys; m = json.load(sys.stdin); sys.exit(0 if eval(sys.argv[1]) else 1)' "$1" < "$dir/out"
}
says() { grep -qF -- "$2" "$dir/$1"; }

changelogs
check "a release is described" run
check "as JSON" json 'True'
check "with its version" json 'm["version"] == "1.2.10"'
check "with the name of its package, not its path" json 'm["package"] == "Kyra-1.2.10-macos-aarch64.app.tar.gz"'
check "with the contents of its signature" json 'm["signature"] == "c2lnbmF0dXJl+/="'
check "with service 0 while there is no service version" json 'm["service"] == 0'
check "with every version, newest first" json '[n["version"] for n in m["notes"]] == ["1.2.10", "1.2.1", "1.2.0"]'
check "with quotes, backslashes and newlines as written" json \
  'm["notes"][0]["en"] == "### Ten\n\n- A \"quoted\" word, a back\\slash and a \\n that is not a newline."'
check "with the text in Spanish" json 'm["notes"][0]["es"] == "- El décimo, \"entre comillas\" y con una \\ barra."'
check "with the oldest version up to the end of the file" json \
  'm["notes"][-1] == {"version": "1.2.0", "en": "- The oldest.", "es": "- El más antiguo."}'

printf 'pub const SERVICE_VERSION: u32 = 12;\n' >> "$lib"
check "a release with a service version is described" run
check "with that number" json 'm["service"] == 12'

without "$dir/CHANGELOG.es.md" 1.2.1
check "a version missing in Spanish is refused" not run
check "and named" says err "CHANGELOG.es.md has no '## 1.2.1'"
check "and nothing is printed" not test -s "$dir/out"

changelogs
without "$dir/CHANGELOG.md" 1.2.0
check "a version missing in English is refused" not run
check "and named too" says err "CHANGELOG.md has no '## 1.2.0'"

changelogs
check "a version that is in no changelog is refused" refused "no '## 9.9.9' section" 9.9.9

for file in CHANGELOG.md CHANGELOG.es.md; do
  changelogs
  printf '\n## Unreleased\n\n- Soon.\n' >> "$dir/$file"
  check "a heading that is no version is refused in $file" refused "$file has '## Unreleased', which is not a version"

  changelogs
  printf '\n## 1.2.1\n\n- Again.\n' >> "$dir/$file"
  check "a repeated version is refused in $file" refused "$file has '## 1.2.1' more than once"

  changelogs
  without "$dir/$file" 1.2.0
  printf '\n## 1.2.0\n\n  \n' >> "$dir/$file"
  check "a version with no text is refused in $file" refused "$file has no text under '## 1.2.0'"
done

changelogs
: > "$dir/dist/$package.sig"
check "an empty signature is refused" refused "the signature file $package.sig is empty"
echo '   ' > "$dir/dist/$package.sig"
check "a blank signature is refused" refused "the signature file $package.sig is empty"
rm "$dir/dist/$package.sig"
check "a missing signature is refused" refused "there is no signature file $package.sig"
echo 'c2lnbmF0dXJl+/=' > "$dir/dist/$package.sig"
rm "$dir/dist/$package"
check "a missing package is refused" refused "there is no package file $package"

echo package > "$dir/dist/$package"

# What the app refuses is not published: one test on each side of every limit it has.
value() { # constant: what the app's source says it is
  python3 -c 'import math,re,sys
text = "".join(open(path, encoding="utf-8").read() for path in sys.argv[2:])
print(math.prod(map(int, re.search(rf"^const {sys.argv[1]}: \w+ = ([0-9 *]+);", text, re.M)[1].split("*"))))' \
    "$1" "$repo/$app/mod.rs" "$repo/$app/manifest.rs"
}
limit() { # file, constant, value: changes a limit in the copy
  sed "s/^\(const $2: [a-z0-9]*\) = .*;/\1 = $3;/" "$dir/$app/$1" > "$dir/$app/$1.new"
  mv "$dir/$app/$1.new" "$dir/$app/$1"
}
restore() { cp "$repo/$app/mod.rs" "$repo/$app/manifest.rs" "$dir/$app/"; }
text() { python3 -c 'import sys; print(sys.argv[1] * int(sys.argv[2]), end="")' "$1" "$2"; }

changelogs
signature="$(value MAX_SIGNATURE)"
text s "$signature" > "$dir/dist/$package.sig"
check "a signature at its limit is described" run
text s "$((signature + 1))" > "$dir/dist/$package.sig"
check "a longer one is refused" refused "the signature is $((signature + 1)) bytes, over MAX_SIGNATURE ($signature)"
echo 'c2lnbmF0dXJl+/=' > "$dir/dist/$package.sig"

# No file system takes a name over the app's limit, so the limit comes down to the name.
limit manifest.rs MAX_PACKAGE "${#package}"
check "a package name at its limit is described" run
limit manifest.rs MAX_PACKAGE "$((${#package} - 1))"
check "a longer one is refused" refused "the package's name is ${#package} bytes, over MAX_PACKAGE ($((${#package} - 1)))"
restore

version="$(value MAX_VERSION)"
for length in "$version" "$((version + 1))"; do
  changelogs
  # A suffix makes the length: a number this long is over what a part of a version holds.
  long="1.3.0-$(text a "$((length - 6))")"
  printf '\n## %s\n\n- Long.\n' "$long" | tee -a "$dir/CHANGELOG.md" >> "$dir/CHANGELOG.es.md"
  if [ "$length" -eq "$version" ]; then
    check "a version at its limit is described" run
  else
    check "a longer one is refused" refused "is $length bytes, over MAX_VERSION ($version)"
  fi
done

# A version is what the app's semver takes: see each side of its rules.
adds() { # version: a section of its own in both changelogs
  changelogs
  printf '\n## %s\n\n- One more.\n' "$1" | tee -a "$dir/CHANGELOG.md" >> "$dir/CHANGELOG.es.md"
}
for good in 0.0.0 1.3.18446744073709551615 18446744073709551615.0.0 1.3.0-rc.1 1.3.0-0 1.3.0-0a.x-y \
  1.3.0-18446744073709551616 1.3.0+001 1.3.0-rc.1+build.7; do
  adds "$good"
  check "$good is described" run
done
for bad in 1.3 1.3.0.0 v1.3.0 01.3.0 1.03.0 1.3.00 1.3.18446744073709551616 18446744073709551616.0.0 1.3.0- 1.3.0+ \
  1.3.0-rc.01 1.3.0-rc..1 1.3.0+a..b 1.3.0-rc_1 1.3.0+a+b; do
  adds "$bad"
  check "$bad is refused" refused "CHANGELOG.md has '## $bad', which is not a version"
done

note="$(value MAX_NOTE)"
for file in CHANGELOG.md CHANGELOG.es.md; do
  [ "$file" = CHANGELOG.md ] && language=English || language=Spanish
  # Two bytes to the letter: the app counts bytes, not letters.
  for letters in "$((note / 2))" "$((note / 2 + 1))"; do
    changelogs
    printf '\n## 1.1.0\n\n%s\n' "$(text é "$letters")" >> "$dir/$file"
    other=CHANGELOG.es.md; [ "$file" = CHANGELOG.md ] || other=CHANGELOG.md
    printf '\n## 1.1.0\n\n- Short.\n' >> "$dir/$other"
    if [ "$letters" -eq "$((note / 2))" ]; then
      check "a text in $language at its limit is described" run
    else
      check "a longer one is refused" refused "the $language text of 1.1.0 is $((letters * 2)) bytes, over MAX_NOTE ($note)"
    fi
  done
done

notes="$(value MAX_NOTES)"
for count in "$notes" "$((notes + 1))"; do
  for file in CHANGELOG.md CHANGELOG.es.md; do
    python3 -c 'import sys; print("".join(f"## 1.2.{n}\n\n- N.\n\n" for n in range(int(sys.argv[1]))), end="")' "$count" > "$dir/$file"
  done
  if [ "$count" -eq "$notes" ]; then
    check "as many versions as the app takes are described" run
  else
    check "one more is refused" refused "there are $count versions, over MAX_NOTES ($notes)"
  fi
done

changelogs
check "a release is described again" run
size="$(wc -c < "$dir/out" | tr -d ' ')"
limit mod.rs MAX_BODY "$size"
check "a manifest at its limit is described" run
limit mod.rs MAX_BODY "$((size - 1))"
check "a longer one is refused" refused "update.json is $size bytes, over MAX_BODY ($((size - 1)))"
restore
check "the app's own limit on update.json is read, factors and all" test "$(value MAX_BODY)" -eq 1048576

sed '/^const MAX_NOTE:/d' "$dir/$app/manifest.rs" > "$dir/$app/manifest.rs.new"
mv "$dir/$app/manifest.rs.new" "$dir/$app/manifest.rs"
check "a limit that cannot be read is refused, not skipped" refused "cannot read MAX_NOTE in $app/manifest.rs"
restore

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
