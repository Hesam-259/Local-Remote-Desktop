# Installation and first run

Local Remote Desktop 0.2.0 installs the graphical application `lrd-desktop`, the host
agent `lrdd` (used by the GUI in the background) and the optional CLI `lrd`.
Normal users need no terminal, Rust, or Cargo once a package is installed.

> Packages and installers built from this repository are **unsigned**. Windows
> SmartScreen and some Linux desktops may show a warning; confirm only if you trust the
> source you built or downloaded from.

## Linux Mint 22.3 Cinnamon and Ubuntu (X11)

1. Install the `.deb` (built by `packaging/linux/build-deb.sh`, see
   [docs/PACKAGING.md](docs/PACKAGING.md)):

   ```sh
   sudo apt install ./lrd_0.2.0_amd64.deb
   ```

   Or use the AppImage: `chmod +x LRD-0.2.0-x86_64.AppImage` and double-click it.
   The `.deb` needs `libx11-6`, `libxcb1`, `libxkbcommon0`, `libfontconfig1`
   (recommended: `libxkbcommon-x11-0`).
2. Launch **Local Remote Desktop** from the application menu, or run `lrd-desktop`.
3. On first launch a new device identity is created in `~/.config/lrd` (mode 0600).
4. When hosting, allow UDP **47820/47821** in your firewall (ufw/Gufw) for your local
   subnet:

   ```sh
   sudo ufw allow from 192.168.0.0/16 to any port 47820:47821 proto udp
   ```

   Adjust the subnet to match your LAN.
5. For Wayland sessions: LRD detects Wayland and reports that native Wayland capture is
   not implemented. Log in to an **X11/Xorg** session (Cinnamon: login screen → session
   menu → Cinnamon (X11); Ubuntu: gear icon → Ubuntu on Xorg) to use screen capture and
   input. See [docs/PLATFORM_LIMITS.md](docs/PLATFORM_LIMITS.md).

### Optional background host on Linux

`lrdd` can run headless from a user service; the GUI starts/stops its own host engine
without it. To use the installed example service:

```sh
systemctl --user daemon-reload
systemctl --user enable --now lrd-host.service
```

The service is optional and not enabled by the package.

### Enabling start at login

Open **Settings → General → Start with system** (or toggle the startup option). This
writes `~/.config/autostart/lrd-desktop.desktop` with `--start-minimized`, so the
application starts in the tray.

## Windows 10 and Windows 11

### Installer

1. Run `LRD-Setup-0.2.0.exe` (built with Inno Setup, see
   [docs/PACKAGING.md](docs/PACKAGING.md)); it installs per-user into
   `%LOCALAPPDATA%\Programs\LRD` by default (or the directory you choose).
2. Shortcuts are added to the Start menu; optionally a desktop shortcut and a startup
   shortcut (`--start-minimized`).
3. Start **Local Remote Desktop** from the Start menu.
4. On first host start, allow **UDP 47820 and 47821** for **Private networks** in the
   Windows Defender Firewall prompt. Do not enable Public network access unless you
   intend to expose the host on that network.
5. The device identity is stored in `%APPDATA%\lrd` and its seed is protected with
   Windows DPAPI for the current user.

### Portable ZIP

Extract `LRD-0.2.0-windows-x64-portable.zip` anywhere and run `lrd-desktop.exe`.
Windows may warn that the executable is unsigned.

### Important Windows notes

- **Do not run the host as a Windows service.** A service runs in Session 0, which has
  no access to the interactive desktop. The GUI (`lrd-desktop`) and `lrdd run` run in
  the signed-in user's session and capture/control that desktop.
- The UAC secure desktop and the lock/login screen are protected OS surfaces; LRD does
  not bypass them. Input and capture stop or fail while such a surface is shown.
  See [docs/PLATFORM_LIMITS.md](docs/PLATFORM_LIMITS.md).
- Enabling "Start with system" writes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## First run checklist

1. **Identity**: open **Settings → Diagnostics** to confirm the device name and ID.
2. **Host**: open **Host**, enable remote access, choose authentication (approval by
   default, optional password, optional pairing), and review permissions.
3. **Approve incoming connections**: the host always shows an approval dialog for
   unknown devices unless you configured a password, pairing or trusted/unattended
   policy.
4. **Controller**: open **Devices**, wait for LAN discovery, or click **Connect** and
   type the host's IP address (`ipconfig` on Windows, `hostname -I` or the Host page on
   Linux). Test on the same machine with `127.0.0.1` first.
5. **File transfer**: choose a receive folder in Settings → Files; files are saved there
   with no overwrite (unique names are generated).

## Uninstall

- Linux (`.deb`): `sudo apt remove lrd`. Configuration in `~/.config/lrd` is kept;
  delete it manually if you want a clean reset.
- Linux (AppImage): delete the AppImage; remove `~/.config/lrd` and
  `~/.config/autostart/lrd-desktop.desktop` if desired.
- Windows: **Settings → Apps → Local Remote Desktop → Uninstall** or the Start-menu
  uninstaller. `%APPDATA%\lrd` (identity and trust) is preserved by default; delete it
  manually for a clean reset.

## Verify the installed package

The `.deb` built in this repository was installed and launched under X11/Xvfb in the
development environment (see [TESTING.md](TESTING.md)); real-desktop verification on
Windows, Linux Mint and Ubuntu hardware remains a manual step.
