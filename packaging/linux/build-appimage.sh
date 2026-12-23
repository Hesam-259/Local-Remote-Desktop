#!/usr/bin/env bash
# Build an AppImage for Local Remote Desktop (LRD).
# UNTESTED in 0.1.0. Downloads linuxdeploy at build time (requires internet);
# the application itself never uses the internet.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
OUT="$ROOT/packaging/out"
APPDIR="$OUT/LRD.AppDir"

cd "$ROOT"
cargo build --release --workspace

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications"
install -m 0755 target/release/lrd  "$APPDIR/usr/bin/lrd"
install -m 0755 target/release/lrdd "$APPDIR/usr/bin/lrdd"

cat > "$APPDIR/lrd-agent.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Local Remote Desktop Agent
Exec=lrdd
Terminal=true
Categories=Network;RemoteAccess;
EOF
cp "$APPDIR/lrd-agent.desktop" "$APPDIR/usr/share/applications/"

# Minimal launcher (the real binaries are CLI programs).
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec env PATH="$HERE/usr/bin:$PATH" lrdd "$@"
EOF
chmod +x "$APPDIR/AppRun"

# AppRun needs a top-level icon for some desktops; create a placeholder only if
# an icon is supplied in packaging/lrd.png.
if [ -f "$ROOT/packaging/lrd.png" ]; then
  cp "$ROOT/packaging/lrd.png" "$APPDIR/lrd.png"
fi

if [ ! -x "$OUT/linuxdeploy-x86_64.AppImage" ]; then
  curl -L -o "$OUT/linuxdeploy-x86_64.AppImage" \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
  chmod +x "$OUT/linuxdeploy-x86_64.AppImage"
fi

cd "$OUT"
OUTPUT="LRD-${VERSION}-x86_64.AppImage" ./linuxdeploy-x86_64.AppImage --appdir "$APPDIR" --output appimage
echo "Built $OUT/LRD-${VERSION}-x86_64.AppImage"
