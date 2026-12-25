# Controller setup guide

This guide covers the computer you use to view and control a remote host.

## 1. Find the host

- Open **Devices**. Hosts on the same LAN appear under **Discovered** (UDP 47820,
  broadcast/multicast/loopback). Click refresh if needed.
- If discovery is blocked by the network (guest Wi-Fi, VLANs, firewall), click
  **Connect** and type the host's IP address or host name, e.g. `192.168.1.20` or
  `192.168.1.20:47821`.
- On Linux, `hostname -I` shows your addresses; on Windows, `ipconfig` shows the IPv4
  address. The Host page shows the port (default 47821).

## 2. Choose authentication

- **Ask host**: the host user sees an approval dialog and decides.
- **Password**: type the host password.
- **Pairing code**: type the 6-digit code from the host's Host page. On success the
  host can trust your device.
- **Trusted device**: if the host already trusts this device, no prompt is needed.

The requested permissions are shown before connecting and must be within what the host
allows. Invalid credentials return a clear error (wrong password, rejected, too many
attempts, identity mismatch).

## 3. Use the session

- Move the pointer and type; input is forwarded only if the host granted control.
- Toggle fullscreen with the toolbar button or F11. Ctrl+Alt+R releases all remotely
  held keys and mouse buttons; losing canvas focus also releases them. These are
  viewer-local shortcuts; global OS hotkeys are not implemented.
- Fit-to-window is the default; switch to original resolution or adjust scale for
  sharper text or lower bandwidth.
- Use toolbar quality / FPS controls to adapt to the link. MJPEG is the codec.
- **Clipboard**: send local clipboard to host or get the host clipboard.
- **Files**: upload a selected local file; download a named remote file to your receive
  folder. Watch the progress bar. One transfer runs at a time per session; a second
  offer returns `transfer_in_progress`. Use **Cancel transfer** to stop a transfer;
  resume is not supported (`resume_not_supported`).
- **Display resolution** (Linux X11 hosts): enter width and height in the viewer and
  apply. The range is 320–7680; Windows hosts reply `resolution_unsupported`.
- **Chat**: text messages go to the host user.
- **Record**: writes received frames to an `.mjpeg` file in the recording folder.
- **Info**: FPS, kbps, RTT, dropped frames and remote resolution.
- **Disconnect**: ends the session deliberately. **Reconnect** retries manually.

## 4. Reconnection behavior

If the connection drops unexpectedly (network interruption, host restart), the
controller retries automatically with bounded backoff: up to 5 attempts, waiting 1, 2,
4, 8 and 16 seconds. The status is shown in the UI; pressing **Disconnect** stops the
retry loop. Deliberate disconnect and authentication failures are never retried
automatically.

Failures while reconnecting keep the last error visible. If the host is back but the
identity changed unexpectedly, the connection is refused (device spoofing protection).

## 5. Clipboard notes

- Linux X11: the controller reads and writes the X11 clipboard selection.
- Windows: uses the Win32 clipboard; built on the Windows CI runner, not exercised on
  physical Windows hardware here.
- Clipboard content is sent only when the host grants the clipboard permission.

## 6. When connection fails

Check [TROUBLESHOOTING.md](TROUBLESHOOTING.md): firewall UDP ports, same subnet,
hosting enabled, correct IP/port, authentication mode, lockout after failed attempts,
and Wayland-on-host limitation.
