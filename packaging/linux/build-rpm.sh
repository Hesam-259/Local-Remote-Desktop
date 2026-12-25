#!/usr/bin/env bash
# Build an RPM package for Local Remote Desktop (LRD).
# Requires: cargo, rpmbuild (Fedora/RHEL package `rpm-build`).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
OUT="$ROOT/packaging/out"
TOPDIR="$OUT/rpm"
if ! command -v rpmbuild >/dev/null 2>&1; then
  echo "error: rpmbuild not found; install rpm-build to build the RPM" >&2
  exit 1
fi

cd "$ROOT"
if [ "${LRD_SKIP_BUILD:-0}" != "1" ]; then
  cargo build --release --workspace
fi

rm -rf "$TOPDIR"
mkdir -p "$TOPDIR"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
# Stage the payload as a relocatable tree inside a tarball.
STAGE="$TOPDIR/stage/lrd-${VERSION}"
mkdir -p "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
         "$STAGE/usr/share/icons/hicolor" "$STAGE/usr/share/doc/lrd" \
         "$STAGE/usr/lib/systemd/user"
install -m 0755 target/release/lrd-desktop "$STAGE/usr/bin/lrd-desktop"
install -m 0755 target/release/lrd         "$STAGE/usr/bin/lrd"
install -m 0755 target/release/lrdd        "$STAGE/usr/bin/lrdd"
for s in 32 64 128 256; do
  mkdir -p "$STAGE/usr/share/icons/hicolor/${s}x${s}/apps"
  install -m 0644 "crates/lrd-gui/assets/icon-${s}.png" "$STAGE/usr/share/icons/hicolor/${s}x${s}/apps/lrd.png"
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
install -m 0644 crates/lrd-gui/fonts/OFL.txt "$STAGE/usr/share/doc/lrd/OFL-Vazirmatn.txt"
tar -C "$TOPDIR/stage" -czf "$TOPDIR/SOURCES/lrd-${VERSION}.tar.gz" "lrd-${VERSION}"

cat > "$TOPDIR/SPECS/lrd.spec" <<EOF
Name:           lrd
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        LAN-only graphical remote desktop
License:        GPL-3.0-only
URL:            https://github.com/Hesam-259/Local-Remote-Desktop
Source0:        lrd-${VERSION}.tar.gz
BuildArch:      x86_64
Requires:       libX11, libxcb, libxkbcommon, fontconfig

%description
Local Remote Desktop is a lightweight remote desktop for local networks.
It provides the lrd-desktop graphical application, the lrdd host agent and
the optional lrd command-line client. No cloud, relay or account is used.

%prep
%setup -q

%build
# Shell script and binaries are prebuilt on the build host.

%install
mkdir -p %{buildroot}
cp -a usr %{buildroot}/

%files
/usr/bin/lrd-desktop
/usr/bin/lrd
/usr/bin/lrdd
/usr/share/applications/lrd-desktop.desktop
/usr/share/icons/hicolor/*/apps/lrd.png
/usr/share/doc/lrd
/usr/lib/systemd/user/lrd-host.service

%changelog
* Wed Dec 24 2026 LRD project - ${VERSION}-1
- Graphical desktop release.
EOF

# rpmbuild's %setup expects the source tarball directly in SOURCES.
rpmbuild --define "_topdir $TOPDIR" -bb "$TOPDIR/SPECS/lrd.spec"
cp "$TOPDIR"/RPMS/x86_64/lrd-"${VERSION}"-1*.rpm "$OUT/" 2>/dev/null || true
echo "RPMs in $TOPDIR/RPMS/x86_64/"
