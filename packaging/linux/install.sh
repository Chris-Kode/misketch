#!/usr/bin/env bash
# Installs misketch for the current user from this unpacked release:
#   <prefix>/bin/misketch
#   <prefix>/share/applications/misketch.desktop
#   <prefix>/share/icons/hicolor/<size>/apps/misketch.{png,svg}
# The prefix is ~/.local unless PREFIX is set. Installing where your account can
# write lets misketch update itself; a prefix that needs sudo works, but then
# updates must be installed the same way. Run it again to reinstall or upgrade.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"

install -d "$prefix/bin" "$prefix/share/applications"
# Copy to a temporary name and rename, so a running misketch is not overwritten in place.
install -m 755 "$here/misketch" "$prefix/bin/.misketch.new"
mv -f "$prefix/bin/.misketch.new" "$prefix/bin/misketch"

sed "s|^Exec=misketch|Exec=\"$prefix/bin/misketch\"|" "$here/misketch.desktop" > "$prefix/share/applications/misketch.desktop"
chmod 644 "$prefix/share/applications/misketch.desktop"

(cd "$here/icons" && find hicolor -type f) | while read -r icon; do
  install -D -m 644 "$here/icons/$icon" "$prefix/share/icons/$icon"
done

# Refresh the desktop's caches where these tools exist; the files work without them.
if command -v update-desktop-database >/dev/null; then
  update-desktop-database -q "$prefix/share/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null; then
  gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" || true
fi

echo "Installed misketch in $prefix/bin/misketch."
case ":$PATH:" in
  *":$prefix/bin:"*) ;;
  *) echo "$prefix/bin is not on your PATH. Add it to run misketch from a terminal." ;;
esac
