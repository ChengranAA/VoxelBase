FROM rust:1.100-bookworm
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    xvfb xdotool imagemagick x11-utils libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev \
    libxcb-xfixes0-dev libxcb-render0-dev libxcb-shape0-dev libx11-xcb-dev libwayland-dev \
    libvulkan1 mesa-vulkan-drivers libfontconfig1-dev libfreetype6-dev libssl-dev pkg-config \
    clang cmake libzstd-dev fonts-noto-cjk && rm -rf /var/lib/apt/lists/*
