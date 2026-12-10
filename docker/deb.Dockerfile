# Builds QuicFiles' .deb (packaging/deb/build-deb.sh) on Ubuntu 24.04, the oldest it is for: `just deb-build`.
FROM ubuntu:24.04
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
      appstream ca-certificates curl desktop-file-utils dpkg-dev gcc libadwaita-1-dev libgtk-4-dev \
      pkg-config rustup \
    && rm -rf /var/lib/apt/lists/* \
    # Ubuntu's rustup lives in /usr/bin, not ~/.cargo, so it must not try to update itself.
    && rustup toolchain install stable --profile minimal --no-self-update && rustup default stable
