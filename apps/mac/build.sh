#!/bin/sh
# SuperCI.app: the menu bar app, with superci-host inside (signed with the virtualization entitlement it needs).
# ./build.sh HOST_PROGRAM [IDENTITY]: IDENTITY a Developer ID ("-" or none: signed ad hoc, for this Mac only).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
host=$1; id=${2:--}
version=$("$host" --version | awk '{print $2}')
swift build --package-path "$here" -c release --arch arm64
bin=$(swift build --package-path "$here" -c release --arch arm64 --show-bin-path)
app="$here/build/SuperCI.app"
rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/SuperCI" "$app/Contents/MacOS/SuperCI"
cp "$host" "$app/Contents/Resources/superci-host"
# (Inter, as the dashboard's text, with its licence.)
cp "$here/../fonts/Inter-Regular.ttf" "$here/../fonts/Inter-Medium.ttf" "$here/../fonts/Inter-SemiBold.ttf" "$here/../fonts/Inter-LICENSE.txt" "$app/Contents/Resources/"
sed "s/VERSION/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
# Its icon, drawn by the app itself (Mark.appIcon), as the icns Info.plist names.
icons=$(mktemp -d)/AppIcon.iconset
"$bin/SuperCI" --write-iconset "$icons"
iconutil -c icns -o "$app/Contents/Resources/AppIcon.icns" "$icons"
rm -rf "$(dirname "$icons")"
stamp=--timestamp; [ "$id" = - ] && stamp=--timestamp=none
codesign --force --options runtime $stamp -s "$id" --entitlements "$here/../../crates/host/virtualization.entitlements" "$app/Contents/Resources/superci-host"
codesign --force --options runtime $stamp -s "$id" "$app"
echo "$app"
