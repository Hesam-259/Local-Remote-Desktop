#!/usr/bin/env bash
# Build a Debian package for Local Remote Desktop (LRD).
# UNTESTED in 0.1.0 - verify on Ubuntu 24.04 and Linux Mint before release.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
OUT="$ROOT/packaging/out"
STAGE="$OUT/deb/lrd_${VERSION}_amd64"

cd "$ROOT"
cargo build --release --workspace

rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/doc/lrd" \
         "$STAGE/usr/share/applications" "$STAGE/usr/lib/systemd/user"

install -m 0755 target/release/lrd  "$STAGE/usr/bin/lrd"
install -m 0755 target/release/lrdd "$STAGE/usr/bin/lrdd"
install -m 0644 README.md USER_GUIDE.md INSTALLATION.md "$STAGE/usr/share/doc/lrd/"

cat > "$STAGE/usr/share/applications/lrd-agent.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Local Remote Desktop Agent
Comment=Share this desktop on the local network
Exec=lrdd
Terminal=true
Categories=Network;RemoteAccess;
EOF

cat > "$STAGE/DEBIAN/control" <<EOF
Package: lrd
Version: ${VERSION}
Section: net
Priority: optional
Architecture: amd64
Depends: libc6
Maintainer: LRD project
Description: LAN-only remote desktop (LRD)
 Local Remote Desktop discovers peers on the local network, connects directly
 over QUIC with TLS 1.3 and streams the desktop as MJPEG video with remote
 mouse and keyboard control. No cloud service is used at runtime.
EOF

dpkg-deb --build --root-owner-group "$STAGE" "$OUT/lrd_${VERSION}_amd64.deb"
echo "Built $OUT/lrd_${VERSION}_amd64.deb"
