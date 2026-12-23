# Installation

## Current state (0.1.0)

There are no ready-made installers yet. The application is installed by
building from source and copying two binaries. Packaging scripts exist in
`packaging/` but **have not been built or tested in this release**; do not
assume a generated package works until it has been verified on the target OS.

## Linux (Ubuntu, Linux Mint)

```bash
cargo build --release --workspace
sudo install -m 0755 target/release/lrd  /usr/local/bin/lrd
sudo install -m 0755 target/release/lrdd /usr/local/bin/lrdd
```

Run the host agent in a terminal (or from your desktop's autostart):

```bash
lrdd
```

Configuration lives in `~/.config/lrd` (`config.json`, `identity.key`),
data (received files, history, logs, recordings) in `~/.local/share/lrd`.
Set `LRD_CONFIG_DIR` to relocate both.

### XDG autostart (optional, manual for now)

Create `~/.config/autostart/lrdd.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Local Remote Desktop Agent
Exec=lrdd
X-GNOME-Autostart-enabled=true
```

Only works in an X11 session. In a Wayland session capture is unavailable.

### Firewall

Allow UDP 47820 (discovery) and UDP 47821 (sessions) from the local subnet
only, for example with `ufw`:

```bash
sudo ufw allow from 192.168.0.0/16 to any port 47820 proto udp
sudo ufw allow from 192.168.0.0/16 to any port 47821 proto udp
```

LRD never changes firewall rules itself.

## Windows 10 / 11

Build on Windows with the MSVC toolchain:

```powershell
cargo build --release --workspace
```

Copy `target\release\lrd.exe` and `target\release\lrdd.exe` to a folder such
as `%LOCALAPPDATA%\LRD\`. Add that folder to `PATH` if you want to run `lrd`
from any terminal.

The first time `lrdd` listens, Windows Defender Firewall shows a prompt.
Allow it on **Private networks only** (or create an inbound rule for UDP
47820/47821 scoped to the local subnet). Do not run the application as
Administrator; it is designed as a normal per-user process and does not work
on the UAC secure desktop.

Configuration lives in `%APPDATA%\LRD`, data in `%LOCALAPPDATA%\LRD`.

## Upgrades

Configuration survives upgrades because it is stored outside the binary
directory. Replace the binaries; the identity key and config remain.

## Uninstall

Delete the binaries and, if desired, the configuration and data directories.
No services, drivers or registry keys are installed in 0.1.0.
