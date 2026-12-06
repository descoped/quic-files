#!/usr/bin/env python3
"""Writes cargo-sources.json, the crates of Cargo.lock as Flatpak sources, so the Flatpak builds offline.

Each crate is fetched from static.crates.io and checked against the checksum Cargo.lock already pins; a
config tells cargo to take them from the vendored folder. Every dependency of QuicFiles comes from
crates.io (none from git), which this script checks.

    python3 packaging/flatpak/cargo-sources.py Cargo.lock packaging/flatpak/cargo-sources.json

Run it again whenever Cargo.lock changes.
"""
import json
import sys
import tomllib

CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
VENDOR = "cargo/vendor"


def main(lock_path: str, out_path: str) -> None:
    with open(lock_path, "rb") as f:
        lock = tomllib.load(f)
    sources = []
    for package in lock["package"]:
        source = package.get("source")
        if source is None:
            continue  # a crate of this workspace
        if source != CRATES_IO:
            sys.exit(f"{package['name']} {package['version']} is not from crates.io: {source}")
        name, version, checksum = package["name"], package["version"], package["checksum"]
        dest = f"{VENDOR}/{name}-{version}"
        sources.append({
            "type": "archive",
            "archive-type": "tar-gzip",
            "url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
            "sha256": checksum,
            "dest": dest,
        })
        sources.append({
            "type": "inline",
            "contents": json.dumps({"package": checksum, "files": {}}),
            "dest": dest,
            "dest-filename": ".cargo-checksum.json",
        })
    sources.append({
        "type": "inline",
        "contents": (
            '[source.vendored-sources]\ndirectory = "cargo/vendor"\n\n'
            '[source.crates-io]\nreplace-with = "vendored-sources"\n'
        ),
        "dest": "cargo",
        "dest-filename": "config.toml",
    })
    with open(out_path, "w") as f:
        json.dump(sources, f, indent=1)
        f.write("\n")
    print(f"{len(sources) // 2} crates")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
