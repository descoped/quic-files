#!/bin/sh
# Packs QuicFiles for Ubuntu and Debian: the GNOME app, the sharing service, the command line and Cloudflare's
# cloudflared, as dist/QuicFiles-<version>-<arch>.deb (arch: amd64 or arm64, this machine's).
#
#   packaging/deb/build-deb.sh <cloudflared>
#
# Run from the repository on Ubuntu 24.04 (the oldest it is for: GTK 4.14 and libadwaita 1.5), with Rust,
# libgtk-4-dev, libadwaita-1-dev and dpkg-dev; the release workflow does, and `just deb-build` in Docker.
# <cloudflared> is Cloudflare's own binary for this architecture, already checked against its SHA-256.
#
# The programs go in /usr/lib/quicfiles, cloudflared beside the service (which looks there first), so it never
# clashes with Cloudflare's own package and its /usr/bin/cloudflared. /usr/bin has links to the app and the
# command line; each finds the service beside its real path.
set -eu
# Everyone must be able to read what is packed, whatever the umask here (dpkg-deb refuses a closed DEBIAN folder).
umask 022

cloudflared=${1:?usage: build-deb.sh <cloudflared>}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
arch=$(dpkg --print-architecture)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT

cargo build --release --locked -p quicfiles-gnome -p quicfilesd -p quicfiles
built="${CARGO_TARGET_DIR:-target}/release"

lib="$root/usr/lib/quicfiles"
install -Dm755 -t "$lib" "$built/quicfiles-gnome" "$built/quicfilesd" "$built/quicfiles"
install -Dm755 "$cloudflared" "$lib/cloudflared"
mkdir -p "$root/usr/bin"
ln -s ../lib/quicfiles/quicfiles-gnome "$root/usr/bin/quicfiles-gnome"
ln -s ../lib/quicfiles/quicfiles "$root/usr/bin/quicfiles"

share="$root/usr/share"
install -Dm644 -t "$share/applications" packaging/linux/io.descoped.QuicFiles.desktop
install -Dm644 -t "$share/metainfo" packaging/linux/io.descoped.QuicFiles.metainfo.xml
mkdir -p "$share/dbus-1/services"
sed 's|^Exec=.*|Exec=/usr/bin/quicfiles-gnome --gapplication-service|' \
  packaging/linux/io.descoped.QuicFiles.service > "$share/dbus-1/services/io.descoped.QuicFiles.service"
cp -r packaging/linux/icons "$share/"
find "$share/icons" -type d -exec chmod 755 {} + && find "$share/icons" -type f -exec chmod 644 {} +
doc="$share/doc/quicfiles"
install -Dm644 -t "$doc" NOTICE
# Debian's way to name the licences: QuicFiles' own, and cloudflared's (both Apache 2.0)
cat > "$doc/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: QuicFiles
Source: https://github.com/descoped/quic-files

Files: *
Copyright: 2026 Descoped
License: Apache-2.0

Files: usr/lib/quicfiles/cloudflared
Copyright: Cloudflare, Inc.
License: Apache-2.0
Comment: Cloudflare's own build, https://github.com/cloudflare/cloudflared

License: Apache-2.0
 On Debian systems the full text is in /usr/share/common-licenses/Apache-2.0.
EOF

# The libraries the programs link, as dpkg-shlibdeps finds them (it wants a debian/control beside it)
work=$(mktemp -d)
mkdir -p "$work/debian"
printf 'Source: quicfiles\n\nPackage: quicfiles\nArchitecture: any\n' > "$work/debian/control"
depends=$(cd "$work" && dpkg-shlibdeps -O "$lib/quicfiles-gnome" "$lib/quicfilesd" "$lib/quicfiles" \
  | sed -n 's/^shlibs:Depends=//p')
rm -rf "$work"
[ -n "$depends" ] || { echo "dpkg-shlibdeps found no libraries" >&2; exit 1; }

size=$(du -sk "$root/usr" | cut -f1)
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: quicfiles
Version: $version
Architecture: $arch
Maintainer: Descoped <https://github.com/descoped/quic-files>
Installed-Size: $size
Depends: $depends
Section: net
Priority: optional
Homepage: https://quicfiles.app
Description: Send files to people you know, privately
 QuicFiles sends files with no account and no tracking: as a sealed link anyone
 can open in a browser, straight to QuicFiles on the same network, or to a home
 server or a NAS with one curl command.
EOF

mkdir -p dist
out="dist/QuicFiles-$version-$arch.deb"
dpkg-deb --root-owner-group --build "$root" "$out" >/dev/null
dpkg-deb --info "$out" | sed -n '/Package:/,$p'
echo "$out"
