# Local Remote Desktop (LRD)

A lightweight, LAN-only remote desktop for Windows and Linux, written in Rust.
It discovers peers on the local network over UDP, connects directly with QUIC
and TLS 1.3 (no cloud, no relay, no internet at runtime), streams the real
desktop as video and injects real mouse and keyboard input.

> **Status: 0.1.0 — core engine works, headless only.**
> Read [What is implemented](#what-is-implemented) carefully. This release is a
> working host agent + controller CLI with a tested session engine (54 automated
> tests: unit, loopback integration and CLI). There is no graphical user
> interface yet, Linux support is X11 only, and audio is not implemented.
> Nothing in this file is claimed without evidence; see
> [TESTING.md](TESTING.md) and [PERFORMANCE.md](PERFORMANCE.md).

## What is implemented

| Area | State |
|---|---|
| QUIC + TLS 1.3 transport with mutual device-certificate authentication | Implemented, tested (loopback) |
| Ed25519 device identity; device ID = SHA-256 of the public key | Implemented, tested |
| LAN discovery (UDP broadcast + multicast + loopback, signed packets) | Implemented, tested |
| Automatic discovery without internet | Implemented, tested |
| Manual connection by IP / host name / port | Implemented, tested (CLI) |
| Approval-based connection (host prompt in terminal) | Implemented, tested |
| Password authentication, Argon2id hashing, rate limiting, lockout | Implemented, tested |
| Trusted-device pairing with 6-digit code, revocation, blocking | Implemented, tested |
| Unattended access (password + trusted device) | Implemented, tested |
| Per-session permission enforcement on the host | Implemented, tested |
| Video capture — Windows (GDI `BitBlt`) | Implemented, type-checked for `x86_64-pc-windows-msvc`, **not run on Windows yet** |
| Video capture — Linux X11 (`XShm` / `GetImage`) | Implemented, **not run against a real X server yet** |
| Video encoding — MJPEG (pure Rust), frame differencing, adaptive quality/scale/FPS | Implemented, tested |
| Fragmentation over QUIC datagrams, latest-frame reassembly | Implemented, tested |
| Mouse and keyboard injection — Windows `SendInput`, Linux XTest | Implemented, type-checked (Windows) / compiled (Linux), **not run on a real desktop yet** |
| Input state cleanup on disconnect (`release_all`) | Implemented |
| Multi-monitor enumeration and selection (RandR / `EnumDisplayMonitors`) | Implemented, **not run against real monitors yet** |
| Clipboard sync (Windows clipboard; Linux in-memory only in tests) | Windows implemented (unverified); **X11 clipboard not implemented** |
| File transfer (chunked stream, SHA-256, no overwrite, path sanitization) | Implemented, tested |
| Chat | Implemented, tested |
| Session recording to `.mjpeg` | Implemented, tested |
| Remote workstation lock (`LockWorkStation` / `loginctl`) | Wired to SYSTEM permission, tested only with synthetic backend |
| Live metrics (FPS, kbps, RTT, dropped frames, decode time) | Implemented |
| Session history, security log, diagnostics | Implemented, tested |
| English and Persian strings + RTL metadata | String table + tests; **no UI renders them yet** |
| Automatic reconnect | **Not implemented** |

### Not implemented in 0.1.0

Graphical UI (Slint/Tauri/etc.), Wayland capture/input (XDG portal + PipeWire),
H.264/HEVC/AV1 codecs and hardware encoding/decoding, audio streaming,
Linux X11 clipboard, automatic reconnection, session resumption, pause/resume
of file transfers, OS keyring/DPAPI key storage, Windows installer and Linux
packages actually built and tested, real two-machine LAN tests.

See [SECURITY.md](SECURITY.md), [TROUBLESHOOTING.md](TROUBLESHOOTING.md) and the
"What is not verified" section of [TESTING.md](TESTING.md) for the exact
limitations.

## Quick start (Linux, same machine, no display needed)

```bash
cargo build --release

# Host (synthetic test pattern, auto-approve for the smoke test only):
./target/release/lrdd --config-dir /tmp/lrd-host --name "Test Host" --synthetic 1920x1080 --approve-all

# Controller, in another terminal:
./target/release/lrd --config-dir /tmp/lrd-client discover --timeout 3
./target/release/lrd --config-dir /tmp/lrd-client connect 127.0.0.1 --auth approval --duration 5 --json
```

On two real LAN machines (Linux X11 or Windows):

```bash
# Machine B (controlled):
lrd --config-dir ~/.config/lrd password set        # optional: password auth
lrdd                                                # shows device ID and LAN IP, prompts for approvals

# Machine A (controller):
lrd discover
lrd connect 192.168.1.20 --auth approval            # press y on machine B
# or:
lrd connect 192.168.1.20 --auth password            # LRD_PASSWORD or prompt
lrd pair 192.168.1.20                               # trusted pairing
```

`lrd connect --interactive` accepts control commands from stdin
(`move X Y`, `click left down`, `key a down`, `text hello`, `scroll 0 3`, …).
`lrd connect --record session.mjpeg` records received frames.

Open UDP 47820 (discovery) and UDP 47821 (sessions, configurable) on the local
network only. LRD never disables a firewall.

## Repository layout

```
crates/lrd-proto      wire protocol: messages, permissions, fragmentation
crates/lrd-crypto     identity, TLS config, Argon2id, pairing codes
crates/lrd-codec      MJPEG encode/decode, downscale, frame differencing
crates/lrd-platform   capture/input/clipboard traits; X11, Windows, synthetic
crates/lrd-net        UDP discovery, QUIC endpoint, control stream framing
crates/lrd-core       config, auth policy, host + controller engines, files, i18n
crates/lrdd           host agent binary
crates/lrd            controller CLI binary
packaging/            package build scripts (DEB/AppImage/RPM, Windows)
.github/workflows/    CI
```

## Documentation

[ARCHITECTURE](ARCHITECTURE.md) · [TECHNOLOGY_DECISIONS](TECHNOLOGY_DECISIONS.md) ·
[BUILD](BUILD.md) · [INSTALLATION](INSTALLATION.md) · [USER_GUIDE](USER_GUIDE.md) ·
[NETWORKING](NETWORKING.md) · [SECURITY](SECURITY.md) · [PERFORMANCE](PERFORMANCE.md) ·
[TESTING](TESTING.md) · [TROUBLESHOOTING](TROUBLESHOOTING.md) ·
[CONTRIBUTING](CONTRIBUTING.md) · [CHANGELOG](CHANGELOG.md) · [AGENTS](AGENTS.md) ·
[NAMING](docs/NAMING.md)

## Product name

The temporary working name is **Local Remote Desktop**, identifier `lrd` /
`lrdd`, binary names `lrd` and `lrdd`. Five name candidates and the naming
rationale are in [docs/NAMING.md](docs/NAMING.md).

## License

MIT (see `Cargo.toml`; a LICENSE file should be added before a public release).
