#!/bin/sh
# Prints update.json, what a release says about itself: its version, the version of the session service, its package,
# the package's signature and the text of every version in CHANGELOG.md and CHANGELOG.es.md, newest first.
#   scripts/update-manifest.sh <version> <package-file> <signature-file>
set -eu

[ $# -eq 3 ] || { echo "usage: $0 <version> <package-file> <signature-file>" >&2; exit 64; }
root="$(cd "$(dirname "$0")/.." && pwd)"

exec python3 - "$root" "$@" <<'PY'
import json, os, re, sys

root, version, package, signature = sys.argv[1:]


def read(path):
    with open(path, encoding="utf-8") as file:
        return file.read()


def sections(name):
    """The text under each '## ' heading of a changelog, by version, in the order of the file."""
    parts = re.split(r"^## (.*)$", read(os.path.join(root, name)), flags=re.MULTILINE)
    return {heading.strip(): body.strip() for heading, body in zip(parts[1::2], parts[2::2])}


english, spanish = sections("CHANGELOG.md"), sections("CHANGELOG.es.md")
for name, has, other in (("CHANGELOG.es.md", spanish, english), ("CHANGELOG.md", english, spanish)):
    for missing in (v for v in other if v not in has):
        sys.exit(f"update-manifest: {name} has no '## {missing}' section")

# 0 until the session service has a version of its own.
service = re.search(
    r"^pub const SERVICE_VERSION: u32 = (\d+);",
    read(os.path.join(root, "crates/kyra-protocol/src/lib.rs")),
    flags=re.MULTILINE,
)
manifest = {
    "version": version,
    "service": int(service[1]) if service else 0,
    "package": os.path.basename(package),
    "signature": read(signature).strip(),
    "notes": [{"version": v, "en": text, "es": spanish[v]} for v, text in english.items()],
}
print(json.dumps(manifest, separators=(",", ":")))
PY
