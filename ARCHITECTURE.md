# Architecture

## Overview

```
              +--------------------------- lrd (controller) ---------------------------+
              |  CLI parsing  |  session loop  |  recording  |  interactive stdin      |
              +-------+-----------------------+-------------+-------------------------+
                      |                       |             |
              +-------v-----------------------v-------------v-------------------------+
              |                 lrd-core: client / host / auth / config               |
              +------+---------------+--------------+---------------+------------------+
                     |               |              |               |
              +------v-----+  +------v------+  +----v-------+  +----v---------+
              |  lrd-net   |  |  lrd-codec  |  | lrd-crypto |  | lrd-platform |
              | discovery  |  | MJPEG       |  | identity   |  | X11 / Win32  |
              | QUIC/TLS   |  | downscale   |  | Argon2id   |  | synthetic    |
              +------+-----+  +-------------+  +------------+  +--------------+
                     |
              +------v-----------------------------------------+
              | lrd-proto: messages, permissions, fragmentation |
              +------------------------------------------------+
```

`lrdd` (host agent) = `lrd-core::host::run_host` + discovery responder
+ terminal approval prompt. `lrd` (controller) = CLI over `lrd-core::client`.

## Modules

| Crate | Responsibility |
|---|---|
| `lrd-proto` | Wire types: `Permissions` bitmask, `Codec`, `MonitorInfo`, `RawFrame`, `InputEvent`, `Key`, `ControlMessage`, discovery packet, `VideoChunkHeader`, `fragment_frame`, `Reassembler`, address parsing. |
| `lrd-crypto` | `Identity` (Ed25519), certificate generation (rcgen), device ID derivation, rustls client/server configs with pinned/TOFU verifiers, `hash_password`/`verify_password` (Argon2id), `pairing_code`. |
| `lrd-codec` | MJPEG encode/decode (jpeg-encoder, zune-jpeg, pure Rust), `downscale`, `FrameDiffer`, codec negotiation. |
| `lrd-platform` | `Capture` / `Input` / `Clipboard` traits, display-server detection, `lock_workstation`, backends: `linux` (x11rb), `windows` (windows-sys), `synthetic` (tests). |
| `lrd-net` | UDP discovery (announce/query/reply, signing/verification, peer registry), QUIC `Endpoint`, transport config, `SessionChannel`, `LineReader`, `peer_device_id`. |
| `lrd-core` | `Config` + `Paths` (atomic save, corrupt-file backup, TOFU pins, trust/block lists), auth policy + rate limiter, `AuditLog` (security log + history), `FileReceiver`/`sanitize_file_name`/`unique_destination`, i18n table, `host`, `client`. |
| `lrdd` | Host binary: terminal dashboard, approval prompt, discovery + host tasks, Ctrl+C shutdown. |
| `lrd` | Controller binary: `status`, `discover`, `connect`, `pair`, `password`, `trust`, `block`, `history`, `logs`, `diagnostics`. |

## Session lifecycle

1. Controller resolves the address, opens a QUIC connection with its client
   certificate (ALPN `lrd/1`). TLS 1.3 mutual authentication: both sides derive
   the peer device ID from the peer's certificate SPKI.
2. Controller opens the control stream and sends `Hello { peer, request, auth }`.
3. Host checks that `peer.device_id` equals the TLS identity, opens the
   platform backend, sends `ServerHello { peer, codecs, monitors, … }`.
4. Host runs `auth::evaluate` (blocked → rate limit → auth method → approval
   prompt), persists trust changes, sends `AuthResult`.
5. Host negotiates the codec (currently MJPEG only), selects the requested or
   primary monitor, sends `SessionStarted`, and starts the capture thread.
6. Capture thread: capture → frame differ → optional downscale → JPEG encode →
   fragment → `Connection::send_datagram` per chunk. Once per second it adapts
   quality/scale/FPS to drop ratio, bitrate budget and encode time.
7. Controller loop: `read_datagram` → `Reassembler` → decode → recording/metrics;
   control messages handled in the same loop. Input events are sent as reliable
   control messages so key-up/down transitions are never lost.
8. On `EndSession`, disconnect or error: host stops the capture thread, calls
   `Input::release_all`, writes security log + history, sends `SessionEnded`,
   closes the connection.

## Threading model

- Tokio multi-thread runtime for networking and control loops.
- One dedicated OS thread per session for blocking capture + encoding.
- Blocking approval prompt runs on the host task thread while the config lock
  is held (one prompt at a time; intentional simplicity).
- File reception runs in a spawned task, streaming to a `.part` file.

## Data formats

- Control: one JSON object per line, UTF-8, ≤ 256 KiB.
- Media datagram header (28 bytes, little endian):
  `kind u8 | codec u8 | monitor u16 | width u16 | height u16 | frame_id u32 |
  chunk_index u16 | chunk_count u16 | timestamp_us u64 | flags u16 | reserved u16`
  followed by up to 1100 payload bytes.
- Discovery: JSON over UDP 47820, signed Ed25519.
- Identity file: 32-byte seed, mode 0600 on Unix.
- Config: `config.json` (atomic rename, mode 0600 on Unix).
- History/security log: JSON Lines in the data directory.
- Recording: concatenated JPEG frames (`.mjpeg`).

## Design limits

- One control stream per session; input is reliable, media is unreliable
  (dropped on congestion). Control lines are capped at 256 KiB on both sides;
  reassembled chunks are capped at 1100 payload bytes.
- MJPEG keyframe-only: no inter-frame prediction, no H.264/HEVC/AV1, no hardware
  encode/decode.
- One monitor per session; switching is supported, simultaneous multi-monitor
  streaming is not.
- Controller-side automatic reconnection exists in 0.2.0 (bounded backoff in
  `lrd-core::reconnect`, used by the GUI); the CLI still exits on network loss.
- One file transfer (upload or download) at a time per session; a second offer is
  rejected with `transfer_in_progress`. Cancellation and resume are not implemented.
- Audio is not implemented (permission bit/protocol enum exist only); Wayland
  portal/PipeWire capture/input is not implemented; Linux keyring is not implemented;
  see `docs/PLATFORM_LIMITS.md` for exact blockers.


## 0.3.0 update: protocol v2 and hardening

- Protocol version 2 adds a 16-byte `LRDFILE2` preamble on file streams, plus
  `FileCancel`, `ReleaseInput` and `SetResolution` control messages.
- Host auth is split into `plan_auth` (short lock), lock-free interactive approval
  (bounded, cancellable) and `commit_auth` (short lock, live policy re-read).
- `BackendChoice::Factory` lets tests inject a platform (monitors, input recorder,
  resolution callback). `Platform::set_resolution` is optional and implemented for
  Linux X11; Windows returns `unsupported`.
- The capture thread emits black frames while privacy mode is on and reads a shared
  atomic flag synced from live config.
- The GUI controller loop is non-blocking: transfers, file listing and clipboard
  requests run as tasks with timeouts and explicit cancellation.

## 0.2.0 update: graphical application layer

```
lrd-desktop (crates/lrd-gui)
  ui/*.slint  <- Slint UI (en/fa, RTL layout, dark/light/system theme)
  src/main.rs <- UI handlers, timers, tray, scenarios, autostart
  src/backend.rs <- background host/controller tasks, reconnect loop
        |
        v
lrd-core (auth, host, client, config, files, reconnect, i18n)
        |
        +--> lrd-net (QUIC/discovery), lrd-platform (X11/Win32/synthetic),
             lrd-codec (MJPEG), lrd-crypto, lrd-proto
```

The GUI calls the same `run_host`/`connect` engines as the CLI. Host approval
uses a channel (`Approver` implementation in the GUI); host events are sent to
the UI through a typed event sink. The controller runs in a background Tokio
task and streams UI messages over an mpsc channel so the Slint event loop never
blocks on network or file operations. Window close/tray shutdown goes through
`request_quit` in `crates/lrd-gui/src/main.rs` (saves config, disconnects, stops the
host, exits the event loop). RTL rows use per-child `layout-order` in Slint; see
`TECHNOLOGY_DECISIONS.md`.
