# Packaging guide

## What exists and what was executed here

| Script | Output | Executed in this environment? |
|---|---|---|
| `packaging/linux/build-deb.sh` | `packaging/out/lrd_0.2.0_amd64.deb` | **Yes** — built, inspected (`dpkg-deb -I/-c`), extracted, `lrd-desktop --version` and `--scenario smoke` passed from the extracted tree |
| `packaging/linux/build-appimage.sh` | `packaging/out/LRD-0.2.0-x86_64.AppImage` | No (needs `linuxdeploy`; configured in CI) |
| `packaging/linux/build-rpm.sh` | RPM via `rpmbuild` | No (`rpmbuild` absent here; requires rpm-build) |
| `packaging/windows/build-portable.ps1` | `LRD-0.2.0-windows-x64-portable.zip` | No (no Windows; configured in CI) |
| `packaging/windows/lrd.iss` | Inno Setup installer `.exe` | No (no Windows/Inno Setup here; configured in CI) |

All package builds need the release binaries first:
`cargo build --release --workspace`.

## Linux package contents

Every Linux package installs:

- `/usr/bin/lrd-desktop` (GUI), `/usr/bin/lrdd`, `/usr/bin/lrd`
- `/usr/share/applications/lrd-desktop.desktop`
- `/usr/share/icons/hicolor/{32,64,128,256}x{...}/apps/lrd.png`
- `/usr/share/doc/lrd/` (README, USER_GUIDE, INSTALLATION, TROUBLESHOOTING, SECURITY)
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

- Installer: `lrd-desktop.exe`, `lrd.exe`, `lrdd.exe`, `lrd.ico`, docs; Start-menu
  shortcuts, optional desktop shortcut and startup shortcut (`--start-minimized`);
  uninstaller. Per-user install (`PrivilegesRequired=lowest`), no service, no HKLM
  writes. Configuration in `%APPDATA%\lrd` is preserved on uninstall.
- Portable ZIP: same binaries and docs plus `START-HERE.txt`.
- Binaries and installers are **unsigned** (no code-signing certificate).

```powershell
cargo build --release --workspace
.\packaging\windows\build-portable.ps1
iscc packaging\windows\lrd.iss   # Inno Setup 6 on PATH
```

## CI

`.github/workflows/ci.yml` runs on `ubuntu-22.04` and `windows-latest`:

- Linux: fmt, clippy `-D warnings`, build, `xvfb-run -a cargo test --workspace`,
  release build, `.deb` and AppImage builds, artifact upload.
- Windows: release build, `cargo test --workspace`, portable ZIP, Inno Setup installer,
  artifact upload.

CI results are not available locally; check the GitHub Actions run after pushing.

## Licensing note for redistribution

`crates/lrd-gui` is declared `GPL-3.0-only` (Slint/winit stack), while the other crates
declare `MIT` through the workspace. Review the combined licensing before shipping
binaries publicly. The bundled Vazirmatn fonts are under the SIL Open Font License
(`crates/lrd-gui/fonts/OFL.txt`).
