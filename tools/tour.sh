#!/usr/bin/env bash
# Takes pictures of a debug build in the made-up world of tools/look.py: the main window, the quick
# search, the settings, the reader and the limits, each in the dark and the light theme.
#
#   tools/tour.sh OUTPUT_FOLDER
#
# Fails only if Perron crashed. A picture that is missing for another reason is only a warning.
set -euo pipefail

out=$1
look="$(dirname "$0")/look.py"
has_crashed=no
mkdir -p "$out"

on_screen() {
  if [ "$(uname)" = Linux ] && [ -z "${DISPLAY:-}" ]; then
    xvfb-run --auto-servernum --server-args "-screen 0 1400x1000x24" "$@"
  else
    "$@"
  fi
}

# take NAME STEP...: one picture in each theme, after these steps.
take() {
  local name=$1 theme file code
  shift
  for theme in dark light; do
    file="$out/$name-$theme.png"
    code=0
    # A machine without a graphics card draws slowly, so there is plenty of time.
    on_screen python3 "$look" --theme "$theme" --timeout 60 loaded "wait 1500" "$@" "shot $file" || code=$?
    # 101 is a panic, and more than 128 a signal.
    if [ "$code" -gt 100 ]; then
      echo "::error::Perron crashed on the way to $name-$theme (code $code)"
      has_crashed=yes
    elif [ ! -s "$file" ]; then
      echo "::warning::No picture $name-$theme (code $code)"
    fi
  done
}

take main
take quick "key Ctrl+K" "wait 300" "type st" "wait 500"
take settings "press Settings" "wait 900"
take reader "right-press Fix the login redirect" "wait 300" "press Read here" "wait 900"
take limits "key Ctrl+K" "wait 300" "type limits" "wait 300" "key Enter" "wait 900"
[ "$has_crashed" = no ]
