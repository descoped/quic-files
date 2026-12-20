---
title: "Development"
description: "Build QuicFiles from source: the Rust workspace, the macOS app generated with XcodeGen, the Windows and Linux app, and how a release is made on GitHub's machines."
order: 10
---

# Development

QuicFiles is open source under the Apache License 2.0, on [GitHub](https://github.com/descoped/quic-files).

## Build

It needs Rust, Xcode, XcodeGen and `cloudflared` (`brew install xcodegen cloudflared`), and Docker for the Windows
and Linux builds; `just` lists the recipes. The Xcode project is not in git: it is generated from
`macos-app/project.yml`, so run `just app-gen` before opening `macos-app/QuicFiles.xcodeproj` in Xcode (the `app-*`
recipes do it themselves).

```console
just build          # quicfiles and quicfilesd in target/release
just check          # Rust formatting, clippy and tests
just app-run        # build the Mac app with the service inside, and open it
just app-test       # the app's tests, one of them against the real service in a throwaway folder
just app-snapshots  # draw the app's windows to PNGs, to check the layout
just app-install    # build the release and put it in /Applications
just desktop-build  # the Slint app for Windows and Linux, with the service and command line, in dist/ (Docker)
just desktop-run    # the Slint app, run here against a service of its own
just gnome-build    # the GNOME app for Linux with the service, built, checked and tested (Docker, Fedora)
```

`just desktop-build` cross-compiles the Windows build with mingw-w64; the release workflow builds it on Windows
itself. The Linux app in the releases is the GNOME app; the Slint app still builds for Linux too.

The app's Xcode project is generated from `macos-app/project.yml`; change that file, not the project. The icon is
drawn by `macos-app/scripts/make-icon.swift`.

## The repository

| Folder | What |
|---|---|
| `crates/quicfiles-core` | the engine: shares, the sealed link, the download page, the tunnel, the API's types |
| `crates/quicfiles-secure` | the direct transfer over iroh: the node, the transfer key, the code, pairing, contacts |
| `crates/quicfilesd` | the sharing service and its control API |
| `crates/quicfiles` | the command line |
| `crates/quicfiles-client` | the client of the control API |
| `crates/quicfiles-app` | the Windows app (Slint) |
| `crates/quicfiles-gnome` | the Linux app (GTK 4 and libadwaita) |
| `crates/quicfiles-update` | the signature of a Windows update: the release workflow makes it, the app checks it |
| `macos-app` | the macOS app (SwiftUI) |
| `docs` | these pages |
| `site` | the site that shows them |

## Releases

A release is built on GitHub's machines by
[`.github/workflows/release.yml`](../../.github/workflows/release.yml), from a pushed tag `v<version>`:

- **The Mac app** as a disk image signed with Descoped's Developer ID and notarised by Apple, and the signed update
  feed (`appcast.xml`) that installed copies read with [Sparkle](https://sparkle-project.org).
- **Windows** x64 (built with MSVC, the C runtime linked in; it also runs on Windows on Arm) as an installer and a
  portable zip, with the app, the service, the command line and `cloudflared`, and the update package and feed that
  installed copies read with [Velopack](https://velopack.io). The package is signed with the key that signs the
  Mac's updates, and an installed copy refuses one whose signature does not check out.
- **Linux** as a `.deb` and a Flatpak, each for x64 and Arm, with the GNOME app, the service, the command line and
  `cloudflared`. Linux copies do not update themselves.

The workflow makes a draft release with every file and its SHA-256 sum; installed copies are offered a new version
only once the draft is published.
