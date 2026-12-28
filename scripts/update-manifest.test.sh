#!/bin/sh
# Tests scripts/update-manifest.sh on a small copy of the files it reads.
#   bash scripts/update-manifest.test.sh
set -eu

repo="$(cd "$(dirname "$0")/.." && pwd)"
failures=0
check() { # name, condition...
  name="$1"; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; failures=$((failures + 1)); fi
}
not() { ! "$@"; }

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/scripts" "$dir/crates/kyra-protocol/src" "$dir/dist"
cp "$repo/scripts/update-manifest.sh" "$dir/scripts/" 2>/dev/null || true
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
run() { (cd "$dir/dist" && sh ../scripts/update-manifest.sh 1.2.10 "$package" "$package.sig") > "$dir/out" 2> "$dir/err"; }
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

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
