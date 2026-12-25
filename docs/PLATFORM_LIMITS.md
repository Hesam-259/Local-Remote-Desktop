# Platform support and limitations (0.3.0)

This file states plainly what works, what is implemented but unverified on hardware,
and what is not implemented. Nothing here is bypassed silently.

## Linux

| Component | State |
|---|---|
| Slint GUI on X11 | Implemented; run under Xephyr/Xvfb in tests (software renderer) |
| Screen capture X11 | Implemented with XShm (`GetImage` fallback), RandR monitor enumeration; **not verified on a physical X server with real monitors** |
| Input injection X11 | Implemented with XTest; exercised against Xephyr (virtual X11), not a physical desktop |
| Clipboard X11 | Implemented with the X11 selection protocol in a background thread; round-trip test passes under X11 (Xephyr/Xvfb), not verified on a physical desktop |
| Clipboard Wayland | Not available (X11 path only) |
| Audio playback/capture | **Not implemented** (no PipeWire/PulseAudio/WASAPI pipeline). No working audio controls are exposed; Settings shows an unavailable notice. |
| Wayland screen capture/input | **Not implemented.** Exact blocker: no XDG Desktop Portal ScreenCast/RemoteDesktop session code (`ashpd`/D-Bus), no PipeWire stream negotiation/frame acquisition, and no portal permission/consent UI exist in this tree. Wayland sessions are detected and hosting reports a clear unsupported message; LRD does not bypass compositor permissions or use XWayland as a hidden capture path. |
| Multi-monitor / resolution change | RandR enumeration and resolution setting implemented (injected-callback and Xephyr tests only); **not verified on physical monitors**. Windows returns `resolution_unsupported`. |
| Autostart | XDG autostart `.desktop` entry with `--start-minimized`; optional systemd user service example installed by packages |
| Identity storage | `~/.config/lrd/identity.key` mode 0600. Secret Service/keyring integration is **not implemented** (no D-Bus Secret Service client in the dependency tree); the documented fallback is the 0600 file. |

Required/tested session type: **X11/Xorg** (Linux Mint 22.3 Cinnamon X11 session, Ubuntu
on Xorg). The application still launches on Wayland and can act as a controller; hosting
capture reports unsupported.

## Windows 10 / 11

| Component | State |
|---|---|
| GUI (Slint, software renderer) | Builds on the Windows CI runner; the CI runner has no interactive desktop, so window capture/rendering on a physical Windows desktop is not verified here |
| Screen capture | GDI `BitBlt` implemented; builds and unit tests pass on the Windows CI runner; not exercised on a real desktop here |
| Input injection | `SendInput` implemented; builds and unit tests pass on the Windows CI runner; not exercised on a real desktop here |
| Clipboard | Win32 clipboard implemented; builds on the Windows CI runner; not exercised on a real desktop here |
| DPAPI identity protection | Implemented (`DPAPI1` prefix + `CryptProtectData`/`CryptUnprotectData`); builds on the Windows CI runner; not verified on a physical Windows machine here |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` with `--start-minimized`; builds on the Windows CI runner; not verified on a physical Windows machine here |
| Multi-monitor | `EnumDisplayMonitors` implemented; builds on the Windows CI runner; not verified on hardware here |
| Audio | **Not implemented** |

### Windows security surfaces (documented limits, not bypassed)

- **UAC secure desktop** and the **lock/login screen** are separate protected desktops.
  GDI capture and `SendInput` in the interactive user session do not capture or control
  them.
- **Session isolation**: a Windows service runs in Session 0 and cannot access the
  interactive desktop. LRD's host runs in the signed-in user's session and is not
  installed as a service.
- Elevated applications may reject input from a lower-integrity process (Windows UIPI);
  LRD does not automatically elevate and does not bypass UIPI. Running the host at the
  same integrity level as the target window is the standard limitation.

## Both platforms

- Video codec is **MJPEG only**. H.264/HEVC/AV1 and hardware encode/decode are not
  implemented; codec negotiation rejects them with an unsupported-codec error.
- Audio: **not implemented**. There is no Opus codec, no WASAPI capture/playback, no
  PipeWire/PulseAudio capture/playback, no audio datagram channel, and no working
  mute/volume/device UI; the permission bit and Settings notice exist only. This is
  not advertised as working.
- File transfer: **one transfer at a time per session**; concurrent offers are
  rejected with `transfer_in_progress`. Cancel is implemented (`FileCancel`). Resume,
  pause and partial-transfer resumption are not supported (non-zero offset is
  rejected with `resume_not_supported`). Failed temporary `.lrd-*.part` files are removed.
- Session resumption: not implemented; after a drop the controller opens a new
  session with a new handshake (bounded retry policy in `lrd-core::reconnect`).
- Privacy mode suppresses the frames sent to the controller (black frames). It does
  **not** blank the physical monitor or stop local input.
- Viewer-local shortcuts F11 (fullscreen) and Ctrl+Alt+R (release keys) are implemented;
  global OS hotkeys, OS notifications, OS keyring integration and a log-management UI
  are not implemented (log management is in the CLI).
- Package installers built from this tree are unsigned.
- Real two-machine LAN verification (Wi-Fi/Ethernet roaming, host restart, firewall
  prompts) was not possible here; see [TESTING.md](../TESTING.md).
