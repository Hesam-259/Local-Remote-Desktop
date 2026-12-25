# User guide

Local Remote Desktop (LRD) 0.3.0 has one graphical application, `lrd-desktop`, with a
sidebar for **Dashboard**, **Devices**, **Host**, **Settings**, **Diagnostics** and the
active **Session** viewer. English and Persian (RTL) are supported.

## Dashboard

![Dashboard, dark theme](docs/screenshots/01-dashboard-dark-en.jpg)

- Shows the product logo and name, whether this computer is hosting, and quick actions.
- Lists discovered computers, trusted devices, favorites and recent connections.
- **Connect** opens the manual connection dialog (IP address or host name, optional
  port, authentication method).
- Shows meaningful status/error messages in the banner area and a diagnostics summary.

## Devices

![Devices](docs/screenshots/02-devices-dark-en.jpg)

- **Discovered** lists LAN hosts announced by UDP discovery. Click refresh to scan again.
- **Trusted** lists devices you paired with or approved as trusted. You can rename,
  set permissions, revoke trust, or block a device.
- **Favorites** and **Recent** lists are persisted in the configuration.
- Blocking a device rejects future connections and terminates its active session
  within about 0.6 s with "blocked by host".

## Connecting

![Connect dialog](docs/screenshots/06-connect-dialog-dark-en.jpg)

1. Pick a discovered device or enter an IP/host name (default port 47821).
2. Select one authentication method:
   - **Ask host** — the host user approves the request in a dialog.
   - **Password** — uses the host password (Argon2id-verified, rate-limited).
   - **Pairing code** — enter the 6-digit code shown on the host; on success the host
     can trust this device.
   - **Trusted device** — used automatically when the device is already trusted.
3. Choose the requested permissions (view only, control, clipboard, files, audio,
   recording, system). The host caps permissions according to policy.
4. The connection shows progress; there is no cancel button during connection setup. On success the **Session** view
   opens. If the connection drops (not a deliberate disconnect and not an auth failure),
   the GUI retries with bounded backoff (1, 2, 4, 8, 16 s; maximum 5 attempts) and shows
   the status.

On the host, an approval dialog shows the device name, ID prefix, address and requested
permissions. **Approve** or **Reject** sends the decision back to the controller. The
dialog is never auto-approved unless the user configured a password, pairing, trusted
device or unattended policy.

## Host

![Host](docs/screenshots/03-host-dark-en.jpg)

- **Enable remote access** starts or stops hosting in this process; the tray offers the
  same toggle.
- Shows device identity, device name, port, pairing code (derived from the two device
  IDs) and current active sessions.
- **Permissions** lets you review the default permissions for new, trusted and
  unattended connections.
- **Trusted devices** can be renamed, have permissions changed, be revoked or blocked.
- **Unattended access** requires a configured password; it can additionally require a
  trusted device. It is off by default.
- **Security events** shows the recent audit log (logins, approvals, rejections,
  blocks, file transfers). Passwords, keys and file contents are never logged.
- **Privacy mode** sends solid black frames to the controller instead of the live
  screen. It does not turn off the physical monitor and does not stop local input.
  Toggle it from the Host page or with the `privacy` CLI policy.

See [docs/HOST_GUIDE.md](docs/HOST_GUIDE.md) for setup recommendations.

## Session viewer

![Viewer](docs/screenshots/12-viewer-dark-en.jpg)

The Session view opens when a connection succeeds. It includes:

- **Live screen** with aspect-preserving scaling; **Fit to window** and **Original
  resolution** modes.
- **Mouse and keyboard forwarding** when the host granted control permission. Input is
  relative to the remote screen; mouse buttons, wheel, modifier keys and text work.
- **Toolbar**: fullscreen toggle, scaling, monitor selection (enumerated from the host),
  quality and frame-rate controls, clipboard sync buttons, file transfer, chat,
  recording, session info, reconnect and disconnect.
- **Clipboard**: sends the local clipboard to the host and fetches the remote clipboard.
- **Files**: pick a local file to upload, or type/select a remote file and choose a
  local destination folder to download. Progress is shown. One transfer runs at a
  time per session; starting another while one is active returns
  `transfer_in_progress`. Use **Cancel transfer** to stop an active transfer. Resume
  is not supported (`resume_not_supported`).
- **Chat**: send and receive text messages with the host user.
- **Recording**: start/stop recording of received frames to an `.mjpeg` file.
- **Session info** shows FPS, bitrate, RTT, dropped frames, resolution and the codec
  (MJPEG).
- **Reconnect** triggers a new connection attempt; **Disconnect** ends the session
  deliberately and never auto-reconnects.

Use the toolbar fullscreen button or **F11** to enter or leave fullscreen. **Ctrl+Alt+R**
releases all keys and mouse buttons held on the host; losing focus of the remote canvas
also releases them. These shortcuts work only while the viewer has focus; global OS
hotkeys and OS notifications are not implemented. The session tab is scrollable for
small windows.

### Limits in the viewer

- **Audio controls are not present as working features** because audio streaming is
  not implemented in 0.3.0. The protocol permission exists but no audio is sent.
- Monitor selection and remote resolution changes use the host's platform backend;
  resolution change requires the display permission and works on Linux X11 (RandR).
  Windows reports `resolution_unsupported`; the request is never faked.
- MJPEG is the only video codec. H.264/HEVC/AV1 are not implemented.

## Settings

![Settings](docs/screenshots/04-settings-dark-en.jpg)

All settings persist immediately to `config.json` in the configuration directory:

- **General**: device name, language (English / فارسی), theme (dark / light / system),
  start with system (writes an XDG autostart entry on Linux, HKCU Run key on Windows).
- **Network**: listening port (default 47821) and local network information.
- **Security**: set or clear the host password (stored as Argon2id hash), permissions
  policy for new/trusted/unattended peers, unattended access and trusted-device
  requirement, pairing on/off, clipboard and file-transfer toggles.
- **Files**: receive folder, shared folder allowed for download, recording folder, and
  the recording toggle.
- **Streaming**: max FPS, JPEG quality and max bitrate (MJPEG).
- **Audio**: shows that audio streaming is not available in 0.3.0.
- **Diagnostics**: button to run diagnostics and open the Diagnostics page.
- **About**: application name and version.
- **Hotkeys, notifications and log-management UI** from the design brief are not
  implemented in 0.3.0; log management is available in the CLI: `lrd logs
  [--limit N] [--search TEXT] [--json] [--export FILE] [--rotate] [--clear]`.

Persian (فارسی) switches the whole interface to right-to-left layout: sidebar, cards,
dialogs, forms and navigation mirror correctly, and numbers/IDs remain readable.

![Persian dashboard](docs/screenshots/07-dashboard-dark-fa.jpg)

## System tray

When a tray is available, closing the window hides it to the tray. The tray menu has
**Open**, **Start/Stop hosting**, current connection status, **Settings** and **Quit**.
If no tray is available (or `--no-tray` is passed), the application logs a message and
keeps running without a tray icon, and closing the window quits the application
cleanly (saves config, disconnects the controller, stops the host).

## Diagnostics

![Diagnostics](docs/screenshots/05-diagnostics-dark-en.jpg)

Shows OS, display server and backend availability, identity, config directory, security
log path, and the current host/controller state. Use **Copy** to copy the report for
troubleshooting. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md).

## CLI (optional)

```sh
lrd status
lrd discover --timeout 3
lrd connect 192.168.1.20 --approval        # or --password, --pair CODE
lrd logs --limit 20                        # security events; also --search, --export, --rotate, --clear
lrdd run                                   # headless host agent, config from ~/.config/lrd
lrdd --rotate-logs                         # or --clear-logs, --export-logs FILE
```
