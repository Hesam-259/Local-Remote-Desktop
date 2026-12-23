# User guide (0.1.0, CLI)

## Roles

- **Host (controlled) computer** — runs `lrdd`, shares its screen and accepts
  input.
- **Controller computer** — runs `lrd` subcommands, sees the remote desktop
  frames and sends input.

Both binaries can run on the same machine; there are no accounts.

## 1. Start the host agent

```bash
lrdd
```

The agent prints its device name, device ID, listen address and LAN IP, runs
discovery, and prompts in the terminal when a device asks to connect:

```
=== Incoming connection request ===
Laptop wants to connect and asks for view, mouse, keyboard access
  device: Laptop (a1b2c3…)
  from: 192.168.1.30:52144
  requested permissions: view, mouse, keyboard, clipboard, file_transfer, display, system
Approve [y/N]:
```

Answer `y` to allow or anything else to reject. Requests that need approval are
rejected when the agent is started with `--deny-all`, when stdin is not a
terminal and `/dev/tty` is unavailable, and always when the device is blocked.

### Host configuration in 0.1.0

There is no settings screen yet. Edit `~/.config/lrd/config.json` (or
`%APPDATA%\LRD\config.json`) and restart `lrdd`. Important fields:

- `device_name`, `language` (`en`/`fa`), `theme` (stored for the future UI)
- `max_fps`, `max_bitrate_kbps`, `jpeg_quality`, `quality_preset`
- `default_permissions`: permissions a newly approved or password session may
  get (comma features are bits, see `lrd-proto`)
- `trusted_permissions`: permissions granted to trusted devices
- `unattended`, `unattended_require_trusted`
- `allow_pairing`, `clipboard_sync`, `file_transfer_enabled`
- `receive_dir`, `recording_dir` (paths)

`config.json` is written atomically; if it is corrupt it is moved to
`config.json.corrupt` and defaults are used.

## 2. Discover devices

```bash
lrd discover            # 3 second scan of the local network
lrd discover --json
```

Each result shows name, short device ID, address and whether unattended access
is enabled. Discovery uses signed UDP packets; a device cannot impersonate
another device ID.

## 3. Connect

```bash
lrd connect 192.168.1.20 --auth approval
lrd connect 192.168.1.20 --auth password     # LRD_PASSWORD or prompt
lrd connect 192.168.1.20 --auth pair         # enter the code shown on the host
```

Useful options:

- `--permissions view,mouse,keyboard,clipboard,file_transfer,display,system`
  or `--view-only`
- `--fps 60 --bitrate 20000`
- `--duration 60` keep the session for 60 s; `--json` prints machine-readable
  stats lines
- `--record out.mjpeg` writes received JPEG frames
- `--send-file path` sends a file (requires `file_transfer`)
- `--get-clipboard`, `--set-clipboard "text"` (requires `clipboard`)
- `--chat "message"`
- `--lock` asks the host to lock its workstation (requires `system`)
- `--select-monitor 1` switches the captured monitor
- `--interactive` reads control commands from stdin
- `--expected <device-id>` pins the host identity (otherwise the pinned ID from
  the trust/known-device list is used when present; first contact is TOFU)

Without `--duration`, `--record`, `--json` or `--interactive`, `lrd connect`
runs the one-shot actions and closes the session.

### Interactive commands

```
move X Y
click left down | click left up   (left, right, middle, back, forward)
scroll DX DY                       (dy > 0 scrolls up)
key a down | key enter up          (letters, digits, f1..f12, arrows, modifiers, punctuation)
text Hello world                   (ASCII only; maps to real key events)
chat message
clip-get
clip-set text
monitor 1
lock
quit
```

Coordinates are pixels in the captured frame of the selected monitor.

## 4. Pairing (trusted device)

1. On the controller: `lrd pair 192.168.1.20`.
2. Both sides derive the same six-digit code from the two device IDs. The host
   prints it in the approval prompt; the controller prints it too.
3. Confirm that the host shows the same code and approve on the host (`y`).
4. The device is now trusted on the host: future connections with `--auth
   approval` start without a prompt and receive the host's `trusted_permissions`.

Revoke with `lrd trust remove <device-id>` on the host, or block with
`lrd block <device-id>`. Blocking revokes trust immediately.

## 5. Password and unattended access

On the host:

```bash
lrd password set            # Argon2id hash stored in config.json; never plaintext
lrd password status
lrd password clear
```

To allow connections without a local prompt, set `"unattended": true` in the
host config. Password authentication is then accepted without a prompt for
trusted devices (when `unattended_require_trusted` is true, the default) and
for any device when the flag is false. After 5 failed password attempts from
one IP address the host locks that address out for 60 seconds.

## 6. Clipboard, files, chat, recording

- Clipboard sync is bidirectional while the session is open: the host watches
  its clipboard and pushes changes; the controller can read/write through
  `--get-clipboard`/`--set-clipboard` or interactive `clip-get`/`clip-set`.
  Echo loops are suppressed by comparing with the last text exchanged.
  Linux X11 hosts do not have clipboard integration in 0.1.0 (Windows does).
- Files are sent with `--send-file` or while interactive by the host. In 0.1.0
  the controller initiates transfers (`lrd connect … --send-file`); there is no
  download command yet. Received files go to `receive_dir` (default
  `<data>/received`), are never overwritten (`name (1).ext` is used), are
  verified with SHA-256, and unsafe names are rejected.
- Chat messages appear in both terminals (`--chat` or interactive `chat`).
- Recording writes concatenated JPEG frames to the path given with `--record`
  on the controller. Play with `ffmpeg -i out.mjpeg out.mp4` or a player that
  reads MJPEG.

## 7. History, logs, diagnostics

```bash
lrd history                 # local connection history; --clear to delete
lrd logs --limit 20         # security log (no passwords or clipboard data)
lrd diagnostics             # platform, monitors, capture, codec, port checks
lrd status                  # local identity and config summary
```

## 8. Language and theme

`lrd --lang fa status` prints Persian labels; number formatting supports
Persian digits. `i18n.rs` holds the complete en/fa table and the RTL direction.
No graphical interface renders it yet in 0.1.0.

## Limitations you will notice

- **No GUI**: normal operation is through the CLI.
- **Linux Wayland**: capture/input unsupported; use an X11 session.
- **Windows UAC**: elevated windows and the secure desktop cannot be controlled.
- **Locking the remote host** may stop capture (Windows secure desktop).
- **No automatic reconnect** after a network drop; reconnect manually.
- **Codec**: MJPEG only (higher bandwidth than H.264).
- **Audio**: not available.
- **No two-way file browsing**: sending from controller to host only.
