---
title: "QuicFiles — share files with no accounts and no tracking"
description: >-
  Share files with no accounts and no tracking. Every file gets its own key, nothing is stored in a cloud, and nobody
  in between can look inside. Free for Mac, Windows and Linux.
eyebrow: "Free and open source · Mac, Windows and Linux"
headline: "Share files. No accounts. No tracking."
subline: >-
  Every file you send gets its own key. Only the person you give it to can open it, and nothing is stored on the way.
primary-label: "Download"
primary-href: "#download"
secondary-label: "How it works"
secondary-href: "/docs/"
---

## In the app

![The QuicFiles window: a link to Trip photos.zip with its QR code, a download at 62%, and who may open it](/images/app-link.png)

## Download

### Mac

<div class="download"><a class="download-button os-mac" href="https://github.com/descoped/quic-files/releases/latest#macos">Download for Mac</a><br><span class="download-note">macOS 26 or later, Apple silicon</span></div>

### Windows

<div class="download"><a class="download-button os-windows" href="https://github.com/descoped/quic-files/releases/latest#windows-x64">Download for Windows</a><br><span class="download-note">Intel, AMD and Arm</span></div>

### Linux

<div class="download"><span class="download-split"><a class="download-button os-linux" href="https://github.com/descoped/quic-files/releases/latest#linux-amd64">Download for Linux</a><details class="download-arch"><summary aria-label="Choose the processor or the package"></summary><span class="download-arch-menu"><a href="https://github.com/descoped/quic-files/releases/latest#linux-amd64">.deb, Intel and AMD<span>Ubuntu 24.04, Debian 13 or later</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-arm64">.deb, Arm<span>Ubuntu 24.04, Debian 13 or later</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-flatpak-x86_64">Flatpak, Intel and AMD<span>Fedora and other distributions</span></a><a href="https://github.com/descoped/quic-files/releases/latest#linux-flatpak-aarch64">Flatpak, Arm<span>Fedora and other distributions</span></a></span></details></span><br><span class="download-note">Ubuntu and Debian; Arm and Flatpak in the menu</span></div>

## Send a file in three steps

No account, no tracking, and no logs on our side: QuicFiles has no server of its own.

### Pick

Choose a file, a few files or a whole folder.

### Share

QuicFiles makes a [sealed link](#what-is-a-sealed-link): a private link with its own key inside.

### Send

Paste the link into a message to the recipient. They open it in their browser, and the file is theirs.

## What is a sealed link?

A web link with the key to your file built into it. The file is locked before it leaves your computer, and only the
recipient's browser can unlock it.

### Locked on your computer

QuicFiles locks the file with a key made for this one link, and puts the key in the link itself.

### Carried, never opened

On the way, the file passes through Cloudflare's network, locked. The key is in the part of the link after the `#`,
which browsers never send to anyone, so nobody in between can open it.

### Opened in their browser

The recipient opens the link, and their browser unlocks the file and saves it. When the link stops, nothing is left
behind.

## Check it is really them

When someone connects, you both see the same six digits. Read them to each other: if they match, it is them, and
the files go. If not, nothing is sent.

![The code to compare, 479 723, with the buttons Codes Match, Send and Not the Same](/images/app-code.png)

## Your files stay yours

### Nothing to sign up for

No account, no email address, no password. Open QuicFiles and send.

### Nothing kept in a cloud

Nothing is uploaded or stored anywhere: files go from your computer to the recipient. When a link has done its job,
it is gone.

### Nobody looking in

Every file gets its own key, and only the person you give it to holds it. Not even the networks it crosses can see
inside.

## Always at hand

QuicFiles lives in your menu bar. Drop a file on it, copy the link, and see each download as it happens. Someone
sent you a transfer key? Copy it, and Paste Transfer Key starts receiving.

![The QuicFiles menu in the menu bar: a drop area, Paste Transfer Key, and two shared links with their progress](/images/app-menu.png)

## Near or far

### Across the room

On the same Wi-Fi or office network, files go straight from your computer to theirs. You both see a short code: if it
matches, you know it is them.

### Across the world

Send a link to anyone. They open it in their browser, with nothing to install, and you decide how long it works.

### To your own devices

A home server, a NAS or a router can fetch a file too, with one command you paste in.
