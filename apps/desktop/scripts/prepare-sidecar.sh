#!/bin/sh
# Builds kyra-sessiond and copies it where Tauri's externalBin expects it.
set -eu
root="$(cd "$(dirname "$0")/../../.." && pwd)"
triple="$(rustc -vV | sed -n 's/^host: //p')"
profile="${1:-debug}"
if [ "$profile" = release ]; then flag=--release; else flag=; fi
# shellcheck disable=SC2086
cargo build -p kyra-sessiond $flag --manifest-path "$root/Cargo.toml"
mkdir -p "$root/apps/desktop/src-tauri/binaries"
cp "${CARGO_TARGET_DIR:-$root/target}/$profile/kyra-sessiond" "$root/apps/desktop/src-tauri/binaries/kyra-sessiond-$triple"
