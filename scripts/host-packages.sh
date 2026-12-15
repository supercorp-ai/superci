#!/bin/sh
# superci-host as Linux packages: a .deb and an .rpm with the program in /usr/bin. `superci-host serve --plane=…` joins
# the computer, and `superci-host service create` makes its systemd unit (the user's own, running a copy of the program
# in ~/.superci/bin, which moves to its control plane's version as any computer does).
#
#   ./scripts/host-packages.sh PROGRAM VERSION DEB_ARCH RPM_ARCH OUT_DIR
#   ./scripts/host-packages.sh host/superci-host-linux-x64 0.22.0 amd64 x86_64 host
set -eu
program=$1 deb=$3 rpm=$4 out=$5
# (A version's pre-release part sorts before its release with ~ in both.)
version=$(echo "$2" | tr - '~')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
summary="SuperCI's runner for your own computer"
about="Runs jobs of your SuperCI control plane, each in a clean VM (KVM)."

mkdir -p "$work/deb/DEBIAN" "$work/deb/usr/bin"
install -m 755 "$program" "$work/deb/usr/bin/superci-host"
cat > "$work/deb/DEBIAN/control" <<EOF
Package: superci-host
Version: $version
Architecture: $deb
Maintainer: Supercorp (https://github.com/supercorp-ai/superci)
Homepage: https://superci.dev
Section: devel
Priority: optional
Description: $summary
 $about
EOF
dpkg-deb --build --root-owner-group "$work/deb" "$out/superci-host_${version}_$deb.deb"

mkdir -p "$work/rpm/SOURCES"
cp "$program" "$work/rpm/SOURCES/superci-host"
cat > "$work/rpm/superci-host.spec" <<EOF
Name: superci-host
Version: $version
Release: 1
Summary: $summary
License: MIT
URL: https://superci.dev
%global debug_package %{nil}
%global __strip /bin/true
%description
$about
%install
install -D -m 755 %{_sourcedir}/superci-host %{buildroot}/usr/bin/superci-host
%files
/usr/bin/superci-host
EOF
rpmbuild -bb --quiet --target "$rpm" --define "_topdir $work/rpm" "$work/rpm/superci-host.spec"
cp "$work"/rpm/RPMS/*/superci-host-*.rpm "$out/"
ls -l "$out"/superci-host*.deb "$out"/superci-host*.rpm
