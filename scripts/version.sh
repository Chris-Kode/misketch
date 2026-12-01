#!/usr/bin/env bash
# Prints the workspace version (the [workspace.package] version in Cargo.toml), which
# every crate and every release package carries.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml")"
if [[ -z "$version" ]]; then
  echo "No version found under [workspace.package] in $root/Cargo.toml." >&2
  exit 1
fi
echo "$version"
