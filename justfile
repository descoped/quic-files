# quicfiles development recipes. Run `just` to list them.

# Where xcodebuild puts what it builds for the app (not committed).
derived := "macos-app/build/DerivedData"
xcb := "xcodebuild -project macos-app/QuicFiles.xcodeproj -scheme QuicFiles -destination 'platform=macOS,arch=arm64' -derivedDataPath " + derived + " -allowProvisioningUpdates"
app := derived + "/Build/Products/Debug/QuicFiles.app"

default:
    @just --list --unsorted

# ---------------------------------------------------------------- Rust

# Build quicfiles and quicfilesd (target/release)
build:
    cargo build --release

# Run the Rust tests
test:
    cargo test --workspace

# The Rust gate: formatting, clippy and tests
check:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

# ---------------------------------------------------------------- Windows and Linux app

# The Slint app for Windows and Linux, built in Docker, each with the service and the command line beside it:
# dist/linux and dist/windows. Links also need cloudflared on the PATH (or winget's folder on Windows).
desktop-build:
    docker build -q -t quicfiles-desktop -f docker/desktop.Dockerfile docker
    mkdir -p dist/linux dist/windows
    docker run --rm -v "$PWD":/src:ro -v "$PWD/dist":/out -v quicfiles-cargo:/usr/local/cargo/registry \
        -v quicfiles-target:/target -e CARGO_TARGET_DIR=/target -w /src quicfiles-desktop bash -ec '\
        cargo build --release --locked -p quicfiles-app -p quicfilesd -p quicfiles; \
        cargo build --release --locked --target x86_64-pc-windows-gnu -p quicfiles-app -p quicfilesd -p quicfiles; \
        cp /target/release/quicfiles-app /target/release/quicfilesd /target/release/quicfiles /out/linux/; \
        cp /target/x86_64-pc-windows-gnu/release/*.exe /out/windows/'
    ls -la dist/linux dist/windows

# Run the Slint app here, against a service of its own (it starts quicfilesd from beside itself)
desktop-run:
    cargo build -p quicfiles-app -p quicfilesd
    QUICFILES_HOME=/tmp/quicfiles-desktop ./target/debug/quicfiles-app

# ---------------------------------------------------------------- GNOME app (Linux)

# The GNOME app as a Flatpak (packaging/flatpak), built in Docker with GNOME's runtime from Flathub, then a
# bundle to install on a Linux machine: dist/QuicFiles.flatpak (`flatpak install --user dist/QuicFiles.flatpak`).
# The runtime, the SDK and the crates are kept in Docker volumes between runs.
flatpak-build:
    docker build -q -t quicfiles-flatpak -f docker/flatpak.Dockerfile docker
    mkdir -p dist
    docker run --rm --privileged -v "$PWD":/src -v quicfiles-flatpak:/var/lib/flatpak \
        -v quicfiles-flatpak-cache:/cache -w /src quicfiles-flatpak bash -ec '\
        flatpak-builder --system --install-deps-from=flathub --force-clean --disable-rofiles-fuse \
            --state-dir=/cache/state --repo=/cache/repo /cache/build packaging/flatpak/io.descoped.QuicFiles.yml; \
        flatpak build-bundle --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo /cache/repo dist/QuicFiles.flatpak io.descoped.QuicFiles; \
        appstreamcli validate --no-net packaging/linux/io.descoped.QuicFiles.metainfo.xml; \
        desktop-file-validate packaging/linux/io.descoped.QuicFiles.desktop'
    ls -la dist/QuicFiles.flatpak

# The GNOME app as a .deb for Ubuntu 24.04+ and Debian 13+, built in Docker for this machine's architecture
# (arm64 on a Mac with Apple silicon): dist/QuicFiles-<version>-<arch>.deb, with Cloudflare's cloudflared checked
# against the SHA-256 the release workflow pins too (and packaging/flatpak/io.descoped.QuicFiles.yml).
deb-build:
    docker build -q -t quicfiles-deb -f docker/deb.Dockerfile docker
    docker run --rm -v "$PWD":/src -v quicfiles-cargo:/root/.cargo/registry -v quicfiles-deb-target:/target \
        -e CARGO_TARGET_DIR=/target -w /src quicfiles-deb bash -ec '\
        case $(dpkg --print-architecture) in \
          amd64) a=amd64; sum=55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef ;; \
          arm64) a=arm64; sum=113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373 ;; esac; \
        curl -fsSL -o /tmp/cloudflared "https://github.com/cloudflare/cloudflared/releases/download/2026.12.0/cloudflared-linux-$a"; \
        echo "$sum  /tmp/cloudflared" | sha256sum -c -; \
        desktop-file-validate packaging/linux/io.descoped.QuicFiles.desktop; \
        appstreamcli validate --no-net packaging/linux/io.descoped.QuicFiles.metainfo.xml; \
        packaging/deb/build-deb.sh /tmp/cloudflared'


# The GNOME app for Linux (GTK 4 and libadwaita) with the service, built, checked and tested in Docker (Fedora).
# The window's tests draw it, so they run with a virtual display and a D-Bus session of their own (display.sh).
gnome-build:
    docker build -q -t quicfiles-gnome -f crates/quicfiles-gnome/Containerfile crates/quicfiles-gnome
    docker run --rm -v "$PWD":/src:ro -v quicfiles-cargo:/root/.cargo/registry -v quicfiles-gnome-target:/target \
        -e CARGO_TARGET_DIR=/target -w /src quicfiles-gnome bash -ec '\
        cargo build --locked -p quicfiles-gnome -p quicfilesd; \
        cargo clippy --locked -p quicfiles-gnome --all-targets -- -D warnings; \
        crates/quicfiles-gnome/display.sh cargo test --locked -p quicfiles-gnome'

# Check in Docker when the GNOME app lives and ends: started by a notification, behind a link, as a Flatpak
gnome-lifecycle: gnome-build
    docker run --rm -v "$PWD":/src:ro -v quicfiles-gnome-target:/target:ro -e CARGO_TARGET_DIR=/target -w /src \
        quicfiles-gnome crates/quicfiles-gnome/lifecycle.sh

# Draw the GNOME app's pages to PNGs in DIR, light and dark, wide and narrow, against real services with sample data
gnome-shots dir="/tmp/quicfiles-gnome-shots": gnome-build
    mkdir -p {{dir}}
    docker run --rm -v "$PWD":/src:ro -v quicfiles-gnome-target:/target:ro -v {{dir}}:/shots -e CARGO_TARGET_DIR=/target \
        -w /src quicfiles-gnome crates/quicfiles-gnome/shots.sh /shots
    @echo "Pictures in {{dir}}"

# ---------------------------------------------------------------- macOS app

# Generate macos-app/QuicFiles.xcodeproj from project.yml
app-gen:
    cd macos-app && xcodegen generate

# Build the app (debug), with quicfilesd inside it
app-build: app-gen
    {{xcb}} build

# The app's tests, including one against the real daemon in a throwaway folder
app-test: app-gen
    rm -rf /tmp/quicfiles-live-test
    TEST_RUNNER_QUICFILES_HOME=/tmp/quicfiles-live-test {{xcb}} test

# Draw the windows to PNGs in DIR from sample data, in English (the site's pictures, site/README.md)
app-snapshots dir="/tmp/quicfiles-snapshots": app-gen
    mkdir -p {{dir}}
    TEST_RUNNER_SNAPSHOT_DIR={{dir}} {{xcb}} test -only-testing:QuicFilesTests/RenderTests -testLanguage en -testRegion US
    @echo "Snapshots in {{dir}}"

# Build and open the app
app-run: app-build
    open "{{app}}"

# A release build signed with Developer ID, in a disk image, without sending it to Apple (to check a release before making it)
app-package: app-gen
    sh macos-app/scripts/release.sh --skip-notary

# The release: the last version check, sign with Developer ID, have Apple notarise it, and leave macos-app/build/release/QuicFiles-<version>.dmg and the signed appcast.xml
app-release: app-gen
    sh macos-app/scripts/release.sh

# The last version check alone: is the version ready to be released? Builds nothing
app-release-check:
    sh macos-app/scripts/release.sh --check

# Publish what app-release made: tag v<version>, push the tag, and make the GitHub release with the disk image and the feed (installed copies then offer it)
app-publish:
    sh macos-app/scripts/publish.sh

# Release on GitHub's machines: the last version check, then tag v<version> here and push it (the workflow makes a draft release)
release-tag:
    sh macos-app/scripts/release.sh --check
    v=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1) && git tag "v$v" && git push origin "v$v"

# Build the release and put it in /Applications, replacing the one there (signed, not notarised)
app-install:
    sh macos-app/scripts/release.sh --skip-notary
    osascript -e 'quit app id "io.descoped.quicfiles.app"' || true
    rm -rf "/Applications/QuicFiles.app"
    ditto "macos-app/build/release/QuicFiles.app" "/Applications/QuicFiles.app"
    open "/Applications/QuicFiles.app"
