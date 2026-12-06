# Builds QuicFiles' Flatpak (packaging/flatpak) with flatpak-builder, against GNOME's runtime from Flathub.
# flatpak-builder sandboxes each build step, so the container runs with --privileged (just flatpak-build).
FROM fedora:latest
RUN dnf install -y -q flatpak flatpak-builder appstream desktop-file-utils git && dnf clean all \
 && flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
