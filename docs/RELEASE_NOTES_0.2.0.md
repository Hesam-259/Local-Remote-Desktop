# Release notes — Local Remote Desktop 0.2.0

Date: 2026-12-24. Graphical desktop release.

## Highlights

- New Slint graphical application **`lrd-desktop`** (software renderer) with Dashboard,
  Devices, Host, Settings, Diagnostics and Session viewer, system tray, dark/light/system
  themes, English and Persian with correct RTL layout.
- Real host↔controller verification under X11: GUI host + GUI controller scenario,
  GUI tour with 15 real screenshots, and CLI controller against the GUI host.
- Bidirectional file transfer (upload/download), X11 clipboard, bounded automatic
  reconnection, DPAPI identity protection on Windows, XDG/HKCU autostart.
- Host ends active sessions when a device is blocked or loses trust (covered by a new
  integration test).
- Workspace is `cargo fmt` clean and `cargo clippy --all-targets -- -D warnings` clean.
- 75 automated tests pass (unit, loopback QUIC/TLS integration, X11 clipboard,
  CLI, GUI smoke under X11).
- Linux `.deb` built and smoke-tested from the extracted package; packaging scripts and
  CI workflow updated for the GUI.

## Not included in this release

- Audio streaming (no capture/playback pipeline).
- H.264/HEVC/AV1 and hardware encoding; MJPEG remains the codec.
- Wayland native capture/input (XDG Desktop Portal + PipeWire). Wayland is detected and
  reported as unsupported.
- OS keyring/Secret Service for the identity key (Windows DPAPI is implemented).
- Hotkey/notification settings and log-management UI.
- Real-hardware runtime verification on Windows and physical Linux desktops;
  real `.rpm`, AppImage and Windows installer builds (configured in CI, not run here).
- Signed binaries/installers.

See [PLATFORM_LIMITS.md](PLATFORM_LIMITS.md), [TESTING.md](../TESTING.md) and
[AUDIT.md](AUDIT.md) for details.
