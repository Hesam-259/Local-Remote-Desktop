# Security model

## Threats considered

- Untrusted devices on the same Wi-Fi/LAN.
- Passive sniffing of the network.
- Malicious or spoofed discovery announcements.
- Password guessing / brute force.
- Unauthorized input, clipboard, file transfer or remote lock.
- Path traversal through file transfer.
- Malicious file offers and overwrite attacks.

Not covered: a compromised host or controller OS, physical access, a user
approving a request they did not understand, or Windows secure-desktop
bypasses (not attempted).

## Transport security

- QUIC with TLS 1.3 (`rustls` 0.23, `ring`), Ed25519 certificates, ALPN
  `lrd/1`. All control messages, input, clipboard, chat, files and media
  datagrams are encrypted and integrity-protected by the transport.
- Mutual authentication: the host requires a client certificate and the client
  always requires a server certificate. Certificate verification checks the
  Ed25519 SubjectPublicKeyInfo, derives the device ID as SHA-256 of the SPKI,
  verifies the TLS handshake signature with the certificate key, and (when
  pinned) requires the derived ID to equal the expected ID.
- Device identity = SHA-256(SPKI DER). The same key signs the certificate, so
  a device cannot claim another device's ID: the host compares the claimed ID
  in `Hello` with the TLS identity and rejects mismatches with
  `identity_mismatch`.

## Trust and pairing

- First contact is trust-on-first-use: the device ID is recorded with the
  address in `config.json` (`known_devices`). Later connections reuse that ID
  as the expected pin when the address matches.
- Discovery packets are signed. The device ID must match the hash of the
  embedded public key and the signature must verify (see `NETWORKING.md`).
- **Pairing**: the controller sends `Pair { code }`; the host computes the
  expected six-digit code from both device IDs, compares in constant time, then
  requires local approval. On approval the peer is added to `trusted_devices`
  with `trusted_permissions`. Both devices display the same code so the user can
  confirm the identity of the device they are pairing.
- Trust can be revoked (`lrd trust remove`) and expires when `expires_at` is set.
- **Blocking** (`lrd block`) rejects the device before any authentication and
  revokes trust immediately.
- Trusted devices skip the approval prompt and receive their stored permission
  profile (intersected with what they request, and always including view).

## Authentication

- **Approval**: host prompts in its terminal with device name, ID, address and
  requested permissions. Only a local `y`/`yes` approves.
- **Password**: Argon2id (m=19 MiB, t=2, p=1) PHC string stored in
  `config.json`. Comparison reads the stored parameters. Failed attempts are
  counted per IP address: 5 failures → 60 s lockout. Successful authentication
  clears the counter.
- **Unattended access**: when enabled, a valid password from a trusted device
  is accepted without a prompt. To accept an untrusted device with a password,
  set `unattended_require_trusted` to false (not the default); the host still
  prompts if unattended is disabled.
- Passwords are sent only inside the TLS 1.3 channel and are never logged.
- Timeouts: 10 s handshake / hello, 120 s for the host's approval prompt.

## Authorization

Permissions are a bitmask: view, mouse, keyboard, clipboard, file_transfer,
audio, recording, display, system.

- Granted set = min(request, allowed set from the auth outcome).
- The host enforces every permission per message: input events, clipboard,
  file offers, monitor switching/quality changes, remote lock. Denied actions
  return `Error { code: "permission_denied" }` or `FileReject`.
- The controller UI/CLI is never trusted as a security boundary.

## File transfer security

- `sanitize_file_name` rejects empty names, `.`/`..`, `/`, `\`, NUL, control
  characters, `:`, absolute paths, Windows reserved device names and trailing
  dots/spaces; max 255 chars.
- Destination = canonical receive directory + sanitized name; existing files
  are never overwritten (`name (1).ext`), files are written to `.part` and
  renamed only after size and SHA-256 verification.
- Max file size 16 GiB, streamed in 64 KiB chunks (constant memory).
- Transferred files are never executed.

## Local data protection

- `identity.key`: 32-byte seed, created with mode 0600 on Unix.
- `config.json`: written atomically with mode 0600 on Unix; the Argon2id hash
  is not a secret but is still protected from other local users.
- Logs: security log records connection attempts, successes, failures,
  rejections, pairing/trust changes, session end, remote lock and file
  reception. It never stores passwords, keys, clipboard contents or file data.
- Recording is always initiated locally by the controller (`--record`).
- Identity key storage (0.2.0): on Windows the Ed25519 seed is protected with
  DPAPI for the current user (`DPAPI1` prefix). On Linux the identity file is
  created with mode 0600. Linux Secret Service/keyring is still not used.

## Visibility

- The host prints incoming requests and their permissions in its terminal.
- The GUI Host page lists active sessions and recent security events; the
  headless agent logs the same events to the audit log.
- Remote lock is requested only with `system` permission and logged.

## Platform boundaries

- Windows: normal user process. UAC secure desktop and elevated windows are not
  controlled or captured; the application never asks for Administrator rights.
- Linux Wayland: no capture or input injection is attempted; the host reports
  it as unsupported.
- Locking the remote workstation may stop screen capture until unlock.

## Known weaknesses / future work

- No explicit "hide clipboard contents" toggle beyond revoking the permission.
- No session-level re-authentication after reconnect (a new handshake is
  required, which is safe, but means no resume).
- Identity key is not hardware-backed; Windows uses DPAPI, Linux uses a mode-0600 file (no Secret Service/keyring).
- No automatic trust expiry by default (`expires_at` is optional).
- `cargo audit` reports 8 warnings for unmaintained/yanked transitive crates in Slint's font/tray/CLI stack; there is no fixed upgrade. The audit report is kept clean of vulnerabilities.


## 0.2.0 security review update (2026-12-24)

Reviewed: device identity, certificate pinning, mutual TLS, approval/password/
pairing/trusted/unattended policy, permissions, file transfer, clipboard,
blocking/revocation, rate limits, logs and key storage.

Findings and changes:
- **No extra AES-GCM layer was added.** QUIC/TLS 1.3 already encrypts and
  authenticates control, input, clipboard, chat, files and datagrams; a second
  custom layer would add complexity without a reviewed reason.
- **Active sessions now follow live policy.** The host re-checks block/trust
  state every 600 ms and ends a session with `blocked by host` or
  `trust revoked by host`. Integration test: `blocking_device_ends_active_session`.
- **Approval callback no longer stalls QUIC I/O.** `evaluate()` runs under
  `tokio::task::block_in_place` on multi-thread runtimes while the GUI approver
  waits on a channel.
- **Windows key protection** uses DPAPI. Linux uses a 0600 file (no keyring yet).
- **Evaluated** the requested security test areas: unauthorized access, invalid
  credentials, spoofed identity, permission escalation, path traversal, malformed
  messages, rate limiting, blocked devices and session termination are covered by
  the unit/loopback tests (80 tests pass as of the final 0.2.0 hardening). Windows
  hard cases (UAC secure desktop, UIPI, service session isolation) are documented
  limitations, not bypassed.
- **Not done**: no professional penetration test was performed; OS keyring and
  signed releases are still open. (The dependency audit and Windows build fixes were
  completed in the final 0.2.0 hardening; see the 2026-12-25 update below.)

## Final 0.2.0 hardening update (2026-12-25)

Changes reviewed and made:
- **Control channel memory bounds:** the controller's handshake `read_msg` now
  enforces `MAX_CONTROL_LINE` (256 KiB) just like the host, and protocol errors are
  preserved instead of being reported as a closed connection. Test:
  `oversized_server_control_line_is_rejected`.
- **Frame reassembly:** `Reassembler::push` rejects chunks above
  `MAX_CHUNK_PAYLOAD` (1100 bytes) before allocating. Tests:
  `reassembler_rejects_oversized_chunk_payload` and a deterministic malformed-input
  parser corpus (`parsers_reject_malformed_input_without_panicking`).
- **File transfer serialization:** an upload and a download can no longer be in
  progress at the same time on one session (their unidirectional streams could be
  paired with the wrong file). A second offer is rejected with
  `transfer_in_progress`; the busy flag is released once the data stream is paired.
  Test: `concurrent_file_offers_are_serialized`.
- **Partial download cleanup:** a dropped download receiver removes its `.part`
  file. Test: `dropping_receiver_removes_partial_file`.
- **GUI shutdown cleanup:** closing the main window without a tray now saves config,
  disconnects, stops the host and quits the event loop cleanly instead of leaving
  the process running with no window. `--start-minimized` only hides when a tray
  icon exists.
- **Windows build fixes:** `LocalFree` imported from `Win32::Foundation`,
  `restrict_permissions` path corrected, unnecessary `unsafe` removed, `Default`
  impls added, and a `as_chunks_mut::<4>()` rewrite for Windows clippy. Windows fmt,
  clippy, build and tests run on `windows-latest` in CI.
- **Dependency security:** `ed25519-dalek` upgraded 2.2.0 → 3.0.0 and
  `curve25519-dalek` 4.1.3 → 5.1.0, removing RUSTSEC-2026-0620 (AVX-512 backend
  arithmetic bug; the old version was only affected on nightly with AVX-512, but
  the upgrade removes the advisory). `cargo audit` now reports **0 vulnerabilities**
  and 8 unmaintained/yanked warnings for transitive Slint-stack crates
  (`bincode`, `chrono`, `pin-utils`, `ttf-parser`, `zbus_names`, `zvariant`,
  `zvariant_derive`, `owned_ttf_parser`); these are documented exceptions with no
  fixed upstream release and are not used in crypto/networking/file paths.
- **Licensing:** root `LICENSE` (GPL-3.0-only full text) now exists; `LICENSE-MIT`
  contains the MIT text for core crates; `THIRD_PARTY_LICENSES.md` lists 627
  non-workspace packages; packages bundle the texts and the Vazirmatn OFL notice.
- **Not changed:** no extra AES-GCM layer was added; QUIC/TLS 1.3 already provides
  transport encryption and integrity. Windows hardware-specific behaviour, audio,
  Wayland, keyring and codecs remain unimplemented/unverified as stated in
  `docs/PLATFORM_LIMITS.md`. No professional penetration test was performed.

## 0.3.0 hardening update (2026-12-25)

Protocol version 2. Changes reviewed and made:
- **Host auth no longer holds the shared lock during user approval.** The decision
  is split into `plan_auth` (short lock), approval without any lock (bounded to 4
  concurrent prompts, 60 s timeout, cancelled on disconnect or host shutdown) and
  `commit_auth` (short lock that re-reads live policy). Blocking or revoking a
  device while its prompt is open denies the session. Tests: parallel approval and
  policy change during approval in `tests/hardening.rs`.
- **Connection and memory bounds:** at most 16 concurrent host connections, a
  bounded rate-limiter table (1024 entries, TTL/eviction), bounded control lines in
  the transport/client/host (`LineBuffer`), chat capped at 4096 bytes, approval
  prompt concurrency capped at 4.
- **File transfer hardening:** protocol v2 adds a 16-byte `LRDFILE2` preamble that
  binds each unidirectional stream to its transfer id; a wrong preamble is rejected
  (`transfer_id_mismatch`). One active transfer per session; explicit cancel
  (`FileCancel`); `FileDone` is always sent for accepted transfers; resume is
  rejected (`resume_not_supported`). Receive timeouts and extra-data checks are
  enforced. The receiver uses random `.lrd-*.part` temporary names, `create_new` /
  `openat`/`linkat` on Unix and `create_new` + `hard_link` on Windows so an
  existing file is never overwritten and traversal is rejected at open time.
- **Input safety:** permission and platform errors are propagated to the controller
  (deduplicated per failure); failed input releases all held keys/buttons; the host
  releases everything on disconnect; the controller can send `ReleaseInput`.
- **Display/input validation:** monitor ids must exist (`no_such_monitor`); display
  actions require the display permission; resolution is validated to 320–7680 and
  checked against the re-enumerated monitor after the change. Unsupported platforms
  report `resolution_unsupported`.
- **Privacy mode:** while enabled the host sends solid black frames to the
  controller only. The physical monitor is not blanked and local input is not
  blocked; this is stated in the UI and docs.
- **Platform memory safety:** Windows capture uses RAII GDI objects and a top-down
  DIB section; Windows clipboard reads are bounded by the HGLOBAL size with RAII
  handles. X11 image conversion validates visual masks/bits-per-pixel and handles
  byte order and row padding (`pixel.rs`).
- **Recording:** refuses to overwrite (`create_new`), stops on write error, flushes
  and fsyncs on finish.
- **Release integrity:** CI pins actions to commit SHAs and generates SHA-256
  checksums, a Cargo.lock-based SBOM and bundled license notices. Packages remain
  unsigned; the SBOM is an inventory, not a vulnerability scan.
- **Not changed / still open:** no professional penetration test; no signed
  packages; audio, H.264/hardware codecs, Wayland, OS keyring and global hotkeys
  remain unimplemented; real Windows/Linux hardware and two-machine LAN testing
  remain unverified.
