# Local Remote Desktop (LRD)

A lightweight, LAN-only remote desktop for Windows 10/11 and Linux X11, written in Rust
with a Slint desktop GUI. Peers are discovered on the local network over UDP and connect
directly with QUIC and TLS 1.3 — no cloud, no relay, no account, no telemetry.

**Version 0.2.0 — graphical desktop release.**

![Dashboard, dark theme](docs/screenshots/01-dashboard-dark-en.jpg)

More real screenshots (captured from the running application under Xephyr/X11) are in
[`docs/screenshots/`](docs/screenshots). See [docs/PLATFORM_LIMITS.md](docs/PLATFORM_LIMITS.md)
for the exact list of tested and untested paths.

## What the application does

| Area | State in 0.2.0 |
|---|---|
| Graphical application `lrd-desktop` (Slint, software renderer) | Implemented; smoke scenario executed under X11 (Xephyr/Xvfb); CI runs fmt, clippy, build and tests on Linux and Windows |
| Dashboard, device discovery list, trusted/favorite/recent devices, manual IP connect | Implemented; wired to the real backend |
| Connection workflow: approval prompt, password, 6-digit pairing, trusted device, unattended access | Implemented and exercised in real host/controller sessions |
| Remote viewer: live frames, mouse/keyboard input, fullscreen, scaling, monitor selection, quality/FPS controls, clipboard, file transfer, chat, recording, reconnect/disconnect, session metrics | Implemented in the GUI and connected to the real session backend |
| Host control screen: enable/disable hosting, incoming approval dialog, trust/block/revoke, permissions, unattended settings, security log, active sessions | Implemented |
| Settings: device name, language (English/Persian RTL), theme (dark/light/system), network port, security/password/permissions/clipboard/files, streaming (FPS/quality/bitrate), audio notice, diagnostics, startup, About | Implemented; changes persist to the config file. Global hotkeys, OS notifications and log-management UI are not implemented. |
| System tray: open, start/stop hosting, status, settings, quit | Implemented with Slint's tray API; with `--no-tray` or no tray the window still works and closing it quits the application cleanly |
| File transfer (upload and download, one transfer at a time, progress, SHA-256, no overwrite, path sanitization, size limits) | Implemented; loopback integration tests for upload/download/reject; transfers are not cancellable in 0.2.0; GUI upload/download handlers wired |
| Automatic reconnect with bounded exponential backoff (5 attempts: 1,2,4,8,16 s) | Implemented in `lrd-core::reconnect` and used by the GUI controller; not after deliberate disconnect or auth failure |
| Clipboard sync on Linux X11 | Implemented (`x11_clipboard.rs`, X11 selection protocol with a background thread); tested in-process on Xvfb/Xephyr |
| Clipboard sync on Windows | Implemented with Win32 clipboard APIs; built and unit-tested on the Windows CI runner, not run on a physical Windows desktop here |
| Windows persistence: DPAPI-protected identity key, registry Run key | Implemented; built and tested on the Windows CI runner, not verified on a physical Windows machine here |
| Linux persistence: identity file with mode 0600, XDG autostart entry | Implemented and exercised on Linux |
| Screen capture / input: Linux X11 (XShm/GetImage, XTest, RandR), Windows (GDI BitBlt, SendInput, EnumDisplayMonitors) | Implemented; X11 capture/input tested against Xephyr (virtual X11), not a physical monitor; Windows code built and tested on the CI runner, not exercised on a Windows desktop |
| Video: MJPEG, fragmentation over QUIC datagrams, adaptive quality/scale/FPS, dropped-frame handling | Implemented and tested |
| Audio streaming | **Not implemented.** The permission bit and config flag exist; there is no capture/playback pipeline and no working audio UI control. |
| H.264 / HEVC / AV1, hardware encoders | **Not implemented.** Protocol enum values exist; negotiation only accepts MJPEG and reports unsupported codecs clearly. |
| Wayland screen capture / input (XDG Desktop Portal + PipeWire) | **Not implemented.** Wayland is detected and reported with a clear message; XWayland is not used to bypass Wayland's security model. |
| OS keyring / Secret Service | **Not implemented.** Linux uses a 0600 identity file; Windows uses DPAPI for the identity. |

The CLI (`lrd`) and headless host agent (`lrdd`) remain available for diagnostics and
automation. The graphical application is the primary product.

## Install and run

Packages and installers are produced by the scripts in `packaging/` (and built as
GitHub Actions artifacts). See [INSTALLATION.md](INSTALLATION.md) for exact steps on
Linux Mint 22.3 Cinnamon, Ubuntu, Windows 10 and Windows 11.

- **Debian/Ubuntu/Mint**: `sudo apt install ./lrd_0.2.0_amd64.deb`, then start
  **Local Remote Desktop** from the menu (or run `lrd-desktop`).
- **Running from source**: `cargo build --release --workspace`, then
  `./target/release/lrd-desktop`.

Allow UDP ports **47820** (discovery) and **47821** (sessions) on private networks in
your firewall when prompted.

## First session

1. On the computer to be controlled, open **Local Remote Desktop** → **Host** and turn
   remote access on. Note the device name and the 6-digit pairing code.
2. On the other computer, open the **Devices** page or click **Connect**, pick the host
   from the discovered list or type its IP address, and choose an authentication method
   (approval, password, or pairing code).
3. On the host, approve the incoming request in the dialog (or use a configured trusted
   device, password or unattended policy).
4. The viewer opens with the remote screen. Use the toolbar for clipboard, files, chat,
   recording, scaling, monitor selection, quality and reconnect/disconnect.

Detailed instructions: [USER_GUIDE.md](USER_GUIDE.md),
[docs/HOST_GUIDE.md](docs/HOST_GUIDE.md), [docs/CONTROLLER_SETUP.md](docs/CONTROLLER_SETUP.md),
[NETWORKING.md](NETWORKING.md).

## Build, test and package

```sh
cargo build --release --workspace        # lrd-desktop, lrd, lrdd
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features    # 80 tests; GUI smoke and X11 tests need DISPLAY
xvfb-run -a cargo test --workspace --all-features   # headless Linux
cargo audit                              # 0 vulnerabilities (see TESTING.md for warnings)
packaging/linux/build-deb.sh             # .deb
packaging/linux/build-appimage.sh        # AppImage
packaging/linux/build-rpm.sh             # RPM (needs rpmbuild)
packaging/windows/build-portable.ps1     # Windows portable ZIP
iscc packaging/windows/lrd.iss           # Windows installer (Inno Setup 6)
```

See [BUILD.md](BUILD.md), [TESTING.md](TESTING.md), [docs/PACKAGING.md](docs/PACKAGING.md)
and [CI workflow](.github/workflows/ci.yml).

## Security model (short)

- Mutual TLS 1.3 with self-signed device certificates whose public key hash is the device ID.
- Ed25519 identity keys; Argon2id password hashes; rate limiting and lockout.
- No automatic approval of unknown devices. Unattended access requires explicit configuration.
- File names sanitized, no overwrite, SHA-256 verified, size limited.
- Host re-checks block/revoke policy during a session and ends the session when it changes.
- Passwords, keys and file contents are never written to logs.

Read [SECURITY.md](SECURITY.md) before exposing a host on an untrusted network.

## Known limitations

- Audio streaming, H.264/hardware encoding, Wayland native capture/input, OS keyring
  integration and global hotkeys/notifications/log UI are not implemented; these are
  not exposed as working controls. See [docs/PLATFORM_LIMITS.md](docs/PLATFORM_LIMITS.md).
- Physical two-machine Windows/Linux runtime verification could not be performed in the
  development environment; CI compiles and tests Windows code but cannot test its
  interactive desktop capture. Manual steps are in [TESTING.md](TESTING.md).
- Binaries and installers are unsigned.
- File transfers cannot be cancelled once started; only one transfer runs at a time.
- Installers/packages (`.deb`, AppImage, RPM, portable ZIP, Inno Setup) are built by
  CI as unsigned artifacts; installation was not exercised on a clean Windows VM or
  physical Linux desktop in the development environment.

## License

This repository uses a split license structure:

- `lrd-gui` and the combined `lrd-desktop` application: **GPL-3.0-only** — full text in
  [`LICENSE`](LICENSE). This is required because Slint 1.18.1 is used under its
  GPL-3.0-only option.
- Core library crates and the `lrd`/`lrdd` binaries: **MIT** — full text in
  [`LICENSE-MIT`](LICENSE-MIT).
- Third-party dependencies and the bundled Vazirmatn fonts (SIL OFL 1.1): see
  [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) and
  `crates/lrd-gui/fonts/OFL.txt`.

Linux packages include both license texts, the third-party license summary and the
OFL notice. Do not redistribute the combined graphical application under MIT only.

## Documentation index

- [INSTALLATION.md](INSTALLATION.md) — per-OS installation and first run
- [USER_GUIDE.md](USER_GUIDE.md) — every screen and workflow
- [docs/HOST_GUIDE.md](docs/HOST_GUIDE.md) — hosting setup and security
- [docs/CONTROLLER_SETUP.md](docs/CONTROLLER_SETUP.md) — connecting to a host
- [NETWORKING.md](NETWORKING.md) — LAN discovery, ports, firewall, manual IP
- [SECURITY.md](SECURITY.md) — security model, review and tests
- [TROUBLESHOOTING.md](TROUBLESHOOTING.md)
- [BUILD.md](BUILD.md) · [TESTING.md](TESTING.md) · [docs/PACKAGING.md](docs/PACKAGING.md)
- [ARCHITECTURE.md](ARCHITECTURE.md) · [TECHNOLOGY_DECISIONS.md](TECHNOLOGY_DECISIONS.md)
- [PERFORMANCE.md](PERFORMANCE.md) · [CHANGELOG.md](CHANGELOG.md) ·
  [docs/RELEASE_NOTES_0.2.0.md](docs/RELEASE_NOTES_0.2.0.md)
- [docs/PLATFORM_LIMITS.md](docs/PLATFORM_LIMITS.md) · [docs/AUDIT.md](docs/AUDIT.md) ·
  [docs/NAMING.md](docs/NAMING.md) · [CONTRIBUTING.md](CONTRIBUTING.md)
