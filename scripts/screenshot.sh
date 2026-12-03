#!/usr/bin/env bash
# Runs the client on a virtual display and saves a screenshot of the screen.
#
#   scripts/screenshot.sh out.png [seconds-to-wait] [-- app arguments]
#
# For interactive checks, keep the app running instead:
#   Xvfb :99 -screen 0 1440x900x24 &
#   DISPLAY=:99 cargo run -p misketch &
#   DISPLAY=:99 xdotool mousemove 400 300 click 1 key ctrl+k type "frame"
#   DISPLAY=:99 import -window root out.png
set -euo pipefail

output=${1:?usage: scripts/screenshot.sh out.png [seconds] [-- app arguments]}
wait_seconds=${2:-4}
shift $(( $# > 2 ? 2 : $# ))
[[ ${1:-} == "--" ]] && shift

display=:99
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/tmp/runtime-$(id -u)}
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

cargo build -p misketch
if ! xdpyinfo -display "$display" >/dev/null 2>&1; then
  Xvfb "$display" -screen 0 1440x900x24 >/dev/null 2>&1 &
  xvfb_pid=$!
  sleep 1
fi

DISPLAY=$display WAYLAND_DISPLAY= "$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')/debug/misketch" "$@" &
app_pid=$!
sleep "$wait_seconds"
DISPLAY=$display import -window root "$output"
kill "$app_pid" 2>/dev/null || true
[[ -n ${xvfb_pid:-} ]] && kill "$xvfb_pid" 2>/dev/null || true
echo "saved $output"
