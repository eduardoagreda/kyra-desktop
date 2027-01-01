#!/bin/sh
# Builds kyra-sessiond and copies it where Tauri's externalBin expects it.
set -eu
root="$(cd "$(dirname "$0")/../../.." && pwd)"
triple="$(rustc -vV | sed -n 's/^host: //p')"
profile="${1:-debug}"
if [ "$profile" = release ]; then flag=--release; else flag=; fi
# A release for Windows carries the C runtime inside, as Tauri builds the app: a computer may not have it.
case "$profile-$triple" in release-*-windows-msvc) export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static" ;; esac
# shellcheck disable=SC2086
cargo build -p kyra-sessiond $flag --manifest-path "$root/Cargo.toml"
case "$triple" in *-windows-*) suffix=.exe ;; *) suffix= ;; esac
mkdir -p "$root/apps/desktop/src-tauri/binaries"
cp "${CARGO_TARGET_DIR:-$root/target}/$profile/kyra-sessiond$suffix" \
  "$root/apps/desktop/src-tauri/binaries/kyra-sessiond-$triple$suffix"
