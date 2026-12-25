#!/usr/bin/env bash
# Build an AppImage for Local Remote Desktop (LRD).
# Requires: cargo, linuxdeploy on PATH or downloadable from GitHub, FUSE only
# to run the result (not to build it). Output: packaging/out/LRD-<version>-x86_64.AppImage
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
OUT="$ROOT/packaging/out"
TOOLS="$OUT/.tools"
APPDIR="$OUT/LRD.AppDir"

cd "$ROOT"
if [ "${LRD_SKIP_BUILD:-0}" != "1" ]; then
  cargo build --release --workspace
fi

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/256x256/apps" "$APPDIR/usr/share/doc/lrd"
install -m 0755 target/release/lrd-desktop "$APPDIR/usr/bin/lrd-desktop"
install -m 0755 target/release/lrd         "$APPDIR/usr/bin/lrd"
install -m 0755 target/release/lrdd        "$APPDIR/usr/bin/lrdd"
install -m 0644 crates/lrd-gui/assets/icon-256.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/lrd.png"
install -m 0644 README.md INSTALLATION.md LICENSE LICENSE-MIT THIRD_PARTY_LICENSES.md \
  "$APPDIR/usr/share/doc/lrd/"
install -m 0644 crates/lrd-gui/fonts/OFL.txt "$APPDIR/usr/share/doc/lrd/OFL-Vazirmatn.txt"
cat > "$APPDIR/usr/share/applications/lrd-desktop.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Local Remote Desktop
Name[fa]=میز راه دور محلی
Comment=LAN-only remote desktop host and controller
Exec=lrd-desktop
Icon=lrd
Terminal=false
Categories=Network;RemoteAccess;
StartupNotify=true
EOF
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:$PATH"
exec "$HERE/usr/bin/lrd-desktop" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"
# Top-level copies are needed by AppImage integration tools.
cp "$APPDIR/usr/share/applications/lrd-desktop.desktop" "$APPDIR/lrd-desktop.desktop"
cp "$APPDIR/usr/share/icons/hicolor/256x256/apps/lrd.png" "$APPDIR/lrd.png"

LINUXDEPLOY="$(command -v linuxdeploy || true)"
if [ -z "$LINUXDEPLOY" ]; then
  # Keep the tool outside packaging/out top level so it can never be picked up
  # by the package globs or uploaded as an LRD artifact.
  mkdir -p "$TOOLS"
  LINUXDEPLOY="$TOOLS/linuxdeploy-x86_64.AppImage"
  if [ ! -x "$LINUXDEPLOY" ]; then
    echo "linuxdeploy not found; downloading it into $TOOLS ..."
    curl -fL -o "$LINUXDEPLOY" \
      https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
    chmod +x "$LINUXDEPLOY"
  fi
fi
# linuxdeploy/appimagetool names the output after the desktop entry
# (Local_Remote_Desktop-x86_64.AppImage). Remove stale outputs and locate the
# real file; never report success if it was not produced.
rm -f "$ROOT"/Local_Remote_Desktop-*.AppImage "$OUT/LRD-${VERSION}-x86_64.AppImage"
"$LINUXDEPLOY" --appdir "$APPDIR" --output appimage
BUILT="$(find "$ROOT" -maxdepth 1 -type f \( -name 'Local_Remote_Desktop-*.AppImage' -o -name 'LRD-*-x86_64.AppImage' \) | head -n 1)"
if [ -z "$BUILT" ] || [ ! -f "$BUILT" ]; then
  echo "error: AppImage output was not produced" >&2
  exit 1
fi
mv -f "$BUILT" "$OUT/LRD-${VERSION}-x86_64.AppImage"
chmod +x "$OUT/LRD-${VERSION}-x86_64.AppImage"
test -s "$OUT/LRD-${VERSION}-x86_64.AppImage"
echo "Built $OUT/LRD-${VERSION}-x86_64.AppImage"
