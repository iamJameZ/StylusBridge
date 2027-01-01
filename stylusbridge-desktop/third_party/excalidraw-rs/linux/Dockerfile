# Builds and tests the app for Linux, also from Windows. On an old enough Ubuntu that
# what it builds starts on most of today's distributions.
#   docker build -t excalidraw-rs-linux linux
#   docker run --rm -v .:/app -v excalidraw-rs-target:/target excalidraw-rs-linux cargo test
# linux/build.ps1 makes the AppImage with it.
FROM ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl pkg-config \
    libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0 libxrandr2 \
    libwayland-client0 libwayland-egl1 libegl1 libgl1 libgl1-mesa-dri mesa-vulkan-drivers \
    fonts-liberation fonts-dejavu-core fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji \
    dbus gnome-keyring xdg-utils xvfb openbox xdotool imagemagick x11-utils xclip zenity \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH CARGO_TARGET_DIR=/target
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal -c clippy --default-toolchain 1.100.1
# what opens an AppImage, which is put in front of the app's files, and what lists its parts for updates
RUN apt-get update && apt-get install -y --no-install-recommends squashfs-tools desktop-file-utils zsync \
    && rm -rf /var/lib/apt/lists/* && mkdir /opt/appimage && cd /opt/appimage \
    && curl -sSfL -o runtime https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
    && echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  runtime" | sha256sum -c \
    && curl -sSfL -o LICENSE https://raw.githubusercontent.com/AppImage/type2-runtime/20251108/LICENSE
WORKDIR /app
