# Platform support and limitations (0.2.0)

This file states plainly what works, what is implemented but unverified on hardware,
and what is not implemented. Nothing here is bypassed silently.

## Linux

| Component | State |
|---|---|
| Slint GUI on X11 | Implemented; run under Xephyr/Xvfb in tests (software renderer) |
| Screen capture X11 | Implemented with XShm (`GetImage` fallback), RandR monitor enumeration; **not verified on a physical X server with real monitors** |
| Input injection X11 | Implemented with XTest; compiled, not exercised on a real desktop |
| Clipboard X11 | Implemented with the X11 selection protocol in a background thread; round-trip test passes under X11 (Xephyr/Xvfb), not verified on a physical desktop |
| Clipboard Wayland | Not available (X11 path only) |
| Audio playback/capture | **Not implemented** (no PipeWire/PulseAudio/WASAPI pipeline). No working audio controls are exposed; Settings shows an unavailable notice. |
| Wayland screen capture/input | **Not implemented.** XDG Desktop Portal + PipeWire is the correct path and is not built yet. Wayland sessions are detected and hosting reports a clear unsupported message; LRD does not bypass compositor permissions. |
| Multi-monitor / resolution change | RandR enumeration and resolution setting implemented; unverified on hardware |
| Autostart | XDG autostart `.desktop` entry with `--start-minimized`; optional systemd user service example installed by packages |
| Identity storage | `~/.config/lrd/identity.key` mode 0600. No Secret Service/keyring integration yet. |

Required/tested session type: **X11/Xorg** (Linux Mint 22.3 Cinnamon X11 session, Ubuntu
on Xorg). The application still launches on Wayland and can act as a controller; hosting
capture reports unsupported.

## Windows 10 / 11

| Component | State |
|---|---|
| GUI (Slint, software renderer) | Compiles for Windows targets; not run on Windows here |
| Screen capture | GDI `BitBlt` implemented; not run on Windows here |
| Input injection | `SendInput` implemented; not run on Windows here |
| Clipboard | Win32 clipboard implemented; not run on Windows here |
| DPAPI identity protection | Implemented (`DPAPI1` prefix + `CryptProtectData`/`CryptUnprotectData`); not run on Windows here |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` with `--start-minimized`; not run on Windows here |
| Multi-monitor | `EnumDisplayMonitors` implemented; not run on Windows here |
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
- Audio: not implemented (see above).
- Session resumption, pause/resume of file transfers: not implemented. File transfer
  re-request is manual after a failure.
- Hotkeys/notification settings, OS keyring integration and log-management UI from the
  design brief are not implemented.
- Package installers built from this tree are unsigned.
- Real two-machine LAN verification (Wi-Fi/Ethernet roaming, host restart, firewall
  prompts) was not possible here; see [TESTING.md](../TESTING.md).
