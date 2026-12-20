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

Open the download: it installs QuicFiles for you, without asking for an administrator, puts it in the Start menu and
opens it. Everything QuicFiles needs is inside, including what sending links takes, so there is nothing else to
install.

- **Windows may warn you** with "Windows protected your PC", because the installer is not signed with a paid
  certificate. Choose **More info**, then **Run anyway**.
- **QuicFiles keeps itself up to date.** Once a day it looks for a new version, and when one is ready it offers
  **Install and Restart**. It installs only when nothing is shared or on its way, and waits for that if something
  is. Versions after 0.3.8 take only an update signed by us. To look now, open **Settings** and choose
  **Check for Updates…**.
- **To uninstall,** open Windows' **Settings ▸ Apps ▸ Installed apps**, choose QuicFiles and **Uninstall**. Your
  contacts and settings stay, should you install it again.

The Windows app is made with [Slint](https://slint.dev).

[![Made with Slint](images/made-with-slint.png)](https://slint.dev)

## Linux

<div class="download"><span class="download-split"><a class="download-button os-linux" href="https://github.com/descoped/quic-files/releases/latest#linux-amd64">Download for Linux</a><details class="download-arch"><summary aria-label="Choose the processor or the package"></summary><span class="download-arch-menu"><a href="https://github.com/descoped/quic-files/releases/latest#linux-amd64">.deb, Intel and AMD<span>Ubuntu 24.04, Debian 13 or later</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-arm64">.deb, Arm<span>Ubuntu 24.04, Debian 13 or later</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-flatpak-x86_64">Flatpak, Intel and AMD<span>Fedora and other distributions</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-flatpak-aarch64">Flatpak, Arm<span>Fedora and other distributions</span></a></span></details></span><br><span class="download-note">Ubuntu and Debian; Arm and Flatpak in the menu</span></div>

QuicFiles for Linux is a GNOME app. Everything it needs is inside, including what sending links takes.

- **Ubuntu 24.04 or later, Debian 13 or later** (and Linux Mint, Pop!_OS, KDE neon and others built on them): take
  the **.deb**. Open it and choose **Install**, or in a terminal, in the folder you downloaded it to:

  ```console
  $ sudo apt install ./QuicFiles-*-amd64.deb
  ```

  On an Arm computer, take the Arm .deb from the button's menu (`arm64` in its name).
- **Fedora and other distributions:** take the **Flatpak** from the button's menu. Open it in GNOME Software, or:

  ```console
  $ flatpak install --user QuicFiles-*-x86_64.flatpak
  ```

  On an Arm computer the file ends in `aarch64.flatpak`. The first time, this also fetches GNOME's runtime from
  Flathub. In the Flatpak, the command line is
  `flatpak run --command=quicfiles io.descoped.QuicFiles`, and it can share files from your Downloads folder, or
  any file you choose in the app.
- **QuicFiles for Linux does not update itself yet.** For a new version, download it here and install it the same
  way. Your contacts and settings stay.
- **To uninstall:** `sudo apt remove quicfiles`, or `flatpak uninstall io.descoped.QuicFiles`.

Every version is also on [GitHub](https://github.com/descoped/quic-files/releases).
