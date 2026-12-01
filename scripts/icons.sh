#!/usr/bin/env bash
# Regenerates the platform icons in packaging/icons/ from packaging/icons/misketch.svg:
# PNGs for Linux, misketch.icns for macOS, misketch.ico for Windows. The outputs are
# committed so release builds need no image tools. Needs rsvg-convert (librsvg2-bin)
# and python3.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
icons="$root/packaging/icons"
png="$icons/png"
mkdir -p "$png"

for size in 16 32 48 64 128 256 512 1024; do
  rsvg-convert --width "$size" --height "$size" "$icons/misketch.svg" --output "$png/misketch-$size.png"
done

python3 -I "$root/scripts/icon-containers.py" "$png" "$icons/misketch.icns" "$icons/misketch.ico"
echo "Wrote $png, $icons/misketch.icns and $icons/misketch.ico"
