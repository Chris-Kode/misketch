#!/usr/bin/env bash
# Regenerates packaging/icons/misketch.icns from packaging/icons/misketch.svg. The .icns
# is committed so release builds need no image tools. Needs rsvg-convert (librsvg) and
# python3; runs on macOS or Linux.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
icons="$root/packaging/icons"
png="$(mktemp -d)"
trap 'rm -rf "$png"' EXIT

for size in 16 32 64 128 256 512 1024; do
  rsvg-convert --width "$size" --height "$size" "$icons/misketch.svg" --output "$png/misketch-$size.png"
done

python3 -I "$root/scripts/icns.py" "$png" "$icons/misketch.icns"
echo "Wrote $icons/misketch.icns"
