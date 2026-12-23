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
- **Limitation**: Windows DPAPI and Linux Secret Service are not used yet; the
  key file relies on user-profile permissions on Windows. This is documented
  and should be improved before wide distribution.

## Visibility

- The host prints incoming requests and their permissions in its terminal.
- While a session is active the host console shows chat and file events; the
  host cannot currently list active sessions on demand beyond the log (no UI).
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
- Identity key is not hardware-backed or DPAPI-protected yet.
- No automatic trust expiry by default (`expires_at` is optional).
- Dependency audit (`cargo audit`) has not been run in this environment.
