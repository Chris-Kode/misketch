#!/usr/bin/env bash
# Builds misketch in release mode for one target and packages it in dist/, named as
# misketch-update and docs/RELEASING.md expect. The release workflow runs this same
# script on each platform.
#
# Usage: scripts/package.sh [target]
#   target: aarch64-apple-darwin, x86_64-apple-darwin, x86_64-unknown-linux-gnu or
#           x86_64-pc-windows-msvc. Defaults to this machine.
#
# Writes to dist/:
#   macOS    misketch-<version>-macos-<arch>.tar.gz  (misketch.app, for the updater)
#            misketch-<version>-macos-<arch>.dmg     (for first install; macOS only)
#   Linux    misketch-<version>-linux-x64.tar.gz     (binary, .desktop, icons, install.sh)
#   Windows  misketch-<version>-windows-x64.zip      (misketch.exe with icon and version)
#   SHA256SUMS for every package of this version in dist/.
#
# Optional signing on macOS (skipped when unset; the app is then signed ad hoc):
#   MACOS_SIGNING_IDENTITY   e.g. "Developer ID Application: Name (TEAMID)", in a keychain
#   MACOS_NOTARY_APPLE_ID, MACOS_NOTARY_TEAM_ID, MACOS_NOTARY_PASSWORD   notarize and staple
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

target="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
version="$(scripts/version.sh)"
numeric_version="${version%%-*}"

case "$target" in
  aarch64-apple-darwin) platform=macos-arm64 ;;
  x86_64-apple-darwin) platform=macos-x64 ;;
  x86_64-unknown-linux-gnu) platform=linux-x64 ;;
  x86_64-pc-windows-msvc) platform=windows-x64 ;;
  *)
    echo "misketch is not packaged for $target. Use aarch64-apple-darwin, x86_64-apple-darwin, x86_64-unknown-linux-gnu or x86_64-pc-windows-msvc." >&2
    exit 1
    ;;
esac

name="misketch-$version-$platform"
dist="$root/dist"
work="$root/target/package/$platform"
release_dir="$root/target/$target/release"
rm -rf "$work"
mkdir -p "$work/$name" "$dist"

step() { printf '\n== %s\n' "$*"; }

if ! rustup target list --installed | grep -qx "$target"; then
  step "Adding the $target target"
  rustup target add "$target"
fi

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

python() {
  if command -v python3 >/dev/null; then python3 "$@"; else command python "$@"; fi
}

package_linux() {
  step "Building misketch $version for $target"
  cargo build --release --locked -p misketch --target "$target"

  step "Packaging $name.tar.gz"
  local folder="$work/$name"
  install -m 755 "$release_dir/misketch" "$folder/misketch"
  install -m 644 packaging/linux/misketch.desktop "$folder/misketch.desktop"
  install -m 755 packaging/linux/install.sh "$folder/install.sh"
  for size in 16 32 48 64 128 256 512; do
    install -D -m 644 "packaging/icons/png/misketch-$size.png" "$folder/icons/hicolor/${size}x${size}/apps/misketch.png"
  done
  install -D -m 644 packaging/icons/misketch.svg "$folder/icons/hicolor/scalable/apps/misketch.svg"
  tar -C "$work" --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"
}

package_macos() {
  step "Building misketch $version for $target"
  cargo build --release --locked -p misketch --target "$target"

  step "Assembling misketch.app"
  local app="$work/$name/misketch.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$release_dir/misketch" "$app/Contents/MacOS/misketch"
  cp packaging/icons/misketch.icns "$app/Contents/Resources/misketch.icns"
  sed "s/@VERSION@/$numeric_version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
  printf 'APPL????' > "$app/Contents/PkgInfo"
  plutil -lint "$app/Contents/Info.plist"

  if [[ -n "${MACOS_SIGNING_IDENTITY:-}" ]]; then
    step "Signing misketch.app as $MACOS_SIGNING_IDENTITY"
    codesign --force --timestamp --options runtime --sign "$MACOS_SIGNING_IDENTITY" "$app"
    notarize "$app"
  else
    step "Signing misketch.app ad hoc (MACOS_SIGNING_IDENTITY is not set)"
    codesign --force --sign - "$app"
  fi
  codesign --verify --strict "$app"

  step "Packaging $name.tar.gz"
  COPYFILE_DISABLE=1 tar -C "$work" -czf "$dist/$name.tar.gz" "$name"

  step "Packaging $name.dmg"
  local volume="$work/dmg"
  mkdir -p "$volume"
  cp -R "$app" "$volume/misketch.app"
  ln -s /Applications "$volume/Applications"
  rm -f "$dist/$name.dmg"
  hdiutil create -quiet -volname misketch -srcfolder "$volume" -fs HFS+ -format UDZO "$dist/$name.dmg"
  if [[ -n "${MACOS_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --timestamp --sign "$MACOS_SIGNING_IDENTITY" "$dist/$name.dmg"
    notarize "$dist/$name.dmg"
  fi
}

# Notarizes and staples a signed app bundle or disk image, when notary credentials are set.
notarize() {
  local item="$1"
  if [[ -z "${MACOS_NOTARY_APPLE_ID:-}" || -z "${MACOS_NOTARY_TEAM_ID:-}" || -z "${MACOS_NOTARY_PASSWORD:-}" ]]; then
    echo "Not notarizing $(basename "$item"): MACOS_NOTARY_APPLE_ID, MACOS_NOTARY_TEAM_ID or MACOS_NOTARY_PASSWORD is not set."
    return
  fi
  step "Notarizing $(basename "$item")"
  local submission="$item"
  if [[ "$item" == *.app ]]; then
    submission="$work/notarize.zip"
    ditto -c -k --keepParent "$item" "$submission"
  fi
  xcrun notarytool submit "$submission" --wait \
    --apple-id "$MACOS_NOTARY_APPLE_ID" --team-id "$MACOS_NOTARY_TEAM_ID" --password "$MACOS_NOTARY_PASSWORD"
  xcrun stapler staple "$item"
}

package_windows() {
  step "Compiling the icon and version resource"
  local resource_dir="$work/resource"
  mkdir -p "$resource_dir"
  local icon
  icon="$(cygpath -m "$root/packaging/icons/misketch.ico")"
  IFS=. read -r major minor patch <<< "$numeric_version"
  sed -e "s|@ICON@|$icon|" -e "s|@VERSION_COMMAS@|$major,$minor,$patch,0|g" -e "s|@VERSION@|$version|g" \
    packaging/windows/misketch.rc > "$resource_dir/misketch.rc"
  local compiler
  compiler="$(windows_resource_compiler)"
  "$compiler" /nologo /fo "$(cygpath -w "$resource_dir/misketch.res")" "$(cygpath -w "$resource_dir/misketch.rc")"

  step "Building misketch $version for $target"
  # link.exe takes the compiled resource as one more input. Passing it to rustc for the
  # final binary only keeps build scripts and dependencies untouched.
  cargo rustc --release --locked -p misketch --bin misketch --target "$target" \
    -- -C "link-arg=$(cygpath -w "$resource_dir/misketch.res")"

  step "Packaging $name.zip"
  cp "$release_dir/misketch.exe" "$work/$name/misketch.exe"
  rm -f "$dist/$name.zip"
  (cd "$work" && python -m zipfile -c "$dist/$name.zip" "$name")
}

# Prints the path of rc.exe from the newest Windows SDK, or of llvm-rc.
windows_resource_compiler() {
  local found="" candidates
  candidates=("/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64/rc.exe)
  if [[ -e "${candidates[0]}" ]]; then
    found="$(printf '%s\n' "${candidates[@]}" | sort -V | tail -n 1)"
  fi
  if [[ -z "$found" ]]; then
    found="$(command -v rc.exe || command -v llvm-rc || true)"
  fi
  if [[ -z "$found" ]]; then
    echo "No resource compiler found. Install the Windows SDK (rc.exe) or LLVM (llvm-rc)." >&2
    exit 1
  fi
  echo "$found"
}

case "$platform" in
  macos-*) package_macos ;;
  linux-*) package_linux ;;
  windows-*) package_windows ;;
esac

step "Writing checksums"
(cd "$dist" && sha256 misketch-"$version"-* > SHA256SUMS && cat SHA256SUMS)
echo
echo "Packages for misketch $version are in $dist"
