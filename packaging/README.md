# Packaging

**These scripts have not been executed or tested in 0.1.0.** They describe the
intended release artifacts; verify every script on a real Windows 10/11,
Linux Mint and Ubuntu machine before publishing packages, and update
`INSTALLATION.md` with the verified steps.

| Script | Output |
|---|---|
| `packaging/linux/build-deb.sh` | `packaging/out/lrd_<version>_amd64.deb` |
| `packaging/linux/build-rpm.sh` | RPM built with `rpmbuild` from `packaging/out/rpm` |
| `packaging/linux/build-appimage.sh` | `packaging/out/LRD-<version>-x86_64.AppImage` |
| `packaging/windows/build-portable.ps1` | `packaging\out\LRD-<version>-windows-x64-portable.zip` |
| `packaging/windows/lrd.iss` | Inno Setup installer definition (`.exe`) |

Build the release binaries first (`cargo build --release --workspace`).

Notes:
- The Windows binaries are unsigned (no code-signing certificate is available).
  Do not claim they are signed.
- The AppImage script downloads `linuxdeploy` at build time; the application
  itself never needs the internet.
- No systemd service, driver or HKLM registry key is used; the host agent is a
  per-user interactive application.
- Uninstall must remove binaries, desktop entry and (optionally, only with user
  consent) the user's configuration directory.
