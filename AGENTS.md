# AGENTS.md — engineering guide for Local Remote Desktop

This file is for coding agents and contributors working on this repository.

## Product

LAN-only remote desktop for Windows 10/11 and Linux (X11). No cloud, no relay,
no telemetry, no internet at runtime. Binary names: `lrdd` (host agent) and
`lrd` (controller CLI). Repository: `Hesam-259/Local-Remote-Desktop`.

## Architecture (short)

- Rust workspace, one crate per concern (`crates/*`). Dependency direction:
  `lrd-proto` → `lrd-crypto` / `lrd-codec` / `lrd-platform` / `lrd-net` →
  `lrd-core` → `lrd-gui` (`lrd-desktop`), `lrdd`, `lrd`.
- Primary UI is the Slint desktop application `lrd-desktop` (`crates/lrd-gui`).
- Transport: QUIC (`quinn` 0.11) over TLS 1.3 (`rustls` 0.23, `ring` provider),
  ALPN `lrd/1`, mutual authentication with self-signed Ed25519 certificates.
  Device ID = lowercase hex SHA-256 of the SPKI DER; the same key signs the
  certificate, so TLS authentication proves device identity.
- Control plane: newline-delimited JSON `ControlMessage` on one bidirectional
  stream. Media plane: QUIC datagrams carrying fragmented MJPEG frames
  (28-byte header, max 1100 payload bytes per chunk, keyframe-only codec,
  reassembler keeps at most 8 incomplete frames and drops the oldest).
- Discovery: signed JSON packets over UDP 47820 to 255.255.255.255, multicast
  239.255.42.89 and 127.0.0.1. Signature covers every field; the device ID must
  equal the hash of the embedded public key.
- Host authorization is the only security boundary: `lrd-core::auth::evaluate`
  computes the granted permissions, `lrd-core::host` enforces them on every
  message. Never rely on the controller UI for security.
- Platform code is behind `lrd-platform` traits (`Capture`, `Input`,
  `Clipboard`); keep OS APIs out of networking/core code.

Detailed docs: `ARCHITECTURE.md`, `NETWORKING.md`, `SECURITY.md`,
`TECHNOLOGY_DECISIONS.md`.

## Conventions

- Rust edition 2021, stable toolchain. Keep dependencies minimal; justify each
  new crate in `TECHNOLOGY_DECISIONS.md`.
- Errors: `thiserror` in libraries, `Result<_, String>` at binary boundaries.
  Never panic on user or network input. Never log passwords, keys, clipboard
  contents or file data.
- No `unsafe` unless required for OS interop (`libc` SHM, Win32). Keep it small
  and comment the invariant.
- Protocol changes must bump `PROTOCOL_VERSION` or stay backward compatible.
  Update `lrd-proto` tests.
- All user-visible strings go through `crates/lrd-core/src/i18n.rs` (en + fa).
  Every key must have both translations (test enforces it).
- The synthetic backend (`lrd-platform::synthetic`) is for tests/diagnostics
  only; never make it the default.

## Build and test

```bash
cargo build --workspace
cargo test --workspace          # 75 tests: unit + loopback integration + CLI + GUI smoke (needs display)
cargo check -p lrd-platform --target x86_64-pc-windows-msvc   # Windows type check
```

Requirements: Rust stable, a C compiler, `make` (for `ring`). No X11/Wayland
development headers are needed (pure-Rust `x11rb`). See `BUILD.md`.

## Platform-specific requirements

- **Linux X11**: `x11rb` pure-Rust connection (no `libxcb`), XShm with
  `GetImage` fallback, XTest input. `DISPLAY` must be set.
- **Linux Wayland**: detected and reported as unsupported. Do not bypass portal
  restrictions; a real implementation needs XDG Desktop Portal + PipeWire.
- **Windows**: GDI capture, `SendInput`/`SetCursorPos`, clipboard, monitors.
  Runs as a normal user; no service, no secure-desktop capture. Windows code
  type-checks with the MSVC target but has not been run on real hardware yet.

## Security requirements

- Only TLS-authenticated device IDs are trusted. Claimed IDs in `Hello` must
  match the certificate identity.
- Passwords are stored only as Argon2id PHC strings and compared through
  `lrd-crypto::verify_password`. Rate limit: 5 failures per IP → 60 s lockout.
- Pairing code = 6 digits derived from both device IDs (SHA-256), verified in
  constant time; pairing also needs local approval on the host.
- File names are sanitized (`lrd-core::files`), files are never overwritten,
  transfers are verified with SHA-256, paths cannot escape the receive dir.
- Blocking a device revokes trust immediately. Security log never stores
  secrets.

## Performance rules

- Bound every queue: datagram receive buffer 8 MiB, reassembler ≤ 8 frames,
  control line ≤ 256 KiB, frame queues are drop-on-full (`send_datagram`).
- No unbounded retries or allocations per frame beyond the encoded buffer.
- Capture runs on a dedicated thread; encoding and JPEG quality/scale/FPS adapt
  once per second from drop ratio and bitrate budget.
- Measure before optimizing; record hardware and method in `PERFORMANCE.md`.
  Never invent benchmark numbers.

## Packaging and release

- `packaging/linux/*.sh` build `.deb`, `.rpm`, AppImage; `packaging/windows/*`
  build a portable zip and an Inno Setup installer. **These scripts have not
  been executed yet** — verify them on real machines before shipping and then
  update `INSTALLATION.md`.
- CI (`.github/workflows/ci.yml`) runs fmt check, clippy `-D warnings`, tests
  under Xvfb, `.deb`/AppImage builds on Linux, and build/tests/portable ZIP/
  Inno Setup on Windows.
- Git: work on a feature branch, commit logically, never commit `target/`,
  secrets or config files. Push via the connected repository tooling.

## Current gaps to pick up next (0.2.0)

1. Real hardware verification of X11 capture/input/clipboard and Windows
   capture/input; two-machine LAN and reconnect tests.
2. Wayland portal + PipeWire backend, audio streaming, H.264 hardware codecs,
   Linux Secret Service keyring, hotkey/notification settings.
3. Installer/package scripts executed on real Windows 10/11, Mint, Ubuntu
   (`.deb` built and smoke-tested in the development environment only).
4. Signed release artifacts and a recorded `cargo audit` run.
