#!/bin/sh
# Prints update.json, what a release says about itself: its version, the version of the session service, its package,
# the package's signature and the text of every version in CHANGELOG.md and CHANGELOG.es.md, newest first.
# It fails when the app would refuse what it prints: the limits are read from the app's source.
#   scripts/update-manifest.sh <version> <package-file> <signature-file>
set -eu

[ $# -eq 3 ] || { echo "usage: $0 <version> <package-file> <signature-file>" >&2; exit 64; }
root="$(cd "$(dirname "$0")/.." && pwd)"

exec python3 - "$root" "$@" <<'PY'
import json, math, os, re, sys

root, version, package, signature = sys.argv[1:]


def fail(reason):
    sys.exit(f"update-manifest: {reason}")


def read(path):
    with open(path, encoding="utf-8") as file:
        return file.read()


def limit(name, file):
    """A limit of the app, as its source declares it: a number or a product of numbers, in bytes unless it counts."""
    path = f"apps/desktop/src-tauri/src/update/{file}"
    found = re.search(rf"^const {name}: \w+ = ([0-9 *]+);", read(os.path.join(root, path)), flags=re.MULTILINE)
    if not found:
        fail(f"cannot read {name} in {path}")
    return name, math.prod(map(int, found[1].split("*")))


def within(what, size, of, unit=" bytes"):
    name, most = of
    if size > most:
        fail(f"{what} {size}{unit}, over {name} ({most}): the app would refuse this release")


def is_version(text):
    """Whether the app reads `text` as a version: semver, as its `semver` crate takes it. No leading zeros, each of
    the three numbers in a u64, and an optional pre-release and build."""
    number = r"(0|[1-9][0-9]*)"
    before = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
    build = r"[0-9A-Za-z-]+"
    found = re.fullmatch(
        rf"{number}\.{number}\.{number}(?:-{before}(?:\.{before})*)?(?:\+{build}(?:\.{build})*)?", text
    )
    return found is not None and all(int(part) < 2**64 for part in found.groups())


def sections(name):
    """The text under each '## <version>' heading of a changelog, by version, in the order of the file."""
    parts = re.split(r"^## (.*)$", read(os.path.join(root, name)), flags=re.MULTILINE)
    found = {}
    for heading, body in zip(parts[1::2], parts[2::2]):
        v, body = heading.strip(), body.strip()
        if not is_version(v):
            fail(f"{name} has '## {v}', which is not a version")
        if v in found:
            fail(f"{name} has '## {v}' more than once")
        if not body:
            fail(f"{name} has no text under '## {v}'")
        found[v] = body
    return found


english, spanish = sections("CHANGELOG.md"), sections("CHANGELOG.es.md")
for name, has, other in (("CHANGELOG.es.md", spanish, english), ("CHANGELOG.md", english, spanish)):
    for missing in (v for v in other if v not in has):
        fail(f"{name} has no '## {missing}' section")
if version not in english:
    fail(f"the changelogs have no '## {version}' section")

if not os.path.isfile(package):
    fail(f"there is no package file {package}")
if not os.path.isfile(signature):
    fail(f"there is no signature file {signature}")
signed = read(signature).strip()
if not signed:
    fail(f"the signature file {signature} is empty")


def bytes_of(text):
    return len(text.encode("utf-8"))


max_version = limit("MAX_VERSION", "manifest.rs")
max_note = limit("MAX_NOTE", "manifest.rs")
for v in english:
    within(f"the version {v} is", bytes_of(v), max_version)
    within(f"the English text of {v} is", bytes_of(english[v]), max_note)
    within(f"the Spanish text of {v} is", bytes_of(spanish[v]), max_note)
within("there are", len(english), limit("MAX_NOTES", "manifest.rs"), " versions")
within("the package's name is", bytes_of(os.path.basename(package)), limit("MAX_PACKAGE", "manifest.rs"))
within("the signature is", bytes_of(signed), limit("MAX_SIGNATURE", "manifest.rs"))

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
    "signature": signed,
    "notes": [{"version": v, "en": text, "es": spanish[v]} for v, text in english.items()],
}
printed = json.dumps(manifest, separators=(",", ":")) + "\n"
within("update.json is", bytes_of(printed), limit("MAX_BODY", "mod.rs"))
sys.stdout.write(printed)
PY
