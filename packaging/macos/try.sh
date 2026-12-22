#!/usr/bin/env bash
# Installs a built Perron on a clean Mac, uses it and takes its data off again. Stops at the first
# thing that is wrong. Pictures, answers and logs are left in the folder OUTPUT_FOLDER.
#
#   packaging/macos/try.sh VERSION FOLDER_WITH_PACKAGES [OUTPUT_FOLDER]
#
# Only for a machine that is thrown away afterwards: it ends with `uninstall --data`, which deletes
# the profiles and sign-ins of whoever runs it. It refuses to start where Perron is already in use.
set -euo pipefail

version=$1
packages=$(cd "$2" && pwd)
mkdir -p "${3:-tried}"
out=$(cd "${3:-tried}" && pwd)
image="$packages/Perron-$version-macos-universal.dmg"
app=/Applications/Perron.app
exe="$app/Contents/MacOS/perron"
data="$HOME/.perron"
journal="$data/links.log"
volume=$(mktemp -d)

step() { echo "-- $*"; }
fail() { echo "::error::$*"; exit 1; }

picture() { screencapture -x "$out/$1.png" || echo "::warning::No picture of $1"; }

finish() {
  local code=$?
  if [ "$code" != 0 ]; then
    picture failed
    cp "$journal" "$data/config.json" "$HOME"/Library/Logs/DiagnosticReports/perron* "$out/" 2>/dev/null || true
  fi
  hdiutil detach "$volume" -quiet 2>/dev/null || true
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

# ask NAME ARGUMENT...: keeps Perron's answer in NAME.json, which has to be JSON.
ask() {
  local file="$out/$1.json"
  shift
  "$exe" "$@" > "$file" || fail "perron $* failed: $(cat "$file")"
  python3 -m json.tool "$file" /dev/null || fail "perron $* did not answer in JSON"
}

about() { plutil -extract "$1" raw -o - "$app/Contents/Info.plist"; }

# The socket appears together with the window; the process alone may still be about to give up.
is_open() { [ -S "$data/show.sock" ] && pgrep -x perron >/dev/null; }

has_link() { grep -qF 'claude://claude.ai/perron-try' "$journal" 2>/dev/null; }

[ ! -e "$data" ] && [ ! -e "$app" ] || fail "Perron is here already: this is somebody's computer, not a clean machine"
trap finish EXIT

step "Copying the app from the disk image"
hdiutil attach "$image" -nobrowse -readonly -mountpoint "$volume"
[ "$(readlink "$volume/Applications")" = /Applications ] || fail "the image has no link to Applications"
ditto "$volume/Perron.app" "$app"

step "The app's parts"
codesign --verify --strict --deep "$app" || fail "the signature is not valid"
[ "$(about CFBundleIdentifier)" = app.perron.Perron ] || fail "the app's identifier is $(about CFBundleIdentifier)"
[ "$(about CFBundleShortVersionString)" = "$version" ] || fail "the app says it is $(about CFBundleShortVersionString)"
[ "$(about CFBundleURLTypes.0.CFBundleURLSchemes.0)" = claude ] || fail "the app does not ask for claude:// links"
for name in LICENSE THIRD-PARTY.txt perron.icns; do
  [ -s "$app/Contents/Resources/$name" ] || fail "the app has no $name"
done
for processor in arm64 x86_64; do
  lipo "$exe" -verify_arch "$processor" || fail "the program is not built for $processor"
  oldest=$(vtool -arch "$processor" -show-build "$exe" | awk '$1 == "minos" { print $2 }')
  [ "$oldest" = "$(about LSMinimumSystemVersion)" ] || fail "for $processor the program needs macOS $oldest"
  # An Apple processor runs the other kind only with Rosetta.
  if arch "-$processor" /usr/bin/true 2>/dev/null; then
    arch "-$processor" "$exe" language || fail "the program does not run on $processor"
  fi
done

step "Asking for the profiles"
ask profiles profiles
grep -q '"id":"main"' "$out/profiles.json" || fail "a new Perron has one profile called main"

step "Installing"
ask setup setup
[ "$("$data/bin/perron" language)" = "$("$exe" language)" ] || fail "the mod would not find Perron in $data/bin"

step "Opening the app"
open "$app"
if ! wait_for 40 is_open; then
  tail -n 1 "$journal" 2>/dev/null || true
  fail "the app did not open"
fi
sleep 6
picture perron
is_open || fail "the app did not live for 6 seconds"

step "A link"
# The system needs a moment to learn about a new app.
wait_for 20 open 'claude://claude.ai/perron-try?word=made-up' || fail "the system does not know who opens claude:// links"
wait_for 30 has_link || fail "the link left no line in links.log"
cp "$journal" "$out/links.log"
if grep -qF made-up "$journal"; then
  fail "links.log holds what follows the link's question mark"
fi

step "Quitting"
ask uninstall uninstall --quiet --data
if pgrep -x perron >/dev/null; then
  fail "Perron still runs"
fi
[ ! -e "$data" ] || fail "$data is still there: $(ls -A "$data")"
rm -rf "$app"
step "Perron $version is fine"
