# Testing

## What was run and where

All automated tests ran on Linux (Ubuntu 24.04 user space, gVisor cloud
sandbox, 2 vCPU, no display server, no second physical machine) on 2026-12-23.

```bash
cargo test --workspace
```

Result: **54 tests passed, 0 failed, 0 ignored.**

| Crate / suite | Tests | Type | Result |
|---|---|---|---|
| `lrd-proto` unit | 6 | unit: permissions, JSON messages, input events, fragmentation/reassembly (incl. out-of-order and dropping), address parsing | pass |
| `lrd-crypto` unit | 4 | unit: identity determinism/signatures, certificate binding, Argon2id hash/verify, pairing code | pass |
| `lrd-codec` unit | 5 | unit: MJPEG round trip (real JPEG markers + error bound), garbage input, negotiation, box downscale, frame differ | pass |
| `lrd-platform` unit | 0 | only the synthetic backend helper code is compiled; no unit tests in this crate | — |
| `lrd-net` unit | 3 | unit: discovery packet sign/verify, tamper rejection, registry | pass |
| `lrd-core` unit | 21 | unit: config save/load/corrupt backup/permissions, trust/block/revoke, TOFU, auth decisions (approval, password, pairing, unattended, rate limit), file sanitization/destination/receiver checksum, history/log, i18n completeness, secrets file permissions, text mapping | pass |
| `lrd-core` integration (`crates/lrd-core/tests/integration.rs`) | 12 | **loopback integration**: real QUIC/TLS 1.3 host + controller, synthetic capture backend | pass |
| `lrd` integration (`crates/lrd/tests/cli.rs`) | 3 | binary-level: `lrd status` identity persistence, password set/status/clear (hash only, no plaintext), trust add/list/block/unblock/remove | pass |
| `lrdd` binary | 0 | — | — |

Integration test coverage (loopback, synthetic backend):

1. Approval session: handshake, TLS identity, frame streaming (content and
   dimensions verified), input events accepted, monitor switching and error for
   unknown monitor, chat, remote lock, RTT, security log and history entries.
2. View-only session: mouse, clipboard, file offer and remote lock are refused
   by the host with `permission_denied`.
3. Rejected approval fails authentication and is logged.
4. Password auth: correct password succeeds unattended; wrong password fails;
   after 5 failures the IP is locked out even with the correct password.
5. Pairing: wrong code fails, correct code pairs and grants trusted
   permissions; a reconnect as a trusted device needs no approval prompt
   (verified with an approver that denies everything after the first call).
6. Pre-trusted device connects with a deny-all approver; blocked device is
   denied.
7. Clipboard round trip with Persian + English multiline text; file transfer
   with content equality; second transfer gets `name (1).ext`; `../escape.sh`
   offer rejected.
8. Pinned identity: matching pin succeeds, wrong pin fails the handshake.
9. Spoofed `Hello` device ID (raw protocol client) is rejected with
   `identity_mismatch`.
10. Recording writes valid concatenated JPEG frames.
11. Discovery: a running `DiscoveryService` is found by `discover()` over
    loopback/UDP and reports the right name, port and codecs; own device is
    excluded.
12. Rate limiter lockout unit check.

Manual end-to-end run (two separate processes, release and debug binaries):
`lrd discover` found the running `lrdd`; `lrd connect --auth approval --json`
streamed frames with stats; chat, clipboard (Persian text), pairing, trusted
reconnect without prompt, and `lrd logs` all behaved as expected.

Windows code: `cargo check -p lrd-platform --target x86_64-pc-windows-msvc`
passes (type check only). A full Windows build was not run here because the
sandbox has no Windows C toolchain for `ring`.

## What was NOT tested (and is not claimed)

| Area | Status |
|---|---|
| Real Windows 10/11 capture, input, clipboard, monitors | **Not tested** — no Windows machine |
| Real Linux X11 capture and XTest input against a real X server | **Not tested** — no X server or display available |
| Wayland (XDG portal/PipeWire) | **Not implemented** |
| Real LAN between two physical computers (Wi-Fi/Ethernet) | **Not tested** — one sandbox only |
| Cross-OS matrix (Windows↔Windows, Windows↔Linux, Linux↔Windows, Linux↔Linux) | **Not tested on hardware**; only the OS-independent protocol layer is covered by loopback tests |
| X11 vs Wayland scenarios on Mint/Ubuntu | **Not tested** |
| Audio | Not implemented |
| Long-running soak tests, repeated reconnect, sleep/wake, monitor disconnection, network loss | **Not tested** (reconnect is not implemented) |
| Malformed/packet-fuzz testing, replay tests | Only basic garbage-input and tamper tests |
| Dependency vulnerability audit (`cargo audit`) | **Not run** |
| UI tests (no UI exists) | Not applicable |
| Installer/package install tests | **Not run** (scripts only) |
| Load/soak memory-leak checks | **Not run** |

## Performance testing

See `PERFORMANCE.md`. Only a loopback synthetic-backend benchmark was run.

## Adding tests

- Unit tests live next to the code (`#[cfg(test)] mod tests`).
- Integration tests start a host with
  `start_host(tag, configure, approver)` in `crates/lrd-core/tests/integration.rs`
  using `BackendChoice::Synthetic` and a free loopback port.
- Never describe loopback/synthetic tests as real LAN or hardware tests.
