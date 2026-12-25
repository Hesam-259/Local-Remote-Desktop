# Host setup guide

This guide covers the computer that will be controlled.

## 1. Start hosting

Open **Local Remote Desktop → Host** and turn **Enable remote access** on. The status
card shows the listening port (UDP 47821) and the device name/ID. Discovery announces
the host on the local network on UDP 47820.

You can also start the host from the tray menu. `lrdd run` provides the same session
engine without the GUI (no graphical approval dialog; configure password/pairing/trust
first).

## 2. Choose how controllers authenticate

| Method | When to use | Notes |
|---|---|---|
| **Approval** (default) | Interactive sessions on your own LAN | You approve each request in the dialog. Never auto-approved. |
| **Password** | Convenient access for people you trust | Set a strong password in Settings; Argon2id hash stored; failures are rate-limited and locked out. |
| **Pairing code** | First-time pairing | The 6-digit code is derived from both device IDs; after pairing the device can be trusted. Verify the caller out-of-band. |
| **Trusted device** | Reconnecting your own devices | Manage in Host → Trusted devices. Each trusted device has explicit permissions and can be revoked. |
| **Unattended** | Headless access you explicitly want | Requires a password and can require a trusted device. Off by default. |

## 3. Set permissions

Default permissions apply per category (untrusted, trusted, unattended). The available
bits are: **view**, **control** (mouse/keyboard), **clipboard**, **files**, **audio**,
**record**, **system**. The host enforces permissions per session; forbidden
operations return `permission_denied` and are logged.

- Give **view** only to observers.
- **control** allows input injection. Grant it only to devices you trust.
- **files** allows uploads to the receive folder and download of requested files;
  one transfer at a time per session (`transfer_in_progress` for a second offer),
  cancel is supported (`FileCancel`); resume is rejected with `resume_not_supported`.
- **system** allows actions such as locking the remote workstation where supported.
- **display** allows monitor selection and resolution changes (Linux X11 only;
  Windows reports `resolution_unsupported`).
- **audio** exists in the protocol but audio streaming is not implemented in 0.3.0.

## 4. Trust, block, revoke

- **Trust** a device after a successful pairing or approval from the Host or Devices
  page, with the permissions you select.
- **Revoke** removes trust immediately; an active session from a previously trusted
  device is terminated with "trust revoked by host" within about 0.6 s.
- **Block** rejects future connections and terminates an active session with
  "blocked by host" within about 0.6 s.

## 5. Security events and logs

The Host page and Diagnostics show recent security events. The audit log records
authentication results, approvals/rejections, blocks/revocations, session starts/ends
and file transfers. It never records passwords, private keys, clipboard contents or
file contents. The log rotates by size. There is no log-management page in the GUI;
use the CLI for management: `lrd logs --limit N`, `lrd logs --search TEXT`,
`lrd logs --json`, `lrd logs --export FILE`, `lrd logs --rotate`, `lrd logs --clear`.
The headless agent accepts `lrdd --clear-logs`, `--rotate-logs` and `--export-logs FILE`.

**Privacy mode** (Host page or config `privacy_mode`) sends solid black frames to the
controller only. It does not blank the physical monitor and does not block local input.

## 6. Linux hosting notes

- Use an **X11/Xorg** session for screen capture and input. The native backend uses
  XShm/GetImage, XTest and RandR and enumerates monitors.
- On Wayland the application reports that native capture is not implemented and does
  not bypass the compositor's security boundary or use XWayland as a hidden capture
  path. XDG Desktop Portal + PipeWire is not implemented in 0.3.0.
- Install the `.deb` for desktop entry, icons and the optional user service example
  `lrd-host.service` (`systemctl --user enable --now lrd-host.service`). Do not enable
  the service and the GUI host at the same time on the same port.
- Firewall: allow UDP 47820/47821 from your LAN only.

## 7. Windows hosting notes

- Run the GUI or `lrdd run` in your signed-in interactive session. Do **not** register
  it as a Windows service: Session 0 has no interactive desktop.
- Allow UDP 47820/47821 on **Private** networks only.
- The UAC secure desktop and lock screen are not captured or controlled; this is a
  Windows security boundary, not a bug.
- The identity key is protected with DPAPI for the current user.

## 8. Multiple sessions

Active sessions are listed on the Host page. Each session runs independently with its
own permissions. `lrd-core` applies connection rate limits and approval timeouts to
protect the host from abuse. If you need to cut all access, turn hosting off and/or
block the device.
