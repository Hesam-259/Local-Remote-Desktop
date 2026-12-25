# Technology decisions

Each decision lists the alternatives considered and the reason for the choice.
Decisions are revisitable; update this file when one changes.

## Language: Rust (stable, edition 2021)

Alternatives: C++ (Qt), Go, C#. Rust gives memory safety without a GC,
predictable latency, first-class cross-platform system bindings and one
codebase for both OSes. `cargo` provides reproducible builds and tests.
Chosen.

## UI technology — Slint chosen (0.2.0)

0.1.0 was headless. The evaluation was:

| Option | Memory | Startup | RTL | Packaging | Notes |
|---|---|---|---|---|---|
| **Slint** | Very low | Fast | Yes (layout direction) | Cargo-only, few system deps | Rust-native, declarative UI, pure software renderer available. **Recommended next step.** |
| Tauri 2 | Higher (WebView2/WebKitGTK process) | Medium | Yes (HTML/CSS) | Needs WebView runtime on Linux | Good if a web UI team exists; heavier runtime. |
| Qt 6 | Medium-high | Medium | Yes | C++/QML toolchain, license considerations | Mature but adds a non-Rust toolchain. |
| egui/eframe | Low | Fast | Limited (needs manual RTL) | Cargo | Simple immediate-mode UI, weaker accessibility/RTL. |
| Electron | Very high | Slow | Yes | Huge bundle | Rejected: heavyweight. |

The CLI already exposes every operation the GUI needs through `lrd-core`, and
all user strings live in `lrd-core/src/i18n.rs` with an `rtl` flag, so Slint
can be added without touching the engine.

## Transport: QUIC (`quinn` 0.11) + rustls 0.23 (TLS 1.3, `ring`)

Alternatives:
- **TCP + TLS**: simple, but head-of-line blocking means a dropped video packet
  delays input; would need a custom media protocol layered on TCP.
- **WebRTC**: built for NAT traversal; data channels and media need heavy
  dependencies, and direct-LAN use means disabling STUN/TURN anyway.
- **Raw UDP + custom crypto**: rejected (do not roll your own transport or
  cryptography).
- **QUIC**: TLS 1.3 built in, reliable streams for control/files, datagrams for
  media, congestion control, keep-alive, connection IDs that survive address
  changes. `quinn` is the maintained Rust implementation.

`ring` is used instead of `aws-lc-rs` to avoid the extra CMake/NASM build
dependency on Linux. Datagrams above the path MTU are not possible, so frames
are fragmented into ≤ 1100-byte chunks by the application.

## Discovery: custom signed UDP broadcast/multicast

Alternatives: mDNS/DNS-SD (`mdns-sd`), SSDP, broadcast-only.
mDNS is the standard but adds DNS packet parsing and responder dependencies,
and many networks filter multicast. The chosen protocol is small, signed
(Ed25519) and uses three paths: limited broadcast, IPv4 multicast
239.255.42.89, and loopback. A device ID cannot be spoofed without the private
key. mDNS interop is not provided; a future version can add it alongside.

## Authentication: Argon2id, Ed25519 pairing codes

- Password hashing: **Argon2id** via `argon2` 0.5, PHC string storage
  (19 MiB, t=2, p=1). Alternatives bcrypt/scrypt/PBKDF2 are weaker or older.
- Device identity: **Ed25519** (`ed25519-dalek` 3 with `curve25519-dalek` 5.1,
  `rcgen` 0.13). The same key signs the TLS certificate; device ID = SHA-256(SPKI DER).
  The 3.x upgrade was done to remove RUSTSEC-2026-0620 (AVX-512 backend bug present
  in `curve25519-dalek` 4.1.3); the signing key is a 32-byte seed passed to
  `SigningKey::from_bytes`, so the API stayed source-compatible.
- Pairing code: six digits derived from the two device IDs. It is a human
  comparison code on top of TLS-authenticated identities, not a secret.
- Certificate trust: pinned device ID; first contact uses TOFU (recorded in
  config). Self-signed certificates are not chained to a CA by design (LAN-only).

## Video codec: MJPEG first

Alternatives: H.264 via `openh264`, `rav1e`/`dav1d`, hardware codecs.
- MJPEG: pure Rust (`jpeg-encoder`, `zune-jpeg`), no C toolchain, independent
  frames (no reference loss), very low latency, trivial adaptive quality/scale.
  Bandwidth is higher than H.264 (~0.7–1 Mbps at 640×360 synthetic content,
  several Mbps at 1080p desktop).
- H.264: best compatibility and hardware support (NVENC/QSV/VA-API), but adds a
  C/C++ or large Rust dependency, which was not buildable/verifiable in the
  development sandbox. The protocol carries `Codec` negotiation so H.264 can be
  added as an additional encoder/decoder without breaking clients.

## Screen capture and input

- **Linux X11**: `x11rb` with default features disabled (pure-Rust protocol, no
  `libxcb` at build time). XShm for capture with `GetImage` fallback; XTest for
  input; RandR `GetMonitors` for monitors.
- **Linux Wayland**: the XDG Desktop Portal + PipeWire path is not implemented in
  0.2.0 either. It is detected and reported with a clear error; the program does
  not attempt to bypass compositor restrictions or use XWayland as a hidden capture
  path. Exact blockers are listed in `docs/PLATFORM_LIMITS.md`.
- **Windows**: GDI (`BitBlt` + `GetDIBits`) capture and `SendInput`/`SetCursorPos`
  input via `windows-sys` 0.59. GDI works on every Windows 10/11 machine without
  a dedicated GPU and without COM setup; DXGI Desktop Duplication / Windows
  Graphics Capture would add GPU-only paths and COM complexity and can be added
  as optimized backends later. All code builds, passes clippy and tests on the
  Windows CI runner; real desktop capture is still unverified on hardware.

## Platform sandboxing

`lrd-platform` traits isolate OS APIs. The `synthetic` backend exists only for
tests and `--synthetic` diagnostics and is labelled as such.

## Configuration and secrets

Single JSON config file, atomic writes, corrupt file moved aside. Identity file
is 32 raw bytes with mode 0600 on Unix. Windows protects the seed with DPAPI
(`DPAPI1` prefix, `CryptProtectData`/`CryptUnprotectData`). Linux Secret Service
keyring is not used; the 0600 file is the documented fallback (no keyring client
is in the dependency tree).

## Licensing decision (final 0.2.0)

- `lrd-gui` and the combined `lrd-desktop` binary: **GPL-3.0-only**, using Slint
  1.18.1 under its GPL-3.0-only option. Full text in root `LICENSE`.
- Core crates and `lrd`/`lrdd`: **MIT** (`LICENSE-MIT`).
- Third-party crates: listed with declared identifiers in `THIRD_PARTY_LICENSES.md`
  (627 non-workspace packages). All selected alternatives are GPL-3.0-compatible.
- Fonts: Vazirmatn under SIL OFL 1.1 (`crates/lrd-gui/fonts/OFL.txt`).
- Reason: keep the project free/open source without a commercial Slint license and
  without falsely claiming the whole tree is MIT.

## What was rejected

- Electron or a web stack for the core.
- A custom transport/crypto protocol.
- Cloud relay, STUN/TURN, accounts, telemetry.
- Bundling a C/C++ codec in 0.1.0 without being able to build/verify it here.


## 0.2.0 decisions

- **Slint 1.18.1** with `backend-winit`, `renderer-software`, `system-tray`,
  `accessibility`, `compat-1-2`; no WebView, no Node, no system Qt. Chosen for
  low memory, single native binary and Rust-native UI. The GUI crate is
  GPL-3.0-only; other crates stay MIT.
- **RTL rows** use `HorizontalLayout` with per-child `layout-order` instead of
  runtime `flex-direction`, because Slint 1.18 reported binding loops for the
  latter. This keeps Persian RTL layout compiling and predictable.
- **Identity storage**: Windows DPAPI (`CryptProtectData` with `DPAPI1` magic)
  for the Ed25519 seed; Linux mode-0600 file. Linux Secret Service is not yet
  integrated.
- **Reconnection** is a bounded policy in `lrd-core::reconnect` (5 attempts,
  exponential backoff) used by the GUI controller; no retry after deliberate
  disconnect or authentication failure.
- **Not added**: audio, H.264/hardware codecs, Wayland portal/PipeWire, OS
  keyring, custom extra encryption layer over TLS 1.3. Reasons: platform
  libraries/hardware unavailable to verify; TLS 1.3 already provides transport
  confidentiality/integrity.
