# Networking

## Principles

- Direct peer-to-peer over the local network. No cloud, relay, STUN, TURN or
  internet lookup is used for a normal LAN session.
- The runtime application does not open any outbound connection except to the
  peer address the user selected or that discovery reported.
- Ports: **UDP 47820** discovery, **UDP 47821** QUIC sessions (configurable via
  `port` in `config.json` and the `--bind` flag of `lrdd`).

## Discovery protocol

Packet: JSON with `magic = "LRD-DISCOVERY-1"`, `kind`
(`announce`/`query`/`reply`), device ID, name, port, raw Ed25519 public key,
protocol version, codecs, `unattended`, random nonce and Ed25519 signature over
all fields. Receivers verify:

1. magic and protocol version,
2. public key parses as a valid Ed25519 key,
3. `device_id == sha256(SPKI(public_key))`,
4. signature over the canonical JSON of all fields except the signature.

A device with a stolen identity cannot announce it without the private key.
A discovered device is never trusted automatically; discovery only supplies an
address and identity to connect to.

Transport:
- Agent: binds UDP `0.0.0.0:47820` with `SO_REUSEADDR`, joins multicast group
  `239.255.42.89`, sends a signed `Announce` at start and every 2 s to the
  limited broadcast address, the multicast group and `127.0.0.1`.
- Agent answers `Query` packets with a unicast `Reply` to the sender.
- `lrd discover` binds an ephemeral UDP socket, sends `Query` immediately and
  again after 700 ms, and collects `Announce`/`Reply` packets for the timeout.

Handles: multiple interfaces (broadcast/multicast go out on each interface the
OS chooses), DHCP changes (peers are keyed by device ID and refreshed every
2 s; a peer expires after 12 s without an announce), sleep/wake, duplicate
names, firewall blocking (manual IP connection still works).

## Manual connection

`lrd connect <address>` accepts IPv4, IPv6 (bracketed `[addr]:port`) and host
names (resolved through the OS resolver). Default port 47821. The TLS peer
identity is pinned to the expected device ID when known.

## QUIC transport

- ALPN `lrd/1`. TLS 1.3 with Ed25519 mutual certificates (`rustls`, `ring`).
- Idle timeout 20 s, keep-alive every 4 s, handshake timeout 10 s on the client
  and 10 s on the host accept path.
- Datagram buffers 8 MiB each direction; oversized queues drop datagrams rather
  than growing (real-time frames are replaceable, newest wins).
- Streams: control (bidirectional, JSON lines; both sides cap a line at 256 KiB),
  file data (unidirectional, raw bytes after a `FileAccept`), chat and clipboard use
  the control stream. Only one file transfer may be in progress per session at a
  time; a second offer is rejected with `transfer_in_progress` until the current
  stream is paired/finished.
- Congestion control: QUIC's default (Cubic) with application-level adaptation
  on top (quality, scale, FPS).

## Session handshake

```
controller                                host
   |-- QUIC/TLS 1.3 (client cert) --------->|  peer ID from cert
   |-- Hello {peer, request, auth} -------->|  check claimed ID == TLS ID
   |<---------- ServerHello {codecs, monitors, ...}
   |                                         | auth::evaluate (prompt if needed)
   |<---------- AuthResult {ok, permissions, paired}
   |<---------- SessionStarted {session_id, codec, monitor, w, h}
   |<=========== video datagrams ===========|
   |-- Input / Clipboard / Chat / FileOffer ->|
   |-- EndSession -------------------------->|
   |<---------- SessionEnded ----------------|
```

## Control messages

JSON lines (max 256 KiB): `Hello`, `ServerHello`, `AuthResult`, `SessionStarted`,
`Input`, `ClipboardGet`, `ClipboardData`, `ClipboardSet`, `Chat`,
`SelectMonitor`, `SetQuality`, `Stats`, `LockRemote`, `EndSession`,
`SessionEnded`, `Error`, `FileOffer`, `FileAccept`, `FileReject`, `FileDone`,
`PairRequest`, `PairResult`.

## Media plane

- Video frames are MJPEG. Each frame is split into chunks of at most 1100 bytes
  with a 28-byte header (frame ID, chunk index/count, monitor, size, codec,
  timestamp, keyframe flag).
- The receiver keeps at most 8 incomplete frames in a `BTreeMap`; the oldest
  incomplete frame is discarded when a newer one arrives. Out-of-order chunks
  are placed by index. Chunks declaring more than 1100 payload bytes or an invalid
  header size are rejected before allocation. Incomplete frames are dropped and
  counted.
- Input is sent reliably on the control stream (never dropped, ordered), so
  key-up/key-down pairs cannot be lost.

## Reconnection and failure handling

0.3.0: protocol version 2. File streams start with a 16-byte `LRDFILE2` preamble
that carries the transfer id; one transfer is active per session. 0.2.0 peers are
not compatible with 0.3.0.

0.2.0: the GUI controller retries unexpected disconnects with bounded
exponential backoff (up to 5 attempts: 1, 2, 4, 8, 16 s) and shows the status.
Deliberate disconnect and authentication failures are never retried
automatically. The host releases all held keys/buttons on disconnect and ends
the session cleanly. Every reconnect is a new authenticated session; trust and
block policy are re-evaluated every time. The CLI controller still exits on
network loss (manual reconnect).

## Firewall guidance

Allow inbound UDP 47820 and 47821 from the local subnet only. Windows shows a
prompt on first run; allow private networks. On Linux use `ufw`/`firewalld`
rules limited to the LAN subnet. LRD never disables a firewall.
