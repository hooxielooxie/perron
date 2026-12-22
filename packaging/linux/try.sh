#!/usr/bin/env bash
# Installs and uses each of the three Linux packages on a clean Ubuntu, and takes it off again.
# Stops at the first thing that is wrong. Pictures, answers and logs are left in OUTPUT_FOLDER.
#
#   packaging/linux/try.sh VERSION FOLDER_WITH_PACKAGES [OUTPUT_FOLDER]
#
# Needs sudo, for apt. Perron itself gets a new home folder for each package.
set -euo pipefail

version=$1
packages=$(cd "$2" && pwd)
mkdir -p "${3:-tried}"
out=$(cd "${3:-tried}" && pwd)
work=$(mktemp -d)
started=()

step() { echo "-- $*"; }
fail() { echo "::error::$*"; exit 1; }

picture() { scrot --overwrite "$out/$1.png" || echo "::warning::No picture of $1"; }

finish() {
  local code=$?
  if [ "$code" != 0 ]; then
    picture failed
    cp "$HOME/.perron/links.log" "$HOME/.perron/config.json" "$out/" 2>/dev/null || true
  fi
  kill "${started[@]}" 2>/dev/null || true
  rm -rf "$work"
}

# wait_for SECONDS COMMAND...: whether the command succeeds within that time.
wait_for() {
  local left=$1
  shift
  until "$@"; do
    left=$((left - 1))
    [ "$left" -gt 0 ] || return 1
    sleep 1
  done
}

is_open() { [ -S "$HOME/.perron/show.sock" ]; }

is_empty() { [ -z "$(find "$HOME" -name '*perron*' -print -quit)" ]; }

# use NAME PROGRAM: asks it, opens its window, hands it a link and makes it leave.
use() {
  local name=$1 program=$2 run
  export HOME="$work/home-$name"
  mkdir -p "$HOME"

  step "$name: asking for the profiles"
  "$program" profiles > "$out/$name-profiles.json" || fail "$name: perron profiles failed"
  python3 -m json.tool "$out/$name-profiles.json" /dev/null || fail "$name: perron did not answer in JSON"
  grep -q '"id":"main"' "$out/$name-profiles.json" || fail "$name: a new Perron has one profile called main"

  step "$name: installing for the person"
  "$program" setup || fail "$name: perron setup failed"
  "$HOME/.perron/bin/perron" language || fail "$name: the mod would not find Perron in ~/.perron/bin"

  step "$name: opening the window"
  "$program" > "$out/$name-says.txt" 2>&1 &
  run=$!
  started+=("$run")
  if ! wait_for 40 is_open; then
    cat "$out/$name-says.txt"
    tail -n 1 "$HOME/.perron/links.log" 2>/dev/null || true
    fail "$name: the window did not open"
  fi
  sleep 6
  picture "$name"
  kill -0 "$run" 2>/dev/null || fail "$name: Perron did not live for 6 seconds"

  step "$name: a link"
  "$program" --link 'claude://claude.ai/perron-try?word=made-up' || fail "$name: perron --link failed"
  cp "$HOME/.perron/links.log" "$out/$name-links.log" || fail "$name: there is no links.log"
  grep -qF 'claude://claude.ai/perron-try' "$out/$name-links.log" || fail "$name: the link left no line in links.log"
  if grep -qF made-up "$out/$name-links.log"; then
    fail "$name: links.log holds what follows the link's question mark"
  fi

  step "$name: quitting"
  "$program" uninstall --quiet --data || fail "$name: perron uninstall failed"
  wait "$run" || fail "$name: Perron ended with the code $?"
  wait_for 5 is_empty || fail "$name: this is left: $(find "$HOME" -name '*perron*')"
}

trap finish EXIT

step "deb: installing"
sudo apt-get update
# Before anything else, so that what the package itself asks for has to be enough.
sudo apt-get install --yes "$packages/perron_${version}_amd64.deb"
dpkg --listfiles perron > "$out/deb-files.txt"
[ "$(dpkg-query --show --showformat '${Version}' perron)" = "$version" ] || fail "deb: the installed version is another one"
# The package's own list, as a system can be set to install no documents.
dpkg-deb --contents "$packages/perron_${version}_amd64.deb" > "$out/deb-contents.txt"
for file in copyright THIRD-PARTY.txt; do
  grep -qF "usr/share/doc/perron/$file" "$out/deb-contents.txt" || fail "deb: there is no $file"
done

step "A screen, and what draws on it"
sudo apt-get install --yes --no-install-recommends desktop-file-utils libgl1-mesa-dri scrot xvfb
desktop-file-validate /usr/share/applications/perron.desktop || fail "deb: perron.desktop is not valid"
# The runner's own places and its session are not a part of the trial.
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_DATA_DIRS WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
export LIBGL_ALWAYS_SOFTWARE=1 DISPLAY=:97
Xvfb "$DISPLAY" -screen 0 1100x900x24 > "$out/xvfb.txt" 2>&1 &
started+=("$!")
wait_for 20 test -S /tmp/.X11-unix/X97 || fail "the virtual screen did not start"

use deb /usr/bin/perron
sudo apt-get purge --yes perron
while read -r file; do
  [ ! -f "$file" ] || fail "deb: $file is left"
done < "$out/deb-files.txt"
[ ! -e /usr/share/doc/perron ] || fail "deb: its folder of documents is left"

# There may be no FUSE to mount the image with, so it unpacks itself: once for a question, and then
# for good, as two that run at once would share one unpacked folder.
image="$work/perron.AppImage"
cp "$packages/Perron-$version-x86_64.AppImage" "$image"
chmod +x "$image"
HOME="$work" APPIMAGE_EXTRACT_AND_RUN=1 "$image" language || fail "AppImage: it does not start"
(cd "$work" && "$image" --appimage-extract > /dev/null) || fail "AppImage: it does not unpack"
[ -s "$work/squashfs-root/usr/share/doc/perron/THIRD-PARTY.txt" ] || fail "AppImage: there is no THIRD-PARTY.txt"
use AppImage "$work/squashfs-root/AppRun"

tar -C "$work" -xzf "$packages/perron-$version-linux-x86_64.tar.gz"
for file in LICENSE README.md THIRD-PARTY.txt; do
  [ -s "$work/perron-$version-linux-x86_64/$file" ] || fail "tar.gz: there is no $file"
done
use tar.gz "$work/perron-$version-linux-x86_64/bin/perron"
step "Perron $version is fine"
