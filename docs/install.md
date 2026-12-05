---
title: "Install"
description: "Download QuicFiles for macOS (a signed and notarised disk image that updates itself), Windows x64, or Linux x86_64 and arm64."
order: 1
---

# Install

Every release is on [GitHub](https://github.com/descoped/quic-files/releases), with the SHA-256 sum of each download.

## macOS

<p class="download"><a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#macos">Download for macOS</a><br><span class="download-note">macOS 26 or later on Apple silicon</span></p>

Open the disk image and drag QuicFiles to Applications. The app is signed with Descoped's Developer ID and notarised
by Apple, so it opens without a warning. It carries everything it needs inside it: the sharing service
(`quicfilesd`), the command line (`quicfiles`) and `cloudflared` for links. Nothing else to install.

The app updates itself: once a day it looks for a new release, and asks before installing one. Turn the check off,
or check now, in Settings ▸ General.

### Allow the local network

The first time QuicFiles reaches another machine on your network, macOS asks whether it may find and connect to
devices on your local network. Choose **Allow**: direct transfers and curl on your network need it. Links do not.

If you chose otherwise, or a direct transfer never reaches the other machine, turn it on in **System Settings ▸
Privacy & Security ▸ Local Network**, where QuicFiles has a switch of its own, and quit and reopen QuicFiles.

## Windows and Linux

<p class="download"><a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#windows-x64">Windows x64</a> <a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#linux-x86_64">Linux x86_64</a> <a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#linux-arm64">Linux arm64</a><br><span class="download-note">The Windows build also runs on Windows on Arm</span></p>

Each archive holds three programs: the app (`quicfiles-app`), the sharing service (`quicfilesd`) and the command
line (`quicfiles`). Unpack them into one folder and start the app; it starts the service from beside itself.

- **Links need `cloudflared`** on the PATH, from
  [Cloudflare](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/). Direct
  transfers and curl on your network work without it.
- No installer and no update check yet: to update, replace the three programs with those of the new release.

## Check a download

The release page lists the SHA-256 sum of every file. On macOS and Linux:

```console
shasum -a 256 QuicFiles-*.dmg
```

On Windows, in PowerShell:

```console
Get-FileHash QuicFiles-*-windows-x64.zip
```
