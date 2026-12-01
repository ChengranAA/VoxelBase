#!/bin/sh
# Ubuntu packages for CI (the same set as tools/ui-lint/Dockerfile).
#   tools/ci/apt.sh         build GPUI, run the GPU tests on lavapipe
#   tools/ci/apt.sh --gui   and drive the real window under Xvfb
set -eu
pkgs="libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libxcb-xfixes0-dev
libxcb-render0-dev libxcb-shape0-dev libx11-xcb-dev libwayland-dev libvulkan1
mesa-vulkan-drivers libfontconfig1-dev libfreetype6-dev libssl-dev pkg-config
clang cmake libzstd-dev"
if [ "${1:-}" = "--gui" ]; then
    pkgs="$pkgs xvfb xdotool imagemagick x11-utils fonts-noto-cjk"
fi
apt-get update -q
# shellcheck disable=SC2086
DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends $pkgs
