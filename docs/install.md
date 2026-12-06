---
title: "Install"
description: "Download QuicFiles for Mac, Windows or Linux. Free, with no account to make."
order: 1
---

# Install

QuicFiles is free, and there is no account to make.

## Mac

<div class="download"><a class="download-button os-mac" href="https://github.com/descoped/quic-files/releases/latest#macos">Download for Mac</a><br><span class="download-note">macOS 26 or later on Apple silicon</span></div>

Open the download and drag QuicFiles to Applications. It opens without a warning: Apple has checked it. Everything it
needs is inside it, so there is nothing else to install.

QuicFiles keeps itself up to date. Once a day it looks for a new version, and asks you before installing it. You can
turn this off, or check now, in Settings ▸ General.

### Allow the local network

The first time QuicFiles reaches another computer on your network, your Mac asks whether it may. Choose **Allow**:
sending directly, and sending to a device on your network, need it. Links work without it.

If you chose otherwise, or a direct transfer never reaches the other computer, open **System Settings ▸ Privacy &
Security ▸ Local Network**, turn QuicFiles on, then quit and reopen QuicFiles.

## Windows

<div class="download"><a class="download-button os-windows" href="https://github.com/descoped/quic-files/releases/latest#windows-x64">Download for Windows</a><br><span class="download-note">Intel, AMD and Arm</span></div>

Unpack the download into a folder of its own, and open **quicfiles-app**. Keep the files of the download together:
the app needs the others beside it.

- **To send links,** also install `cloudflared`, a small program
  [from Cloudflare](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/). Sending
  directly works without it.
- **To update,** download the new version and replace the old files with it. The Windows app does not yet update
  itself.

The Windows app is made with [Slint](https://slint.dev).

[![Made with Slint](images/made-with-slint.png)](https://slint.dev)

## Linux

<div class="download"><span class="download-split"><a class="download-button os-linux" href="https://github.com/descoped/quic-files/releases/latest#linux-x86_64">Download for Linux</a><details class="download-arch"><summary aria-label="Choose the processor"></summary><span class="download-arch-menu"><a href="https://github.com/descoped/quic-files/releases/latest#linux-x86_64">x86_64<span>Intel and AMD</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-arm64">arm64<span>Arm, such as a Raspberry Pi</span></a></span></details></span><br><span class="download-note">Intel and AMD; Arm in the menu</span></div>

QuicFiles for Linux is a GNOME app, packed as a Flatpak. Open the download, and GNOME Software (or your
distribution's software centre) installs it, with everything it needs, including what sending links takes. Or, in
a terminal:

```sh
flatpak install --user QuicFiles-*.flatpak
```

- **Flatpak** comes with most distributions. If yours has none, [flatpak.org](https://flatpak.org/setup/) shows how
  to add it.
- **To update,** install the new version the same way, over the old one. Your contacts and settings stay.
- **Arm:** choose arm64 in the button's menu, for a Raspberry Pi or another Arm computer.

Every version is also on [GitHub](https://github.com/descoped/quic-files/releases).
