#!/usr/bin/env bash
# Build an RPM package for Local Remote Desktop (LRD).
# UNTESTED in 0.1.0 - verify on Fedora/RHEL-family systems before release.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')"
TOP="$ROOT/packaging/out/rpm"

cd "$ROOT"
cargo build --release --workspace

rm -rf "$TOP"
mkdir -p "$TOP"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
install -m 0755 target/release/lrd  "$TOP/SOURCES/lrd"
install -m 0755 target/release/lrdd "$TOP/SOURCES/lrdd"

cat > "$TOP/SPECS/lrd.spec" <<EOF
Name:           lrd
Version:        ${VERSION}
Release:        1
Summary:        LAN-only remote desktop
License:        MIT
BuildArch:      x86_64
Requires:       glibc

%description
Local Remote Desktop discovers peers on the local network, connects directly
over QUIC with TLS 1.3 and streams the desktop with remote input control.

%install
install -d %{buildroot}%{_bindir}
install -m 0755 %{SOURCE0} %{buildroot}%{_bindir}/lrd
install -m 0755 %{SOURCE1} %{buildroot}%{_bindir}/lrdd

%files
%{_bindir}/lrd
%{_bindir}/lrdd
EOF

rpmbuild --define "_topdir $TOP" -bb "$TOP/SPECS/lrd.spec"
echo "RPM written under $TOP/RPMS"
