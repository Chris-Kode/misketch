#!/usr/bin/env bash
# Installs the system packages needed to build and run misketch on Debian or
# Ubuntu, plus what a machine without a display needs to run it (a virtual X
# server and a software Vulkan driver). Safe to run more than once.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq \
  build-essential clang cmake pkg-config \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libfontconfig-dev libfreetype-dev libssl-dev libasound2-dev libzstd-dev \
  libvulkan-dev mesa-vulkan-drivers \
  xvfb xdotool imagemagick
