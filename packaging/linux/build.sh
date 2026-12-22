#!/usr/bin/env bash
# Packs a built x86-64 program as a .deb, an AppImage and a .tar.gz.
#
#   packaging/linux/build.sh VERSION PROGRAM OUTPUT_FOLDER
#
# Needs dpkg-dev and curl. The AppImage tool and the runtime it puts in front of the image come
# from their projects' releases and are used only if their checksums match the ones below.
set -euo pipefail

TOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
TOOL_SHA=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

version=$1
program=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Lays out the files as they stand under a prefix such as /usr.
lay_out() {
  install -Dm755 "$program" "$1/bin/perron"
  install -Dm644 "$here/perron.desktop" "$1/share/applications/perron.desktop"
  install -Dm644 "$root/assets/perron.png" "$1/share/icons/hicolor/256x256/apps/perron.png"
  install -d "$1/share/metainfo"
  sed -e "s/__VERSION__/$version/" -e "s/__DATE__/$(date -u +%F)/" "$here/metainfo.xml" \
    > "$1/share/metainfo/io.github.hooxielooxie.perron.metainfo.xml"
  install -Dm644 "$root/LICENSE" "$1/share/doc/perron/copyright"
  install -Dm644 "$root/THIRD-PARTY.txt" "$1/share/doc/perron/THIRD-PARTY.txt"
}

fetch() {
  curl --fail --silent --show-error --location --retry 3 --output "$3" "$1"
  echo "$2  $3" | sha256sum --check --quiet
}

build_deb() {
  local package="$work/deb"
  lay_out "$package/usr"
  mkdir -p "$package/DEBIAN" "$work/shlibs/debian"

  # What the program links to, found by Debian's own tool, which insists on a source package.
  printf 'Source: perron\n\nPackage: perron\nArchitecture: amd64\n' > "$work/shlibs/debian/control"
  local linked
  linked=$(cd "$work/shlibs" && dpkg-shlibdeps -O "$program" | sed -n 's/^shlibs:Depends=//p')

  # What it opens only while it runs, so that no tool can see it.
  local opened="libegl1, libgl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libwayland-client0, libwayland-cursor0, libwayland-egl1"
  cat > "$package/DEBIAN/control" <<EOF
Package: perron
Version: $version
Architecture: amd64
Section: utils
Priority: optional
Maintainer: Perron contributors <hooxielooxie@users.noreply.github.com>
Homepage: https://github.com/hooxielooxie/perron
Installed-Size: $(du -sk "$package/usr" | cut -f1)
Depends: ${linked:+$linked, }$opened
Recommends: xdg-utils, xdg-desktop-portal, libnotify-bin
Description: Several Claudes, each with its own sign-in
 Perron opens several Claude Desktop windows, brings every sign-in answer to
 the window that asked for it, and lists the Claude Code sessions of all of
 them in one place.
EOF
  dpkg-deb --root-owner-group --build "$package" "$out/perron_${version}_amd64.deb"
}

build_appimage() {
  local dir="$work/Perron.AppDir"
  lay_out "$dir/usr"
  ln -s usr/bin/perron "$dir/AppRun"
  ln -s usr/share/applications/perron.desktop "$dir/perron.desktop"
  ln -s usr/share/icons/hicolor/256x256/apps/perron.png "$dir/perron.png"
  ln -s perron.png "$dir/.DirIcon"
  fetch "$TOOL_URL" "$TOOL_SHA" "$work/appimagetool"
  fetch "$RUNTIME_URL" "$RUNTIME_SHA" "$work/runtime"
  chmod +x "$work/appimagetool"
  # Build machines often have no FUSE, so the tool unpacks itself instead of mounting.
  ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$work/appimagetool" --no-appstream \
    --runtime-file "$work/runtime" "$dir" "$out/Perron-$version-x86_64.AppImage"
}

build_archive() {
  local name="perron-$version-linux-x86_64"
  lay_out "$work/$name"
  cp "$root/LICENSE" "$root/README.md" "$root/THIRD-PARTY.txt" "$work/$name/"
  tar -C "$work" --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" "$name"
}

build_deb
build_appimage
build_archive
