# Builds QuicFiles' .deb (packaging/deb/build-deb.sh) on Ubuntu 24.04, the oldest it is for: `just deb-build`.
FROM ubuntu:24.04
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
      ca-certificates curl gcc pkg-config dpkg-dev libgtk-4-dev libadwaita-1-dev desktop-file-utils \
      appstream \
    && rm -rf /var/lib/apt/lists/* \
    && curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
