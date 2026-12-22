#!/usr/bin/env bash
# Puts a built program into Perron.app and a disk image.
#
#   packaging/macos/build.sh VERSION PROGRAM OUTPUT_FOLDER
#
# The app is signed ad hoc: enough for Apple silicon to run it, not enough for Gatekeeper to
# trust a downloaded copy.
set -euo pipefail

version=$1
program=$2
out=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app="$work/image/Perron.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out"
install -m 755 "$program" "$app/Contents/MacOS/perron"
sed "s/__VERSION__/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp "$root/LICENSE" "$root/THIRD-PARTY.txt" "$app/Contents/Resources/"

icons="$work/perron.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$root/assets/perron-1024.png" --out "$icons/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$root/assets/perron-1024.png" --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil --convert icns --output "$app/Contents/Resources/perron.icns" "$icons"

codesign --force --sign - "$app"
codesign --verify --strict "$app"

ln -s /Applications "$work/image/Applications"
image="$out/Perron-$version-macos-universal.dmg"
# The system's own indexing sometimes holds the new volume for a moment.
for attempt in 1 2 3; do
  if hdiutil create -volname Perron -srcfolder "$work/image" -format UDZO -ov "$image"; then
    break
  fi
  if [ "$attempt" = 3 ]; then
    exit 1
  fi
  sleep 5
done
echo "$image"
