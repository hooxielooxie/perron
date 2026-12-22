#!/usr/bin/env bash
# Prints the version in Cargo.toml. With a tag as the argument, fails unless the tag names that
# version and CHANGELOG.md has a section for it.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n '/^\[package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
if [ -z "$version" ]; then
  echo "Cargo.toml has no version" >&2
  exit 1
fi
if [ $# -gt 0 ]; then
  if [ "$1" != "v$version" ]; then
    echo "The tag is $1, but Cargo.toml says $version" >&2
    exit 1
  fi
  if ! bash packaging/notes.sh "$version" >/dev/null; then
    exit 1
  fi
fi
echo "$version"
