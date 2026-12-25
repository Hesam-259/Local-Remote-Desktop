# Packaging guide

## What exists and what was executed here

| Script | Output | Executed in this environment? |
|---|---|---|
| `packaging/linux/build-deb.sh` | `packaging/out/lrd_0.2.0_amd64.deb` | **Yes** — built, inspected (`dpkg-deb -I/-c`), extracted, `lrd-desktop --version` and `--scenario smoke` passed from the extracted tree |
| `packaging/linux/build-appimage.sh` | `packaging/out/LRD-0.2.0-x86_64.AppImage` (15 MB) | **Yes** — built locally; `--version` and `--no-tray --scenario smoke` (`SMOKE_OK`) passed under Xephyr with `APPIMAGE_EXTRACT_AND_RUN=1` (not FUSE-mounted). Also built by CI. The linuxdeploy helper is kept in `packaging/out/.tools/` and is not uploaded. |
| `packaging/linux/build-rpm.sh` | `packaging/out/lrd-0.2.0-1.x86_64.rpm` | Built by CI (`linux-packages`); not run locally (`rpmbuild` absent here) |
| `packaging/windows/build-portable.ps1` | `LRD-0.2.0-windows-x64-portable.zip` | Built by CI (`windows-packages`) on `windows-latest`; not run locally (no Windows) |
| `packaging/windows/lrd.iss` | Inno Setup installer `.exe` | Built by CI (`windows-packages`) on `windows-latest`; not run locally (no Windows/Inno Setup) |

All package builds need the release binaries first:
`cargo build --release --workspace`.

## Linux package contents

Every Linux package installs:

- `/usr/bin/lrd-desktop` (GUI), `/usr/bin/lrdd`, `/usr/bin/lrd`
- `/usr/share/applications/lrd-desktop.desktop`
- `/usr/share/icons/hicolor/{32,64,128,256}x{...}/apps/lrd.png`
- `/usr/share/doc/lrd/` (README, USER_GUIDE, INSTALLATION, TROUBLESHOOTING, SECURITY,
  `LICENSE` = GPL-3.0-only, `LICENSE-MIT`, `THIRD_PARTY_LICENSES.md`, Vazirmatn OFL)
- `/usr/lib/systemd/user/lrd-host.service` (optional, not enabled)

The `.deb` declares dependencies `libc6, libx11-6, libxcb1, libxkbcommon0,
libfontconfig1` and recommends `libxkbcommon-x11-0`. It runs `gtk-update-icon-cache` and
`update-desktop-database` in maintainer scripts when available.

Typical commands:

```sh
cargo build --release --workspace
./packaging/linux/build-deb.sh
sudo apt install ./packaging/out/lrd_0.2.0_amd64.deb
# or use LRD_SKIP_BUILD=1 to reuse existing release binaries
./packaging/linux/build-appimage.sh
./packaging/linux/build-rpm.sh
```

## Windows package contents

- Installer: `lrd-desktop.exe`, `lrd.exe`, `lrdd.exe`, `lrd.ico`, docs and license
  files; Start-menu shortcuts, optional desktop shortcut and startup shortcut
  (`--start-minimized`); uninstaller. Per-user install (`PrivilegesRequired=lowest`),
  no service, no HKLM writes. Configuration in `%APPDATA%\LRD` (data in
  `%LOCALAPPDATA%\LRD`) is preserved on uninstall.
- Portable ZIP: same binaries and docs (including licenses) plus `START-HERE.txt`.
- Binaries and installers are **unsigned** (no code-signing certificate).

```powershell
cargo build --release --workspace
.\packaging\windows\build-portable.ps1
iscc packaging\windows\lrd.iss   # Inno Setup 6 on PATH
```

## CI

`.github/workflows/ci.yml` runs on `ubuntu-22.04` and `windows-latest`:

Separate jobs so one packaging failure does not hide unrelated checks:

- `linux-checks`: fmt, clippy `-D warnings`, build, `xvfb-run -a cargo test --workspace --all-features`.
- `linux-packages`: release build, `.deb`, AppImage and RPM builds, artifact upload as
  `lrd-linux-x64` (includes `lrd-desktop`, `lrd`, `lrdd`).
- `windows-checks`: fmt, clippy `-D warnings`, build, tests on `windows-latest`.
- `windows-packages`: release build, portable ZIP, Inno Setup installer, artifact
  upload as `lrd-windows-x64`.
- `dependency-audit`: `cargo audit` on the locked dependency graph.

Check the repository's Actions page for the latest run, job results and artifact links.

## Licensing note for redistribution

Licensing structure of the distributed artifacts:

- The combined `lrd-desktop` application and `crates/lrd-gui` are **GPL-3.0-only**
  (`LICENSE`, full GPL-3.0 text), because Slint 1.18.1 is used under its GPL-3.0-only
  option. The `lrd`/`lrdd` binaries and the core library crates are **MIT**
  (`LICENSE-MIT`).
- `THIRD_PARTY_LICENSES.md` lists every non-workspace crate (627 packages as of this
  release) with its declared license identifier, and explains the Slint choice.
- The bundled Vazirmatn fonts are under the SIL Open Font License 1.1
  (`crates/lrd-gui/fonts/OFL.txt`).
- Linux packages place `LICENSE`, `LICENSE-MIT`, `THIRD_PARTY_LICENSES.md` and the OFL
  notice in `/usr/share/doc/lrd/`; Windows packages include them in the docs folder.
- Do not redistribute the combined graphical application under MIT only.
