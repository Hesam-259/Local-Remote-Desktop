# Changelog

All notable changes are documented here. Format based on Keep a Changelog;
the project uses semantic versioning.

## [0.3.0] — 2026-12-25

Hardening and completion release. Protocol version 2.

### Added

- Privacy mode: host sends solid black frames to the controller only (live
  toggle, GUI banner/button, config `privacy_mode`, CLI status). The physical
  monitor is not blanked.
- Remote display resolution change: `SetResolution` protocol message, host
  validation (320–7680), Linux X11 RandR implementation, Windows reports
  `resolution_unsupported`; GUI viewer fields/button and CLI `resolution W H`.
- File transfer cancel: `FileCancel` message, GUI cancel button, CLI support;
  one active transfer per session with explicit slot lifecycle and
  `FileDone` on success, failure and cancel. Resume is rejected with
  `resume_not_supported`.
- Input release: `ReleaseInput` message, GUI release button and canvas
  focus-loss release, Ctrl+Alt+R and F11 viewer-local shortcuts, CLI `release`.
- Log management in CLI: `lrd logs --clear/--rotate/--search/--export/--json`
  and `lrdd --clear-logs/--rotate-logs/--export-logs FILE`.
- Hardened file transfer: 16-byte `LRDFILE2` transfer preamble, safe receiver
  with `create_new`/`linkat` finalization, checksum and size verification,
  bounded receive timeouts, no leftover files on failure.
- Injection-safe platform helpers: pixel format conversion (`pixel.rs`, X11
  visual masks/byte order) and bounded clipboard UTF-16 parsing
  (`clipboard_text.rs`).
- Release metadata: `tools/make_release_metadata.py` generates `SHA256SUMS`,
  a CycloneDX-style SBOM from `Cargo.lock` and bundled license notices; CI
  verifies checksums and uploads them with the packages.
- Hardening regression tests (`crates/lrd-core/tests/hardening.rs`): monitor
  mapping, display permission enforcement, input error dedupe/release/text
  fallback, privacy live toggle, resolution validation/unsupported, file
  transfer cancel/preamble/checksum/recovery and parallel approvals with a
  policy change during approval.

### Changed

- Protocol version 2 (not compatible with 0.2.0 peers).
- Host authentication split into short policy decision, lock-free interactive
  approval (bounded to 4 concurrent prompts, 60 s timeout, cancelled on
  disconnect/shutdown) and short commit that re-reads live config; blocking
  or revoking during a prompt denies that session.
- Connection limit (16) and bounded rate-limiter table (1024 entries, TTL),
  bounded control lines (`LineBuffer`) in transport/client/host, bounded chat
  size (4096 bytes).
- GUI controller session loop is non-blocking: transfers, listing and
  clipboard requests run as tasks with timeouts and cancellation; recording
  refuses overwrite, stops on write error and fsyncs on finish.
- Windows capture uses RAII GDI objects with a top-down DIB section; Windows
  clipboard uses bounded reads and RAII handles. CI actions pinned to commit
  SHAs.
- Version 0.3.0 across workspace, GUI and Windows installer.

### Not included (unchanged)

- Audio streaming, H.264/HEVC/AV1 and hardware codecs, Wayland portal/PipeWire
  capture/input, OS keyring/Secret Service, global OS hotkeys and notifications,
  signed installers, real-hardware Windows/Linux desktop verification.

## [0.2.0] — 2026-12-24 (final hardening 2026-12-25)

Graphical desktop release.

### Fixed in final 0.2.0 hardening (2026-12-25)

- Windows CI compile/clippy failures: `LocalFree` from `Win32::Foundation`,
  `crate::config::restrict_permissions` path, unnecessary `unsafe`, `Default` impls,
  `as_chunks_mut::<4>()` rewrite. Windows fmt/clippy/build/tests now run in CI.
- Handshake `read_msg` in `lrd-core::client` enforces the 256 KiB control-line limit
  and preserves protocol errors; frame reassembler rejects payloads over 1100 bytes.
- File transfers on one session are serialized (`transfer_in_progress` for a
  concurrent offer); dropped downloads remove their `.part` file.
- Closing the window without a tray now saves config, disconnects, stops the host
  and exits; `--start-minimized` only hides when a tray exists.
- `ed25519-dalek` 2.2.0 → 3.0.0, `curve25519-dalek` 4.1.3 → 5.1.0 (removes
  RUSTSEC-2026-0620). `cargo audit`: 0 vulnerabilities, 8 documented
  unmaintained/yanked transitive warnings.
- Added root `LICENSE` (GPL-3.0-only), `LICENSE-MIT` (MIT), `THIRD_PARTY_LICENSES.md`
  and `packaging/linux/copyright`; packages bundle license texts and OFL notice.
- CI split into `linux-checks`, `linux-packages` (DEB/AppImage/RPM),
  `windows-checks`, `windows-packages` (portable ZIP/Inno Setup) and
  `dependency-audit` jobs. The AppImage script now moves the actual
  `Local_Remote_Desktop-x86_64.AppImage` output to
  `packaging/out/LRD-<version>-x86_64.AppImage`, keeps the linuxdeploy helper out
  of `packaging/out`, and fails if the output is missing; CI explicitly verifies
  and uploads the real `.deb`, AppImage and RPM.
- 80 automated tests pass locally (was 75).

### Added

- `crates/lrd-gui`: Slint application `lrd-desktop` with Dashboard, Devices,
  Host, Settings, Diagnostics and Session viewer; system tray; dark/light/system
  themes; English and Persian (RTL) localization.
- GUI connection workflow: approval dialog, password, pairing code, trusted
  device, unattended policy, permission selection and cancellation.
- Viewer controls for scaling/fullscreen, monitor selection, quality/FPS/bitrate,
  clipboard send/get, file upload/download, chat, recording, session stats,
  reconnect and disconnect.
- X11 clipboard implementation (`lrd-platform/src/x11_clipboard.rs`) and tests.
- Bidirectional file transfer helpers and GUI handlers (upload/download).
- Bounded automatic reconnect (`lrd-core/src/reconnect.rs`).
- Windows DPAPI identity protection, UTF-8 text input hook, XDG/HKCU autostart.
- Host live policy: blocking a device or revoking trust ends active sessions.
- GUI smoke/controller/tour scenarios with real screenshots in `docs/screenshots/`.
- New docs: host guide, controller setup, platform limits, packaging guide,
  release notes; updated README/INSTALLATION/USER_GUIDE/TESTING/BUILD.
- Updated packaging scripts and CI (Xvfb GUI tests, `.deb`/AppImage, Windows
  portable ZIP and Inno Setup).

### Changed

- Host `evaluate()` runs under `block_in_place` on multi-thread runtimes so a
  blocking GUI approver does not stall QUIC I/O; control lines and frame
  reassembly are bounded.
- Workspace is clippy-clean with `-D warnings` and formatted.
- 80 automated tests pass.

### Not included

- Audio streaming; H.264/HEVC/AV1 and hardware codecs; Wayland portal/PipeWire
  capture/input; OS keyring/Secret Service; hotkey/notification settings UI;
  signed installers; real-hardware Windows/Linux desktop verification.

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
