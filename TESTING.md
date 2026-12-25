# Testing

This file reports the tests that were actually executed, their exact results,
and what was **not** tested. Counts below come from the commands shown, not from
an expected number.

## Environment of the recorded local run

- Date: 2026-12-25.
- Machine: Linux user space (Ubuntu 24.04), 2 vCPU, no GPU, no second physical
  computer, no audio hardware, no Wayland session, no Windows machine.
- Display server: **Xephyr** virtual X11 display (`:99`) on top of the local
  X.Org server. Screen capture/input tests therefore use a virtual X11 server,
  not a physical monitor.
- GUI and host/controller sessions use the synthetic capture backend and
  loopback networking. They do not prove real LAN or real hardware capture.
- Rust: `rustc 1.100.0` (local). CI uses current stable on `ubuntu-22.04` and
  `windows-latest`.

## Commands run and results

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | pass (exit 0) |
| `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings` | pass (exit 0, no warnings) |
| `DISPLAY=:99 cargo test --offline --workspace --all-features` | **113 passed, 0 failed, 0 ignored** across 13 test targets + 6 doc-test targets (0 doc tests) |
| `cargo build --release --workspace` | pass (exit 0) |
| `cargo audit` (cargo-audit 0.23.0, RustSec database loaded 2026-12-25) | **0 vulnerabilities**, 8 warnings (see below) |
| `LRD_SKIP_BUILD=1 ./packaging/linux/build-deb.sh` | pass; `.deb` inspected with `dpkg-deb -I/-c`, extracted, `lrd-desktop --version` and `--scenario smoke` (`SMOKE_OK`) run from the extracted tree |
| `APPIMAGE_EXTRACT_AND_RUN=1 LRD_SKIP_BUILD=1 ./packaging/linux/build-appimage.sh` | pass; produced `packaging/out/LRD-0.2.0-x86_64.AppImage` (15 MB); `--version` and `--no-tray --scenario smoke` (`SMOKE_OK`) passed under Xephyr with extract-and-run (not FUSE-mounted) |
| `LRD_SKIP_BUILD=1 ./packaging/linux/build-rpm.sh` | not run locally (`rpmbuild` absent); built by CI `linux-packages` |
| `cargo check --offline --target x86_64-pc-windows-msvc --workspace --all-targets --all-features` (with a local ring build stub) | pass (exit 0) — compiles the Windows code on this Linux machine, but does not run it |
| `python3 tools/make_release_metadata.py --out packaging/out ...` | pass; generated `SHA256SUMS`, `lrd-0.3.0-sbom.cdx.json` and `licenses/`, verified with `sha256sum -c` |
| `cargo test --workspace --all-features` on GitHub Actions `windows-latest` | run on CI; see the GitHub Actions run for the current result |
| `cargo test --workspace --all-features` under `xvfb-run` on GitHub Actions `ubuntu-22.04` | run on CI; see the GitHub Actions run for the current result |

### Test count by target (113 total)

| Crate / suite | Tests | Type | Result |
|---|---|---|---|
| `lrd-proto` unit | 9 | permissions, JSON control messages, input events, fragmentation/reassembly (out-of-order, outdated frames), oversized header/payload rejection, deterministic malformed-input corpus, address parsing | pass |
| `lrd-crypto` unit | 4 | identity determinism/signatures, certificate binding and malformed certificate rejection, Argon2id hash/verify, pairing code | pass |
| `lrd-codec` unit | 5 | MJPEG round trip (real JPEG markers + error bound), garbage input, negotiation, box downscale, frame differ | pass |
| `lrd-net` unit | 5 | discovery packet sign/verify, tamper rejection, registry expiry, bounded control-line buffer | pass |
| `lrd-platform` unit | 10 | synthetic backend helper, pixel-format conversion, X11 BGRX/RGBX/16-bit/endianness/padding, clipboard UTF-16 parsing bounds | pass |
| `lrd-platform` X11 integration (`tests/x11.rs`) | 2 | real X11 code paths against Xephyr: XShm/GetImage capture, XTest input, RandR monitors, clipboard; skipped when `DISPLAY` is unset | pass with Xephyr |
| `lrd-core` unit | 40 | config save/load/corrupt backup/permissions, trust/block/revoke, TOFU, auth decisions (approval, password, pairing, unattended, rate limit, bounded limiter, plan/commit auth), file name sanitization/destination/checksum/partial-file cleanup/create_new, history/log rotation/clear/export/search, i18n completeness, secrets file permissions, text mapping, reconnect policy, protocol v2 helpers | pass |
| `lrd-core` integration (`crates/lrd-core/tests/integration.rs`) | 17 | **loopback QUIC/TLS 1.3** host + controller with synthetic capture; see list below | pass |
| `lrd-core` hardening (`crates/lrd-core/tests/hardening.rs`) | 7 | injected-platform loopback tests: monitor selection and input coordinate mapping, display-permission enforcement, input error dedupe/release/text fallback/held-key release on disconnect, privacy black frames and live toggle, resolution success/validation/unsupported, file transfer resume rejection/concurrency/cancel/preamble mismatch/checksum failure/slot recovery/upload+download, parallel approval and policy change during approval | pass |
| `lrd` integration (`crates/lrd/tests/cli.rs`) | 3 | binary-level: `lrd status` identity persistence, password set/status/clear (hash only), trust add/list/block/unblock/remove | pass |
| `lrd-gui` unit | 9 | key/modifier mapping, Ctrl shortcuts, permissions roundtrip/labels, error mapping, size/timestamp formatting, synthetic spec parsing, target resolution, frame slot | pass |
| `lrd-gui` integration (`tests/gui_scenarios.rs`) | 2 | `--version`/`--help` without a display; real `--no-tray --scenario smoke` window under X11 (skipped with a message when no `DISPLAY`/`WAYLAND_DISPLAY`) | pass under Xephyr |
| `lrdd` binary | 0 | — | — |

### Loopback integration coverage (17 tests)

1. Approval session: handshake, TLS identity, frame streaming (content and
   dimensions verified), input events accepted, monitor switching and error for
   unknown monitor, chat, remote lock, RTT, security log and history entries.
2. View-only session: mouse, clipboard, file offer and remote lock are refused
   by the host with `permission_denied`.
3. Rejected approval fails authentication and is logged.
4. Password auth: correct password succeeds unattended; wrong password fails;
   after 5 failures the IP is locked out even with the correct password.
5. Pairing: wrong code fails, correct code pairs and grants trusted
   permissions; a trusted reconnect needs no approval prompt.
6. Pre-trusted device connects with a deny-all approver; blocked device is
   denied.
7. Clipboard round trip with Persian + English multiline text; file upload with
   content equality; second transfer gets `name (1).ext`; `../escape.sh` offer
   rejected.
8. Pinned identity: matching pin succeeds, wrong pin fails the handshake.
9. Spoofed `Hello` device ID (raw protocol client) is rejected with
   `identity_mismatch`.
10. Recording writes valid concatenated JPEG frames.
11. Discovery: a running `DiscoveryService` is found by `discover()` over
    loopback/UDP and reports the right name, port and codecs; own device is
    excluded.
12. Rate limiter lockout unit check.
13. Blocking a device in the live config ends its active session with
    `blocked by host`.
14. Remote share-folder listing and download (two sequential downloads).
15. File listing requires the file-transfer permission.
16. A malicious host sending an oversized control line is rejected with a
    protocol error (bounded controller memory).
17. A second file offer while one transfer stream is pending is rejected with
    `transfer_in_progress` (unidirectional streams cannot be paired with the
    wrong file).

### Dependency audit result

`cargo audit` on the locked dependency graph reported **no vulnerabilities**.
It reported 8 warnings for transitive dependencies that are unmaintained or
yanked (Slint's font/tray/CLI stack pulls them in):

- unmaintained: `bincode` 2.0.1, `chrono` 0.4.45, `pin-utils` 0.1.1,
  `ttf-parser` 0.25.1, `zbus_names` 4.3.5, `zvariant` 5.15.1,
  `zvariant_derive` 5.15.1;
- yanked: `owned_ttf_parser` 0.25.1.

They are not used by the networking, cryptography or file-transfer paths and no
fixed upgrade is offered by their upstreams. The previously reported
`RUSTSEC-2026-0620` (`curve25519-dalek` AVX-512 backend) was removed by
upgrading `ed25519-dalek` to 3.0.0 and `curve25519-dalek` to 5.1.0.

### GUI smoke test checks

The `smoke` scenario (run by the GUI integration test) opens the real Slint
window and verifies: diagnostics rows, connect dialog open/close, Persian RTL
layout, light/dark theme switch and theme persistence.

## Verified on CI (GitHub Actions)

The workflow `.github/workflows/ci.yml` runs on `ubuntu-22.04` and
`windows-latest`:

- **linux-checks**: fmt, clippy `-D warnings`, build, `xvfb-run` tests.
- **linux-packages**: release build, `.deb`, AppImage and RPM builds, artifact
  `lrd-linux-x64`.
- **windows-checks**: fmt, clippy `-D warnings`, build, tests on Windows.
- **windows-packages**: Windows release build, portable ZIP, Inno Setup
  installer, artifact `lrd-windows-x64`.
- **dependency-audit**: `cargo audit`.

Artifacts are **unsigned**. The Windows server runner has no interactive user
desktop, so it compiles and tests the Windows code (including GDI/DPAPI/registry
code and the CLI/GUI version tests) but cannot exercise real screen capture or
`SendInput`. See the latest run on the repository's Actions page for the exact
job results and artifact links.

## What was NOT tested (and is not claimed)

| Area | Status |
|---|---|
| Real Windows 10/11 screen capture, input, clipboard, DPAPI, autostart, tray, GUI rendering | **Not tested on hardware** — no interactive Windows machine here. Windows build/tests run on the CI server runner only. |
| Real Windows installer install/uninstall and portable ZIP on a clean Windows VM | **Not tested** — CI builds the artifacts; installation was not performed here. |
| Real Linux physical desktop capture/XTest/DPAPI-equivalent desktop session | **Not tested** — X11 tests use Xephyr, capture tests use synthetic frames; no physical monitor. |
| Real LAN between two physical computers (Wi-Fi/Ethernet) | **Not tested** — loopback only. |
| Cross-OS hardware matrix (Windows↔Windows, Windows↔Linux, Linux↔Windows, Linux↔Linux) | **Not tested on hardware**; only the OS-independent protocol/crypto/codec core is covered by loopback tests. |
| Linux Mint 22.3 / Ubuntu physical Wayland sessions | **Not tested** — no Wayland session or compositor portal available; Wayland capture/input is not implemented. |
| Audio capture/playback | **Not implemented**; no audio hardware available. |
| H.264/HEVC/AV1, hardware encode/decode | **Not implemented**; MJPEG only. |
| Linux Secret Service/keyring | **Not implemented**; no keyring daemon/D-Bus session tested; 0600 file fallback used. |
| Long-running soak tests, repeated reconnect cycles, sleep/wake, monitor disconnection, network loss | **Not tested**; reconnect policy has unit tests only. |
| Dependency audit warnings (unmaintained/yanked crates) | Reported as warnings; no actionable upgrade available. |
| Professional penetration test | **Not performed.** |
| `.deb` system installation via `dpkg -i`/`apt` | **Not performed** (no root here); the built `.deb` was inspected and extracted, and binaries were run from the extracted tree. |
| RPM and Windows package execution from installed state | Not performed here; artifacts are built by CI. The AppImage was run with extract-and-run (not a FUSE mount) and not tested for desktop integration. |
| Load/soak memory-leak checks | **Not run** beyond short scenario runs. |

## Performance testing

See `PERFORMANCE.md`. Only loopback synthetic-backend measurements and GUI
scenario observations exist. Synthetic loopback numbers are not LAN numbers.

## Adding tests

- Unit tests live next to the code (`#[cfg(test)] mod tests`).
- Integration tests start a host with
  `start_host(tag, configure, approver)` in `crates/lrd-core/tests/integration.rs`
  using `BackendChoice::Synthetic` and a free loopback port.
- GUI smoke/scenario tests live in `crates/lrd-gui/tests/gui_scenarios.rs` and
  need `DISPLAY` (use `xvfb-run -a`).
- Never describe loopback/synthetic tests as real LAN or hardware tests.
