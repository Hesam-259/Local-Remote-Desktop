# Changelog

All notable changes are documented here. Format based on Keep a Changelog;
the project uses semantic versioning.

## [0.1.0] — 2026-12-23

First working core release: headless host agent and controller CLI.

### Added

- Rust workspace: `lrd-proto`, `lrd-crypto`, `lrd-codec`, `lrd-platform`,
  `lrd-net`, `lrd-core`, binaries `lrdd` and `lrd`.
- QUIC (`quinn` 0.11) + TLS 1.3 (`rustls`/`ring`) transport with mutual
  Ed25519 device-certificate authentication and pinned device IDs.
- Ed25519 identity (`identity.key`, mode 0600) and device ID derivation.
- Signed UDP discovery (broadcast + multicast 239.255.42.89 + loopback) with
  announce/query/reply and a peer registry.
- Authentication: terminal approval, Argon2id password with per-IP rate limit
  and lockout, pairing with 6-digit derived code, trusted devices, blocking,
  unattended access policy, TOFU records.
- Host-side permission enforcement for view, mouse, keyboard, clipboard, file
  transfer, display, system (remote lock).
- MJPEG codec with frame differencing, integer box downscale and per-second
  adaptive quality/scale/FPS; fragmentation over QUIC datagrams; bounded
  reassembler with latest-frame priority.
- Linux X11 backend via pure-Rust `x11rb`: XShm/GetImage capture, XTest input,
  RandR monitors. Wayland detected and reported as unsupported.
- Windows backend via `windows-sys`: GDI capture, `SendInput`/`SetCursorPos`,
  clipboard, `EnumDisplayMonitors`, `LockWorkStation` (type-checked, not yet
  run on Windows).
- Synthetic test-pattern backend for automated tests.
- File transfer: streaming chunks, SHA-256 verification, no silent overwrite,
  name sanitization, path traversal rejection.
- Clipboard sync, chat, session recording (`.mjpeg`), remote lock request.
- Live controller metrics (FPS, bitrate, QUIC RTT, dropped frames, decode
  time), JSON output mode.
- Security log, connection history, diagnostics, `status`, `discover`,
  `connect`, `pair`, `password`, `trust`, `block`, `history`, `logs` commands.
- English and Persian string table with RTL flag and Persian digits.
- 54 automated tests (unit + loopback integration + CLI).
- Documentation set, CI workflow, packaging scripts (untested).

### Known limitations

- No graphical user interface yet.
- No automatic reconnection.
- Linux: X11 only; no clipboard integration; no Wayland.
- Codec: MJPEG only; no H.264/HEVC/AV1 or hardware codecs.
- Audio not implemented.
- Windows backends not executed on real Windows hardware.
- X11 backends not executed against a real X server.
- OS keyring/DPAPI key protection not implemented.
- Installers/packages not built or tested.
