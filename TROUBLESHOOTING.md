# Troubleshooting

## First checks

```bash
lrd diagnostics      # platform, capture, monitors, codec, clipboard, ports
lrd status           # identity, config summary
lrd logs --limit 20  # security events
```

## Linux

**"Wayland sessions are detected but the XDG portal/PipeWire capture backend is
not implemented"**
LRD 0.2.0 supports X11 capture/input only. At the login screen choose "Ubuntu on
Xorg" / "Cinnamon (X11)" (on Linux Mint: edit the session from the login
screen). Native Wayland support needs XDG Desktop Portal ScreenCast/RemoteDesktop
sessions with PipeWire and is not implemented in this release; the application
does not try to bypass compositor restrictions or use XWayland as a hidden
capture path.

**"cannot open X11 display" / DISPLAY is not set**
Run `lrdd` inside the graphical user session (not over SSH without X
forwarding). `echo $DISPLAY` must print something like `:0`.

**"the X server has no XTEST extension"**
XTest is required for input injection. Standard Xorg servers include it; some
kiosk setups disable it. Check with `xdpyinfo | grep XTEST`.

**Capture works but input does not**
Check `xdpyinfo | grep -i xtest`. Under XWayland some compositors restrict
synthetic input; use a real X11 session.

**No devices found by `lrd discover`**
- Both computers must be on the same subnet and not on a "guest"/client-isolated
  Wi-Fi network.
- Allow UDP 47820 and 47821 in the firewall for the local subnet.
- Some networks block broadcast and multicast; connect manually with
  `lrd connect <ip>`.
- Check that `lrdd` is running and printed its LAN IP.

**Clipboard does not sync from a Linux host**
X11 clipboard integration is implemented in 0.2.0 (Linux X11) and Windows hosts support
it. It was tested in-process against Xephyr (X11 selection protocol), not on a
physical desktop. If sync fails, check that the clipboard permission is granted and
that both sides run the same version.

## Windows

**Firewall prompt on first start**
Allow on private networks only, or add an inbound rule for UDP 47820 and 47821
limited to the local subnet. LRD never changes firewall rules itself.

**Elevated windows / UAC prompts are not visible or controllable**
By design the agent runs as a normal user and cannot capture or control the
secure desktop. Run the application in the target's normal desktop session.

**After requesting remote lock, the screen stops updating**
`LockWorkStation` switches to the secure desktop, which cannot be captured.
Unlock on the remote machine; the session can then be ended from the
controller.

**SmartScreen / antivirus warning**
Binaries and installers are unsigned in 0.2.0. Build from source, or confirm the
download came from this repository.

## Connection and authentication

**"identity mismatch" / "peer identity mismatch"**
The device at that address presented a different key than the pinned one
(DHCP reassignment or a changed identity file). Verify the device, remove the
old entry if intended (`lrd trust remove`, or delete the matching
`known_devices` entry in the controller's `config.json`).

**"too many failed attempts; try again in Ns"**
Five failed password attempts from one IP caused a 60 s lockout. Wait and retry
with the correct password.

**"invalid password"**
The password does not match the host's Argon2id hash. Reset on the host with
`lrd password set`.

**"password authentication is not configured on this device"**
Set it on the host with `lrd password set`, or use `--auth approval` / pairing.

**Approval prompt never appears on the host**
`lrdd` must run in a terminal it can read (`stdin` or `/dev/tty`). If it was
started as a background process without a terminal, only trusted devices or
unattended password sessions work. Do not use `--approve-all` except on
isolated test networks.

**"no video codec is supported by both devices"**
Controller and host must both support MJPEG (the only implemented codec in
0.2.0). Update both sides to the same version.

**"blocked"**
The device ID is in the host's block list. Remove with `lrd unblock <id>` on
the host.

**Pairing code does not match**
Both sides must use the same device identities. The code is derived from both
device IDs; if that device's identity changed (key file regenerated), pair
again.

## Files

**Transfer rejected with an error**
- `permission_denied`: the host did not grant `file_transfer`.
- `file_transfer_disabled`: `file_transfer_enabled` is false in the host config.
- `invalid file name`: the name contains path separators, `..`, reserved
  Windows names, control characters, etc. Rename the file.
- `checksum mismatch` / `size mismatch`: the transfer was corrupted or
  truncated; retry.
- `resume_not_supported`: continuing an interrupted transfer is not implemented.
- `transfer_in_progress`: another upload/download is already active for this
  session. Wait for it to finish; transfers cannot be cancelled in 0.2.0.
- `file too large`: the file exceeds the 16 GiB limit.

## Configuration

**Config file corrupt**
LRD moves it to `config.json.corrupt` and starts with defaults. Restore the
backup if needed. Check `lrd logs`.

**Reset everything**
Stop `lrdd`, delete the config directory (`~/.config/lrd` or
`%APPDATA%\LRD`) and data directory. A new identity is generated on next start
(paired devices must pair again).

## Recording

Recording is controller-side only (`lrd connect --record file.mjpeg`). The
file contains concatenated JPEG frames; use a player that understands MJPEG or
convert with `ffmpeg -i file.mjpeg out.mp4`.

## Still stuck

Collect `lrd diagnostics`, `lrd logs --limit 50`, and the `lrdd` terminal
output. Do not share `identity.key` or `config.json` publicly.


## 0.2.0 graphical application notes (see also the sections above)

- **Wayland session**: hosting reports that native Wayland capture is not
  implemented. Log in to an X11/Xorg session (Cinnamon: Cinnamon (X11); Ubuntu:
  Ubuntu on Xorg). The GUI can still run as a controller on Wayland.
- **No audio controls**: audio streaming is not implemented in 0.2.0; Settings
  shows an unavailable notice. Do not expect remote sound.
- **Windows service**: do not install the host as a service. Run the GUI or
  `lrdd run` in the signed-in session; Session 0 cannot capture the desktop.
- **Package**: the `.deb` installs `lrd-desktop`, `lrd` and `lrdd`; if the
  binary starts from the terminal but not the menu, verify the desktop entry
  and icons are installed (`dpkg -L lrd`).
- **Tray**: if a tray is available, closing the window hides it to the tray; use
  **Quit** in the tray menu to exit. If no tray is available (some Wayland
  desktops, `--no-tray`), the application logs a note and closing the window
  quits the application cleanly (host stopped, config saved, session closed).
- **Blocked session**: blocking a device ends its active session within about
  one second with "blocked by host".
