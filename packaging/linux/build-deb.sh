#!/usr/bin/env bash
# Build a Debian/Ubuntu package for Local Remote Desktop (LRD).
# Builds the GUI (lrd-desktop), host agent (lrdd) and CLI (lrd).
# Requires: cargo, dpkg-deb. Run from anywhere; output goes to packaging/out/.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
OUT="$ROOT/packaging/out"
STAGE="$OUT/deb/lrd_${VERSION}_amd64"

cd "$ROOT"
if [ "${LRD_SKIP_BUILD:-0}" != "1" ]; then
  cargo build --release --workspace
fi

rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/doc/lrd" \
         "$STAGE/usr/share/applications" "$STAGE/usr/share/icons/hicolor" \
         "$STAGE/usr/lib/systemd/user"

install -m 0755 target/release/lrd-desktop "$STAGE/usr/bin/lrd-desktop"
install -m 0755 target/release/lrd         "$STAGE/usr/bin/lrd"
install -m 0755 target/release/lrdd        "$STAGE/usr/bin/lrdd"

for s in 32 64 128 256; do
  d="$STAGE/usr/share/icons/hicolor/${s}x${s}/apps"
  mkdir -p "$d"
  install -m 0644 "crates/lrd-gui/assets/icon-${s}.png" "$d/lrd.png"
done

cat > "$STAGE/usr/share/applications/lrd-desktop.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Local Remote Desktop
Name[fa]=میز راه دور محلی
Comment=LAN-only remote desktop host and controller
Comment[fa]=میز راه دور تنها در شبکه محلی
Exec=lrd-desktop
Icon=lrd
Terminal=false
Categories=Network;RemoteAccess;
Keywords=remote;desktop;lan;rdp;vnc;
StartupNotify=true
EOF

cat > "$STAGE/usr/lib/systemd/user/lrd-host.service" <<'EOF'
[Unit]
Description=Local Remote Desktop host (headless agent, optional)
After=graphical-session.target

[Service]
Type=simple
ExecStart=/usr/bin/lrdd run
Restart=on-failure
RestartSec=3

[Install]
WantedBy=graphical-session.target
EOF

install -m 0644 README.md USER_GUIDE.md INSTALLATION.md TROUBLESHOOTING.md SECURITY.md \
  LICENSE LICENSE-MIT THIRD_PARTY_LICENSES.md "$STAGE/usr/share/doc/lrd/"
install -m 0644 packaging/linux/copyright "$STAGE/usr/share/doc/lrd/copyright"
install -m 0644 crates/lrd-gui/fonts/OFL.txt "$STAGE/usr/share/doc/lrd/OFL-Vazirmatn.txt"

SIZE="$(du -sk "$STAGE/usr" | cut -f1)"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: lrd
Version: ${VERSION}
Section: net
Priority: optional
Architecture: amd64
Installed-Size: ${SIZE}
Depends: libc6, libx11-6, libxcb1, libxkbcommon0, libfontconfig1
Recommends: libxkbcommon-x11-0
Maintainer: LRD project
Homepage: https://github.com/Hesam-259/Local-Remote-Desktop
Description: LAN-only graphical remote desktop
 Local Remote Desktop is a lightweight remote desktop for local networks.
 It provides the lrd-desktop graphical application, the lrdd host agent
 and the optional lrd command-line client. No cloud, relay or account is
 used; screen capture and input stay on the local network over QUIC/TLS 1.3.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF

cat > "$STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF
chmod 0755 "$STAGE/DEBIAN/postinst" "$STAGE/DEBIAN/postrm"

DEB="$OUT/lrd_${VERSION}_amd64.deb"
dpkg-deb --build --root-owner-group "$STAGE" "$DEB"
echo "Built $DEB"
