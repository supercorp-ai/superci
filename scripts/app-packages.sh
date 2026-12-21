#!/bin/sh
# SuperCI for Linux as packages: a .deb and an .rpm (`superci-app`) with the app in /usr/bin, superci-host beside it in
# /usr/lib/superci (the app runs a copy of it in ~/.superci/bin, which moves to its control plane's version), its
# desktop entry (superci:// links open it), icons and AppStream metadata.
#
#   ./scripts/app-packages.sh APP HOST VERSION DEB_ARCH RPM_ARCH OUT_DIR
#   ./scripts/app-packages.sh apps/linux/target/release/superci-app host/superci-host-linux-x64 0.27.0 amd64 x86_64 host
set -eu
app=$1 host=$2 deb=$4 rpm=$5 out=$6
# (A version's pre-release part sorts before its release with ~ in both.)
version=$(echo "$3" | tr - '~')
data=$(dirname "$0")/../apps/linux/data
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
summary="SuperCI for Linux: run your CI's jobs on this computer"
about="Pairs this computer with your SuperCI CI and runs its jobs, each in a clean VM (KVM), while the app is open."

# The files, laid out once for both.
root=$work/root
install -D -m 755 "$app" "$root/usr/bin/superci-app"
install -D -m 755 "$host" "$root/usr/lib/superci/superci-host"
install -D -m 644 "$data/dev.superci.SuperCI.desktop" "$root/usr/share/applications/dev.superci.SuperCI.desktop"
install -D -m 644 "$data/dev.superci.SuperCI.metainfo.xml" "$root/usr/share/metainfo/dev.superci.SuperCI.metainfo.xml"
install -D -m 644 "$data/icons/dev.superci.SuperCI.svg" "$root/usr/share/icons/hicolor/scalable/apps/dev.superci.SuperCI.svg"
# (Inter, the dashboard's type, which the app adds to its own fonts.)
install -D -m 644 "$data/../../fonts/InterVariable.ttf" "$root/usr/share/superci/fonts/InterVariable.ttf"
install -D -m 644 "$data/../../fonts/Inter-LICENSE.txt" "$root/usr/share/superci/fonts/Inter-LICENSE.txt"
for i in "$data"/icons/*-symbolic.svg; do install -D -m 644 "$i" "$root/usr/share/icons/hicolor/symbolic/apps/$(basename "$i")"; done

mkdir -p "$work/deb/DEBIAN"
cp -R "$root/." "$work/deb/"
cat > "$work/deb/DEBIAN/control" <<EOF
Package: superci-app
Version: $version
Architecture: $deb
Maintainer: Supercorp (https://github.com/supercorp-ai/superci)
Homepage: https://superci.dev
Section: devel
Priority: optional
Depends: libgtk-4-1 (>= 4.12), libadwaita-1-0 (>= 1.5), libdbus-1-3
Description: $summary
 $about
EOF
dpkg-deb --build --root-owner-group "$work/deb" "$out/superci-app_${version}_$deb.deb"

mkdir -p "$work/rpm/SOURCES"
cp -R "$root" "$work/rpm/SOURCES/root"
cat > "$work/rpm/superci-app.spec" <<EOF
Name: superci-app
Version: $version
Release: 1
Summary: $summary
License: MIT
URL: https://superci.dev
Requires: gtk4 >= 4.12, libadwaita >= 1.5, dbus-libs
%global debug_package %{nil}
%global __strip /bin/true
%global __requires_exclude ^lib.*$
%description
$about
%install
cp -R %{_sourcedir}/root/. %{buildroot}/
%files
/usr/bin/superci-app
/usr/lib/superci/superci-host
/usr/share/applications/dev.superci.SuperCI.desktop
/usr/share/metainfo/dev.superci.SuperCI.metainfo.xml
/usr/share/icons/hicolor/scalable/apps/dev.superci.SuperCI.svg
/usr/share/icons/hicolor/symbolic/apps/*.svg
/usr/share/superci/fonts/InterVariable.ttf
/usr/share/superci/fonts/Inter-LICENSE.txt
EOF
rpmbuild -bb --quiet --target "$rpm" --define "_topdir $work/rpm" "$work/rpm/superci-app.spec"
cp "$work"/rpm/RPMS/*/superci-app-*.rpm "$out/"
ls -l "$out"/superci-app*.deb "$out"/superci-app*.rpm
