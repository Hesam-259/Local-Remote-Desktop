# Audit of the 0.1.0 core (before the desktop application work)

> **Historical document.** This is the audit of the 0.1.0 core (commit `14931a3`)
> as it was found on 2026-12-23. Statements below such as "the repository is
> private", "work is not on `main`", "54 tests", "no GUI", "no DPAPI", "no
> clipboard", "no reconnection" and "no LICENSE" describe that historical state
> and are **no longer current**. Current state is documented in `README.md`,
> `TESTING.md`, `SECURITY.md`, `docs/PLATFORM_LIMITS.md`, `docs/PACKAGING.md` and
> the completion sections at the end of this file. Section 9 records 0.2.0 status;
> section 10 records the final 0.2.0 hardening (2026-12-25); section 11 records
> the 0.3.0 hardening and completion release (2026-12-25).

Date: 2026-12-23. This audit reviews commit `14931a3` as found on branch
`freebuff/a365cbe7698f94fd829d341a` of `Hesam-259/Local-Remote-Desktop`.
It was written after inspecting the source, tests, docs, CI and packaging
files, running the test suite, and querying the remote through the GitHub API.

## 1. Remote and Git state (independently verified)

- Repository: `Hesam-259/Local-Remote-Desktop` (private, admin permission for
  the connected account `Hesam-259`).
- Default branch: `main`, at commit `59f527ac201adbf2add559ff8dbb96f26982867d`
  ("Initial commit": only a short `README.md`).
- Branch `freebuff/a365cbe7698f94fd829d341a` exists on the remote and points
  to `14931a3b1b2fdcfb6aab50b2e8f9d096e9b01802`, the commit described by the
  previous report. The branch is not protected. **The work is not on `main`.**
- The earlier report was accurate about the branch and SHA, but the product
  was a headless core plus CLI, not a graphical remote desktop.

## 2. Test runs performed during this audit

- `cargo test --workspace`: 54 tests passed, 0 failed (lrd-proto 6,
  lrd-crypto 4, lrd-codec 5, lrd-net 3, lrd-core 21 unit + 12 loopback
  integration, lrd CLI 3). The tests exercise the protocol, crypto, codec,
  auth policy, config and file helpers, and a real QUIC/TLS loopback session
  with the synthetic capture backend. They do **not** exercise a real X
  server, Windows, audio, or the GUI.
- `cargo clippy` had not been run and `clippy` was not installed in the
  sandbox toolchain; it was installed afterwards and the whole workspace is
  checked with `-D warnings` as part of this work.
- No dependency vulnerability scanner (`cargo audit`) was run in 0.1.0.

## 3. What is genuinely implemented and tested

- Rust workspace with clear crates: `lrd-proto`, `lrd-crypto`, `lrd-codec`,
  `lrd-platform`, `lrd-net`, `lrd-core`, binaries `lrdd` (host agent) and
  `lrd` (CLI).
- QUIC (`quinn` 0.11) over TLS 1.3 (`rustls` 0.23, `ring`) with mutual
  authentication. Device ID = SHA-256 of the Ed25519 SPKI; the same key signs
  the self-signed certificate. Pinning of the expected peer ID works and is
  tested; identity spoofing in `Hello` is rejected and tested.
- Signed UDP discovery (Ed25519 signature over all fields, broadcast,
  multicast and loopback targets) with tamper rejection tests.
- Host-side authorization: terminal approval, Argon2id password
  verification, pairing code (6 digits from both device IDs, constant-time
  compare), trusted devices, blocked devices, unattended mode, 5 failed
  attempts per IP → 60 s lockout. Every input/clipboard/file/lock message is
  checked against the granted permission set on the host.
- MJPEG encode/decode (pure Rust), datagram fragmentation with bounded
  reassembly, adaptive quality/scale/FPS, frame differencing.
- Controller → host file upload with sanitized names, no overwrite, size cap,
  SHA-256 verification; clipboard round trip (host side); chat; remote lock;
  `.mjpeg` recording in the CLI.
- Linux X11 capture (XShm with GetImage fallback), XTest input, RandR
  monitors; Windows GDI capture, `SendInput`, clipboard, monitors. The Windows
  code type-checks with the MSVC target but is not run on hardware.
- English/Persian strings exist for the CLI subset; the `fa` direction helper
  exists.
- 54 automated tests, CI workflow and packaging scripts (scripts never
  executed). Docs are candid about limits.

## 4. What is partially implemented

- **Clipboard**: implemented on Windows and in the synthetic backend; **not
  implemented on Linux X11** (`clipboard: None`).
- **File transfer**: one direction only (controller → host), one file per
  offer, no progress callback, no cancel, no resume (host rejects non-zero
  offset), no listing/download from the host. `FileReceiver` leaves a
  `.part` file behind when a transfer fails with an error before `finish`.
- **Identity key protection**: file mode 0600 on Unix; on Windows the key is
  a plain file in `%APPDATA%` (no DPAPI).
- **Config fields that do nothing**: `audio_enabled`, `recording_enabled`,
  `recording_dir`, `startup_enabled`, `quality_preset` are serialized but not
  acted on. `theme` only affects the CLI `status` output.
- **Conversation of errors**: `lrd-core` returns `Result<_, String>` at the
  host boundary; some host errors are printed to stderr only.
- **Host approver inside the shared lock**: `evaluate()` runs while the
  `HostShared` mutex is held, so a slow interactive approval prompt stalls
  other incoming connections until it finishes.
- **i18n**: only the CLI strings exist; there are no GUI strings, no RTL
  layout and no UI.

## 5. What is missing

- **Graphical desktop application** (the main gap). There is no window,
  no dashboard, no viewer, no host controls, no settings screen, no system
  tray. Ordinary users cannot use the product.
- **Remote viewer**: no live interactive view in a GUI, no full-screen, no
  keyboard forwarding of text/Unicode (only ASCII text mapping on the host),
  no automatic reconnect, no reconnection UI.
- **Audio streaming** (WASAPI / PipeWire / PulseAudio): nothing exists.
- **Wayland** (XDG Desktop Portal + PipeWire capture, portal remote input):
  detected and refused with an error.
- **H.264 / HEVC / AV1, hardware encode/decode**: only MJPEG exists.
- **Linux X11 clipboard**, **Windows DPAPI**, **OS keyring**.
- **End-to-end latency measurement**: only QUIC RTT and decode time.
- **Remote resolution control**, **host-side recording**, **directory
  transfer**, **favorites**, **recent devices list in a UI**.
- **Packaging**: scripts exist for `.deb`, `.rpm`, AppImage, portable zip and
  Inno Setup, but none were executed or tested.
- **Security test depth**: no fuzz/malformed-message corpus beyond basic
  garbage input, no replay tests for discovery, no load/DoS tests.

## 6. Incorrect or insecure details found

1. `ClientSession::next_event()` appends to `read_buf` without enforcing
   `MAX_CONTROL_LINE` (the server side does enforce it). A malicious host
   could grow controller memory with a long control line.
2. `Reassembler::push()` trusts `chunk_count` (u16). At 1100 bytes per chunk
   a frame can request up to ~72 MiB; with 8 pending frames this is a large
   memory amplification. A frame size cap and dimension sanity check are
   needed.
3. `FileReceiver` drop/abort cleanup is incomplete on early errors (`.part`
   remains on disk).
4. The host accepts an unbounded number of simultaneous QUIC connections
   (each spawns a task and, after auth, a capture thread). A cap on concurrent
   sessions is needed.
5. Discovery has no freshness timestamp inside the signed payload. Replaying
   an old signed announce can make a stale device reappear in the list until
   it times out; it cannot pass TLS authentication without the device key.
   The UI must show that discovery is only a hint and TLS identity is the
   source of truth.
6. Password strings are not zeroized in memory after use. (`argon2` and
   `rustls` handle their own state; the plaintext copies are transient.)
7. `lrd pair` computes the pairing code on the controller before host
   approval; the host still requires explicit user approval, and the code is
   a confirmation value, not a secret.
8. Trusted devices connect without a prompt by design (`AuthRequest::
   Approval`). That is the "trusted-device policy"; the UI must make clear
   that pairing grants that right and that revoking/blocking ends it.
9. `--approve-all` exists as a hidden test flag on `lrdd`; it must never be
   reachable from the GUI default and is documented as insecure.

## 7. What needs redesign or improvement (and what this work does)

| Item | Plan in this iteration |
|---|---|
| Desktop GUI | New `lrd-gui` crate, Slint 1.19, native Rust, lightweight, software renderer, single binary `lrd-desktop`. Full dashboard, connect flow, viewer, host page, settings, tray, en/fa with RTL. |
| Host events for UI | Add a typed event sink to the host; approval through a GUI channel. |
| Bidirectional file transfer | Add protocol messages for listing and downloading files from a host share folder, with SHA-256, sanitization, unique destination, progress and `.part` cleanup. |
| Reconnection | Add a bounded exponential-backoff policy in `lrd-core`, used by the GUI controller; auth failures and user disconnects are not retried. |
| Unicode text input | Add `Input::text()`; X11 uses dynamic keysym remapping, Windows uses `KEYEVENTF_UNICODE`. |
| Linux clipboard | Implement X11 CLIPBOARD via `x11rb` (pure Rust) and test it against Xvfb. |
| Memory bounds | Cap control lines on the controller, cap frame size/chunks in the reassembler, cap concurrent host connections. |
| Windows key protection | DPAPI `CryptProtectData` / `CryptUnprotectData` for `identity.key`. |
| X11 verification | Run real X11 capture/input/clipboard tests against a temporary Xvfb server in this environment and label them as Xvfb tests, not physical hardware. |
| GUI tests | Headless backend tests of the app state layer plus real Xvfb smoke test with screenshot. |
| Audio, Wayland, H.264, installer execution | Not implementable in this sandbox (no audio/PipeWire libraries, no Wayland compositor, no hardware encoders, no Windows host). Stay explicitly unimplemented; GUI labels them clearly and does not offer fake controls. |

## 8. Licensing note

Slint 1.18.1 is offered under GPL-3.0-only, a royalty-free license, or a
commercial license. To keep distribution simple and free, the application
crate and combined binary are released under **GPL-3.0-only**; the full text is
now in the root `LICENSE`, and the summary is in `TECHNOLOGY_DECISIONS.md`. The
core crates remain available under their original MIT terms (`LICENSE-MIT`) where
they are used on their own.


## 9. Completion status (2026-12-24, 0.2.0) — historical snapshot

Done in this iteration:
- Slint GUI `lrd-desktop` integrated with real host/controller engines; all
  main screens and the session viewer implemented; en/fa + RTL; tray.
- Bidirectional file helpers, X11 clipboard, automatic reconnect (bounded),
  DPAPI identity protection, UTF-8 text input, live host block/revoke session
  termination, bounded control lines/reassembly, GUI approval channel.
- `cargo fmt` and `cargo clippy --workspace --all-targets -- -D warnings` clean;
  75 tests pass (unit, loopback integration, X11 clipboard, CLI, GUI smoke).
- `.deb` built and smoke-tested from the extracted package; packaging scripts
  and CI updated; docs and 15 real screenshots updated.

Still open (unchanged reasons):
- Audio streaming, H.264/hardware codecs, Wayland portal/PipeWire capture/input,
  OS keyring/Secret Service, hotkeys/notifications UI, signed packages.
- Real-hardware runtime verification on Windows and physical Linux desktops;
  real `.rpm`, AppImage, Windows installer builds and two-machine LAN tests.
- No professional penetration test and no recorded `cargo audit` run.

## 10. Final 0.2.0 hardening (2026-12-25)

Verified and fixed in this phase:
- **Windows CI failure fixed:** root causes were a wrong `LocalFree` import path
  (`Win32::System::Memory` instead of `Win32::Foundation`), a missing
  `crate::config::` path for `restrict_permissions`, an unnecessary `unsafe` block
  and Windows-only clippy/`Default` issues. The workflow now has separate
  `linux-checks`, `linux-packages`, `windows-checks`, `windows-packages` and
  `dependency-audit` jobs; Windows fmt, clippy `-D warnings`, build, tests, portable
  ZIP and Inno Setup installer all run on `windows-latest`.
- **Licensing complete:** root `LICENSE` (GPL-3.0-only), `LICENSE-MIT` (MIT for the
  core crates), `THIRD_PARTY_LICENSES.md` (627 packages, generated from
  `cargo metadata`), `packaging/linux/copyright`; all packages bundle the texts.
- **Dependency audit:** `cargo audit` reports 0 vulnerabilities and 8 documented
  unmaintained/yanked warnings. `ed25519-dalek` 3.0.0 + `curve25519-dalek` 5.1.0
  remove RUSTSEC-2026-0620.
- **Hardening and tests:** bounded handshake reads and reassembler chunk payloads,
  serialized file transfers, partial-file cleanup, clean GUI shutdown. The suite
  now runs 80 tests locally (all passing) including parser malformed-input and
  concurrent-transfer tests; CI runs them on Linux (Xvfb) and Windows.
- **Packaging:** `.deb` rebuilt with license files and extracted-smoke-tested; CI
  builds AppImage, RPM, Windows portable ZIP and Inno Setup installer as artifacts.

Still not implemented / not verified (exact reasons in `docs/PLATFORM_LIMITS.md` and
`TESTING.md`): audio, H.264/HEVC/AV1 and hardware codecs, native Wayland portal +
PipeWire capture/input, Secret Service keyring, global hotkeys/notifications/log
management UI, real Windows/Linux hardware runtime checks, two-machine LAN tests,
clean-VM installer runs, signed artifacts, and a professional penetration test.

## 11. 0.3.0 hardening and completion (2026-12-25)

Protocol version 2. Fixed and completed in this phase:
- **Host authentication concurrency:** approval runs without the shared lock, is
  bounded (4 prompts, 60 s timeout, cancelled on disconnect/shutdown), and the
  decision re-reads live policy before committing. Blocking or revoking during a
  prompt ends the session. Tests cover parallel approvals and policy change during
  approval.
- **Resource bounds:** 16 concurrent connections, bounded rate-limiter table
  (1024 entries), bounded control-line buffer on transport/client/host, chat capped
  at 4096 bytes, bounded clipboard reads (4 MiB, UTF-16 parser).
- **File transfer:** `LRDFILE2` 16-byte preamble bound to the transfer id, single
  active transfer with explicit slot lifecycle, `FileCancel`, `FileDone` on every
  outcome, resume rejected (`resume_not_supported`), checksum/size/extra-data checks,
  safe receiver (`create_new`, Unix `openat`/`linkat`, Windows `hard_link`) with no
  leftover final files on failure. Hardening tests cover resume rejection,
  concurrency, cancel, preamble mismatch, checksum failure, recovery and download.
- **Input and display:** permission and platform errors reported (deduplicated),
  held state released on error/disconnect/`ReleaseInput`; monitor selection
  validates ids; resolution change is validated 320–7680 and verified against the
  re-enumerated monitor; Linux X11 RandR, Windows returns `resolution_unsupported`.
- **Privacy mode:** black frames to the controller only; physical monitor is not
  blanked. Live toggle test included.
- **Platform safety:** X11 visual/pixel-format conversion with validation; Windows
  capture uses RAII GDI objects and top-down DIB; Windows clipboard uses RAII handles
  and bounded sizes. Windows cross-check found and fixed a wrong `GlobalFree` import.
- **GUI/CLI completion:** non-blocking controller loop with task-based transfers,
  list and clipboard timeouts; recording refuses overwrite, stops on write error
  and fsyncs; log management (`lrd logs --clear/--rotate/--search/--export/--json`,
  `lrdd --clear-logs/--rotate-logs/--export-logs`); viewer-local F11 and Ctrl+Alt+R.
- **CI/release:** actions pinned to commit SHAs; checksummed packages, Cargo.lock
  SBOM and bundled license notices; checksums verified in CI.
- **Verification:** fmt, clippy `-D warnings`, 113 tests passing, release build,
  `cargo audit` (0 vulnerabilities, 8 documented warnings), Windows
  `cargo check` with a local ring build stub. No real Windows/Linux hardware or
  two-machine LAN run; no clean-VM installer test; no professional pen test.

Still not implemented (unchanged): audio, H.264/HEVC/AV1 and hardware codecs,
Wayland portal/PipeWire, OS keyring, global OS hotkeys/notifications and
log-management GUI, transfer resume, signed packages.
