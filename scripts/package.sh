#!/usr/bin/env bash
# Builds misketch in release mode for macOS on Apple silicon and packages it in dist/,
# named as misketch-update and docs/RELEASING.md expect. The release workflow runs
# this same script. Run it on a Mac (it needs codesign, hdiutil and plutil).
#
# Usage: scripts/package.sh
#
# Writes to dist/:
#   misketch-<version>-macos-arm64.tar.gz  misketch.app, for the updater
#   misketch-<version>-macos-arm64.dmg     misketch.app and an Applications link, for first install
#   SHA256SUMS                             checksums of both
#
# Optional signing (skipped when unset; the app is then signed ad hoc):
#   MACOS_SIGNING_IDENTITY   e.g. "Developer ID Application: Name (TEAMID)", in a keychain
#   MACOS_NOTARY_APPLE_ID, MACOS_NOTARY_TEAM_ID, MACOS_NOTARY_PASSWORD   notarize and staple
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

target=aarch64-apple-darwin
platform=macos-arm64
version="$(scripts/version.sh)"
numeric_version="${version%%-*}"

if [[ "$(uname -s)" != Darwin ]]; then
  echo "misketch is packaged on macOS only (it needs codesign, hdiutil and plutil). On this machine, check the build with cargo check." >&2
  exit 1
fi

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

package_macos

step "Writing checksums"
(cd "$dist" && shasum -a 256 misketch-"$version"-* > SHA256SUMS && cat SHA256SUMS)
echo
echo "Packages for misketch $version are in $dist"
