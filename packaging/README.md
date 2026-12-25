# Packaging scripts

See [docs/PACKAGING.md](../docs/PACKAGING.md) for full details and execution status.

| Script | Output | Status in this environment |
|---|---|---|
| `linux/build-deb.sh` | `packaging/out/lrd_<version>_amd64.deb` | Built and smoke-tested from extracted package |
| `linux/build-appimage.sh` | `packaging/out/LRD-<version>-x86_64.AppImage` | Provided; runs in CI (downloads `linuxdeploy`) |
| `linux/build-rpm.sh` | RPM in `packaging/out/rpm/RPMS/x86_64/` | Provided; needs `rpmbuild` |
| `windows/build-portable.ps1` | `packaging/out/LRD-<version>-windows-x64-portable.zip` | Provided; runs in Windows CI |
| `windows/lrd.iss` | Inno Setup `.exe` installer | Provided; runs in Windows CI |

Release metadata is produced by `python3 tools/make_release_metadata.py --out packaging/out <files>`:
it writes `SHA256SUMS`, a Cargo.lock-based SBOM (`lrd-<version>-sbom.cdx.json`) and a
`licenses/` folder. CI runs it for Linux and Windows packages and verifies checksums.

Build the release binaries first: `cargo build --release --workspace`.
Set `LRD_SKIP_BUILD=1` for the Linux scripts to reuse existing release binaries.

Notes:
- Windows binaries/installers are unsigned (no code-signing certificate).
- No Windows service is registered: desktop capture and input must run in the
  interactive user session (Session 0 cannot access the desktop).
- The optional systemd **user** unit `lrd-host.service` is installed but not enabled.
- Uninstall removes binaries, desktop entry and icons; user configuration
  (`~/.config/lrd` / `%APPDATA%\lrd`) is preserved unless deleted manually.
