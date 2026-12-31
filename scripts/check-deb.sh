#!/bin/sh
# Checks a Kyra .deb by installing it and removing it for real. It needs a clean Debian or Ubuntu
# machine that can be thrown away, as a new ubuntu:24.04 container: on one that has the libraries
# already, a dependency the package forgot would not show.
#   sh scripts/check-deb.sh <file.deb>     (as root)
set -eu

refuse() { echo "check-deb: $1" >&2; exit 2; }
[ $# -eq 1 ] || { echo "usage: $0 <file.deb>" >&2; exit 64; }
command -v dpkg >/dev/null 2>&1 || refuse "there is no dpkg: this is not a Debian machine"
[ "$(id -u)" -eq 0 ] || refuse "it installs and removes packages: run it as root"
[ -f "$1" ] || refuse "there is no file $1"
present() { dpkg -s "$1" 2>/dev/null | grep -q '^Status: .* installed$'; }
for package in kyra libwebkit2gtk-4.1-0; do
  if present "$package"; then
    refuse "$package is already installed: this check wants a clean machine"
  fi
done

repo="$(cd "$(dirname "$0")/.." && pwd)"
# apt-get takes a path for a file only when it has a slash.
deb="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
export DEBIAN_FRONTEND=noninteractive

failures=0
pass() { echo "ok   $1"; }
fail() { # what was checked, what is wrong
  echo "FAIL $1: $2"; failures=$((failures + 1))
}
same() { # what, found, expected
  if [ "$2" = "$3" ]; then pass "$1 is $3"; else fail "$1 is $3" "it is '$2'"; fi
}
field() { dpkg-deb -f "$deb" "$1"; }

version="$(sed -n 's/^  "version": "\([^"]*\)".*/\1/p' "$repo/apps/desktop/package.json")"
# Debian orders "0.7.2-rc.1" after "0.7.2" and "0.7.2~rc.1" before it: a pre-release is written with the second.
version="$(printf '%s' "$version" | sed 's/-/~/')"
arch="$(dpkg --print-architecture)"
same "the package's name" "$(field Package)" kyra
same "the package's version" "$(field Version)" "$version"
same "the package's architecture" "$(field Architecture)" "$arch"

# One entry a line, without the version it asks for. "a | b" stays whole: it asks for neither.
depends="$(field Depends | tr ',' '\n' | sed 's/^ *//; s/ *([^)]*)//g; s/ *$//')"
for name in libwebkit2gtk-4.1-0 libgtk-3-0 git xdg-utils; do
  if printf '%s\n' "$depends" | grep -qxF "$name"; then pass "Depends has $name"
  else fail "Depends has $name" "Depends is '$(field Depends)'"; fi
done

# What Tauri writes where the project says nothing.
filler="A Tauri App"
description="$(field Description)"
if printf '%s\n' "$description" | grep -qF "$filler" ||
  printf '%s\n' "$description" | sed 's/^ *//' | grep -qxF "(none)"; then
  fail "the package is described" "its description is '$description'"
else pass "the package is described"; fi
maintainer="$(field Maintainer)"
if [ "$maintainer" = you ]; then fail "the package has a maintainer" "it is '$maintainer'"
else pass "the package has a maintainer"; fi

# A source that cannot be read only warns, unless apt is asked to fail.
if apt-get update -qq -o APT::Update::Error-Mode=any; then
  pass "apt-get updates its lists"
else
  fail "apt-get updates its lists" "see what apt said above"
fi
# Without what the package only recommends, so that a library it forgot to ask for stays missing.
if apt-get install -y -qq --no-install-recommends "$deb"; then
  pass "apt-get installs the package"
else
  fail "apt-get installs the package" "see what apt said above"
fi

installed="$(dpkg -L kyra 2>/dev/null || true)"
path_of() { printf '%s\n' "$installed" | grep "/$1\$" | head -n 1; }

app="$(path_of kyra-desktop)"
service="$(path_of kyra-sessiond)"
for pair in "kyra-desktop:$app" "kyra-sessiond:$service"; do
  name="${pair%%:*}"; path="${pair#*:}"
  if [ -z "$path" ]; then
    fail "$name is installed and executable" "the package has no such file"
    fail "ldd finds every library of $name" "there is no program to look at"
    continue
  fi
  if [ -f "$path" ] && [ -x "$path" ]; then pass "$name is installed and executable ($path)"
  else fail "$name is installed and executable" "$path is not an executable file"; fi
  if ! libraries="$(ldd "$path" 2>&1)"; then
    fail "ldd finds every library of $name" "$libraries"
  elif printf '%s\n' "$libraries" | grep -q 'not found'; then
    fail "ldd finds every library of $name" "$(printf '%s\n' "$libraries" | grep 'not found')"
  else
    pass "ldd finds every library of $name"
  fi
done
# The app looks for the session service in its own folder.
if [ -n "$app" ] && [ -n "$service" ] && [ "$(dirname "$app")" = "$(dirname "$service")" ]; then
  pass "kyra-sessiond is beside kyra-desktop"
else
  fail "kyra-sessiond is beside kyra-desktop" "they are '$app' and '$service'"
fi

# Installed only now, so that what it brings cannot stand in for a library Kyra lacks.
if ! command -v desktop-file-validate >/dev/null 2>&1; then
  apt-get install -y -qq --no-install-recommends desktop-file-utils || true
fi
entry="$(printf '%s\n' "$installed" | grep '^/usr/share/applications/.*\.desktop$' | head -n 1)"
if [ -z "$entry" ]; then
  fail "the menu entry is valid" "the package has none in /usr/share/applications"
elif said="$(desktop-file-validate "$entry" 2>&1)"; then
  pass "the menu entry is valid ($entry)"
else
  fail "the menu entry is valid" "$said"
fi
if [ -z "$entry" ]; then
  fail "the menu entry is described" "there is no menu entry"
elif grep -qF "$filler" "$entry"; then
  fail "the menu entry is described" "it says '$filler'"
else
  pass "the menu entry is described"
fi

# The app knows it was installed from a .deb by this file.
info=/var/lib/dpkg/info
if [ -f "$info/kyra.list" ]; then pass "dpkg keeps $info/kyra.list"
elif [ -f "$info/kyra:$arch.list" ]; then pass "dpkg keeps $info/kyra:$arch.list"
else fail "dpkg keeps the list of kyra's files" "neither kyra.list nor kyra:$arch.list is in $info"; fi

if apt-get remove -y -qq kyra; then pass "apt-get removes the package"
else fail "apt-get removes the package" "see what apt said above"; fi
for pair in "kyra-desktop:$app" "kyra-sessiond:$service"; do
  name="${pair%%:*}"; path="${pair#*:}"
  if [ -z "$path" ]; then fail "removing leaves no $name" "it was never installed"
  elif [ -e "$path" ]; then fail "removing leaves no $name" "$path is still there"
  else pass "removing leaves no $name"; fi
done

if [ "$failures" -ne 0 ]; then echo "$failures check(s) failed"; exit 1; fi
echo "the package is right"
