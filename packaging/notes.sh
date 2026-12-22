#!/usr/bin/env bash
# Prints the section of CHANGELOG.md for one version, without its heading.
set -euo pipefail
cd "$(dirname "$0")/.."

notes=$(awk -v heading="## [$1]" '
  index($0, heading) == 1 { inside = 1; next }
  /^## \[/ || /^\[[^]]*\]: / { inside = 0 }
  inside
' CHANGELOG.md)
if [ -z "${notes//[[:space:]]/}" ]; then
  echo "CHANGELOG.md has nothing about $1" >&2
  exit 1
fi
echo "$notes"
