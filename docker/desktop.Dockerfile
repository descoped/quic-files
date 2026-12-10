# Builds QuicFiles for Linux (x86_64) and Windows (x86_64, with mingw-w64): `just desktop-build`.
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      cmake g++-mingw-w64-x86-64 gcc-mingw-w64-x86-64 libdbus-1-dev libfontconfig1-dev libfreetype-dev \
      libgl1-mesa-dev libwayland-dev libx11-dev libx11-xcb-dev libxcursor-dev libxi-dev libxkbcommon-dev \
      libxkbcommon-x11-dev libxrandr-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu
