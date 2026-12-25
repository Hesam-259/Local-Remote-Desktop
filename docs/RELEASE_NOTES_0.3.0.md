# Release notes — Local Remote Desktop 0.3.0

Date: 2026-12-25. Hardening and completion release. Protocol version 2.

## Highlights

- **Privacy mode**: the host sends solid black frames to the controller. The physical
  monitor is not blanked and local input still works. Toggle live in the GUI Host
  page or config; loopback test covers live toggling.
- **File transfer cancel** and hardened transfer protocol: 16-byte `LRDFILE2`
  preamble binds each stream to its transfer, one transfer per session, explicit
  cancel, checksum/size checks, no overwrite, no leftover files on failure. Resume
  is not supported (`resume_not_supported`).
- **Remote resolution change**: Linux X11 via RandR, validated 320–7680 and verified
  against the re-enumerated monitor. Windows reports `resolution_unsupported`.
- **Input safety**: held keys/buttons are released on disconnect, on input errors
  and on `ReleaseInput` (GUI button, canvas focus loss, Ctrl+Alt+R, CLI `release`).
- **Host concurrency and memory bounds**: 16 connections, 4 concurrent approval
  prompts with 60 s timeout, lock-free approval with live policy re-check, bounded
  rate limiter and control lines, bounded chat.
- **Log management CLI**: `lrd logs --clear/--rotate/--search/--export/--json` and
  `lrdd --clear-logs/--rotate-logs/--export-logs FILE`.
- **Platform fixes**: Windows GDI capture with RAII objects and top-down DIB;
  bounded Windows clipboard reads; X11 pixel-format conversion for masks/endianness.
- **Release metadata**: CI now pins actions to commit SHAs and publishes SHA-256
  checksums, a Cargo.lock-based CycloneDX-style SBOM and license notices with the
  packages.

## Upgrade note

Protocol version is now 2. Controllers and hosts on 0.2.0 are not compatible with
0.3.0; update both sides.

## Verification in this build environment

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings`: pass.
- `DISPLAY=:99 cargo test --offline --workspace --all-features`: 113 passed, 0 failed,
  0 ignored (X11 tests ran against the virtual Xephyr display; GUI smoke test ran
  under Xephyr).
- `cargo build --release --offline --workspace --all-features`: pass.
- `cargo audit --no-fetch`: 0 vulnerabilities, 8 documented warnings (unmaintained/
  yanked transitive crates in the Slint stack).
- `cargo check --target x86_64-pc-windows-msvc --workspace --all-targets --all-features`
  with a local ring build stub: pass. The Windows code was compiled, not executed.

## Known limitations (unchanged)

- Audio streaming is not implemented.
- H.264/HEVC/AV1 and hardware codecs are not implemented; MJPEG only.
- Wayland portal/PipeWire capture and input are not implemented.
- OS keyring/Secret Service is not implemented (0600 file on Linux, DPAPI on Windows).
- No global OS hotkeys, OS notification settings or log-management GUI page.
- File resume is not supported.
- Packages and installers are unsigned; no clean-VM install test and no real
  two-machine LAN or physical Windows/Linux desktop test was performed here.
- No professional penetration test was performed.
