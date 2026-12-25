#!/usr/bin/env python3
"""Generate release metadata: SHA-256 checksums, CycloneDX-style SBOM and
bundled license notices.

Usage:
  make_release_metadata.py --out DIR FILE [FILE ...]

The SBOM is derived from Cargo.lock (all locked third-party crates with their
crate checksums) and the checksummed release files. It is a CycloneDX 1.5
JSON document describing the release components; it is not produced by an
external scanner.
"""

import argparse
import hashlib
import json
import os
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LICENSE_FILES = [
    "LICENSE",
    "LICENSE-MIT",
    "THIRD_PARTY_LICENSES.md",
    "crates/lrd-gui/fonts/OFL.txt",
]


def project_version():
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("version") and "=" in line:
                return line.split("=", 1)[1].strip().strip('"')
    return "0.0.0"


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_lock(path):
    packages = []
    cur = None
    with open(path, encoding="utf-8") as f:
        for raw in f:
            line = raw.strip()
            if line == "[[package]]":
                if cur:
                    packages.append(cur)
                cur = {}
                continue
            if cur is None:
                continue
            if "=" not in line:
                continue
            key, value = [p.strip() for p in line.split("=", 1)]
            if key in ("name", "version", "source", "checksum"):
                cur[key] = value.strip('"')
    if cur:
        packages.append(cur)
    return packages


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--sbom-name", default=None)
    ap.add_argument("files", nargs="+")
    args = ap.parse_args()

    out_dir = os.path.abspath(args.out)
    os.makedirs(out_dir, exist_ok=True)
    version = project_version()
    sbom_name = args.sbom_name or f"lrd-{version}-sbom.cdx.json"

    # 1. Checksums for the release files.
    sums = []
    components = [
        {
            "type": "application",
            "name": "lrd-desktop",
            "version": version,
            "properties": [
                {"name": "lrd:component", "value": "workspace release binary"},
                {"name": "lrd:license", "value": "GPL-3.0-only"},
            ],
        }
    ]
    for path in args.files:
        if not os.path.isfile(path):
            print(f"missing release file: {path}", file=sys.stderr)
            sys.exit(1)
        base = os.path.basename(path)
        target = os.path.join(out_dir, base)
        if os.path.abspath(path) != os.path.abspath(target):
            # Keep every checksummed file together so `sha256sum -c` in the
            # output directory verifies all entries.
            shutil.copy2(path, target)
        digest = sha256_file(target)
        sums.append(f"{digest}  {base}")
        components.append(
            {
                "type": "file",
                "name": base,
                "version": version,
                "hashes": [{"alg": "SHA-256", "content": digest}],
                "properties": [
                    {"name": "lrd:size", "value": str(os.path.getsize(target))}
                ],
            }
        )
    sums_path = os.path.join(out_dir, "SHA256SUMS")
    with open(sums_path, "w", encoding="utf-8") as f:
        f.write("\n".join(sorted(sums)) + "\n")

    # 2. Dependency inventory from Cargo.lock.
    for pkg in parse_lock(os.path.join(ROOT, "Cargo.lock")):
        name = pkg.get("name", "")
        ver = pkg.get("version", "")
        if name.startswith("lrd"):
            continue
        entry = {
            "type": "library",
            "name": name,
            "version": ver,
            "purl": f"pkg:cargo/{name}@{ver}",
        }
        if pkg.get("checksum"):
            entry["hashes"] = [{"alg": "SHA-256", "content": pkg["checksum"]}]
        components.append(entry)

    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": "Local Remote Desktop",
                "version": version,
                "licenses": [
                    {"license": {"id": "GPL-3.0-only"}},
                    {"license": {"id": "MIT"}},
                ],
            },
            "tools": [
                {
                    "name": "lrd tools/make_release_metadata.py",
                    "version": version,
                }
            ],
            "properties": [
                {
                    "name": "lrd:note",
                    "value": "Dependency inventory generated from Cargo.lock; not an external vulnerability scan.",
                }
            ],
        },
        "components": components,
    }
    sbom_path = os.path.join(out_dir, sbom_name)
    with open(sbom_path, "w", encoding="utf-8") as f:
        json.dump(sbom, f, indent=2, sort_keys=True)
        f.write("\n")

    # 3. Bundle license notices.
    lic_dir = os.path.join(out_dir, "licenses")
    if os.path.isdir(lic_dir):
        shutil.rmtree(lic_dir)
    os.makedirs(lic_dir, exist_ok=True)
    for rel in LICENSE_FILES:
        src = os.path.join(ROOT, rel)
        if os.path.isfile(src):
            shutil.copy2(src, os.path.join(lic_dir, os.path.basename(rel)))
        else:
            print(f"warning: missing license file {rel}", file=sys.stderr)

    # Checksum the metadata files as well.
    extra = []
    for path in [sbom_path] + [
        os.path.join(lic_dir, n) for n in sorted(os.listdir(lic_dir))
    ]:
        extra.append(f"{sha256_file(path)}  {os.path.relpath(path, out_dir)}")
    with open(os.path.join(out_dir, "SHA256SUMS"), "a", encoding="utf-8") as f:
        f.write("\n".join(extra) + "\n")

    print(f"wrote {sums_path}")
    print(f"wrote {sbom_path} ({len(components)} components)")
    print(f"wrote {lic_dir}")


if __name__ == "__main__":
    main()
