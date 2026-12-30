// Every place that says Kyra's version says the same one, and CHANGELOG.md has a section for that very version.
// `scripts/bump-version.sh` changes them all at once.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { parseChangelog } from "./notes";

const root = fileURLToPath(new URL("../../../../../../", import.meta.url));
const read = (path: string) => readFileSync(root + path, "utf8");
const first = (text: string, pattern: RegExp) => pattern.exec(text)?.[1] ?? null;

const version = JSON.parse(read("apps/desktop/package.json")).version as string;

describe("the version", () => {
  it("is the same everywhere it is written", () => {
    const found = {
      "tauri.conf.json": JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json")).version,
      "src-tauri/Cargo.toml": first(read("apps/desktop/src-tauri/Cargo.toml"), /^version = "([^"]+)"/m),
      "kyra-gitdir": first(read("crates/kyra-gitdir/Cargo.toml"), /^version = "([^"]+)"/m),
      "kyra-protocol": first(read("crates/kyra-protocol/Cargo.toml"), /^version = "([^"]+)"/m),
      "kyra-sessiond": first(read("crates/kyra-sessiond/Cargo.toml"), /^version = "([^"]+)"/m),
      "kyra-os": first(read("crates/kyra-os/Cargo.toml"), /^version = "([^"]+)"/m),
      "kyra-mcp-proxy": first(read("crates/kyra-mcp-proxy/Cargo.toml"), /^version = "([^"]+)"/m),
      "PKGBUILD pkgver": first(read("packaging/arch/PKGBUILD"), /^pkgver=(\S+)$/m),
      "PKGBUILD pkgver()": first(read("packaging/arch/PKGBUILD"), /printf '(\d+\.\d+\.\d+)\.r/),
      README: first(read("README.md"), /version (\d+\.\d+\.\d+)\./),
    };
    expect(found).toEqual(Object.fromEntries(Object.keys(found).map((place) => [place, version])));
  });

  it("has its own section in CHANGELOG.md, whichever of its numbers changed", () => {
    const sections = parseChangelog(read("CHANGELOG.md")).map((note) => note.version);
    expect(sections).toContain(version);
  });
});

describe("the Spanish changelog", () => {
  it("has a section for every version of the English one, in the same order", () => {
    const versions = (path: string) => parseChangelog(read(path)).map((note) => note.version);
    expect(versions("CHANGELOG.es.md")).toEqual(versions("CHANGELOG.md"));
  });
});
