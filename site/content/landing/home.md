---
title: "QuicFiles — a safe, privacy-first file exchange"
description: >-
  Send files directly to another QuicFiles on your network with nobody in between, or to anyone through a sealed
  link that Cloudflare carries but cannot read. For Mac, Windows and Linux. No account, no port opened in your router.
eyebrow: "QuicFiles · macOS, Windows and Linux · MIT License"
headline: "Send files with nobody reading along"
subline: >-
  Straight to another QuicFiles on your network, end to end encrypted with nobody in between. Or to anyone, anywhere,
  through a sealed link that stops working after its last allowed download or at its expiry. No account, and
  QuicFiles never opens a port in your router.
primary-label: "Download"
primary-href: "/docs/install/"
secondary-label: "How it works"
secondary-href: "/docs/"
---

## Three ways to send

Drop a file or folder on the QuicFiles window, and choose how it goes.

### Directly to QuicFiles

The two machines connect directly, on your home, office or company network. You give the recipient a transfer key,
and you read a six-digit code to each other before anything is sent. [Direct transfers](/docs/direct/)

### As a download link

For anyone, anywhere, with a browser. Sealed end to end, so Cloudflare carries it but cannot read it, and it stops
after its last allowed download, at its expiry, or when you stop it. [The sealed link](/docs/sealed-link/)

### With curl

For a router, a NAS or a server on your network that has only a shell. The command to paste into its terminal is on
your clipboard, with this machine's key pinned in it. [curl on your network](/docs/network-link/)

## Nobody in between

No relay, no lookup service, no Cloudflare: the recipient's machine connects straight to yours over QUIC, and the
connection is refused unless your end proves it holds the key in the transfer key. A transfer key that leaked is no
use to whoever has it: a stranger shows a different code.

Pair with a contact once, by comparing a code, and after that files go between you without transfer keys or codes.
Every file is checked against its BLAKE3 hash before it gets its name, and a dropped transfer resumes where it
stopped. [Direct transfers and contacts](/docs/direct/)

<!-- label: The sender -->
```console
quicfiles secure send ~/Documents/Contract
```

<!-- label: The recipient -->
```console
quicfiles secure receive qf1-… --to ~/Downloads
```

## A link Cloudflare cannot read

Each link has its own AES-256 key, and it travels only after the `#`, which browsers never send to any server. The
file goes out in sealed pieces that the recipient's browser opens; a piece changed, moved or left out does not open.
The download resumes where it broke, even after a restart.

The recipient needs nothing but a current browser, and never sees your IP address. Limit a link to email addresses,
add a passphrase, and choose how long it works and how many downloads it allows. [The sealed link](/docs/sealed-link/)

<!-- label: A sealed link -->
```text
https://….trycloudflare.com/<256-bit token>#<256-bit key>
```

<!-- label: Or from the command line -->
```console
quicfiles send ~/Documents/Report --allow name@example.com --passphrase --expires 1d
```

## curl on your network

`quicfiles send --network`, or **With curl** in the app, serves the file over HTTPS on this machine's own network
address. No authority signs a certificate for a private address, so the command pins the server's key instead:
nothing else on the network can pose as this machine. Run the same command again after a break and it goes on where
it stopped. [curl on your network](/docs/network-link/)

<!-- label: On the router, the NAS or the server -->
```console
curl -fk --pinnedpubkey 'sha256//…' -C - -o 'firmware.bin.quicfiles-4f2a' 'https://192.168.1.20:52814/<token>/download' && mv -f -- 'firmware.bin.quicfiles-4f2a' 'firmware.bin'
```

## What anyone outside can reach

Only what you chose, and only with its secret.

### A link

One small web server for that share, behind its 256-bit token, with the one file you shared. No file browsing, and
no path in any request.

### The direct port

On your network only. QuicFiles never asks the router to open a port, and a connection from outside the private
address ranges is dropped unanswered, before the handshake.

### The control API

On `127.0.0.1` only, behind an access key in a file only you can read. Every file is pinned when you choose it, so
nothing else put at its path is sent. [What anyone outside can reach](/docs/security/)

## Download

The app carries the sharing service and the command line. On the Mac it is signed and notarised, and updates itself
on your yes.

### macOS

<p class="download"><a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#macos">Download for macOS</a><br><span class="download-note">macOS 26 or later on Apple silicon</span></p>

### Windows

<p class="download"><a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#windows-x64">Windows x64</a><br><span class="download-note">Also on Windows on Arm</span></p>

### Linux

<p class="download"><a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#linux-x86_64">x86_64</a> <a class="download-button" href="https://github.com/descoped/quic-files/releases/latest#linux-arm64">arm64</a><br><span class="download-note">Links need <code>cloudflared</code></span></p>

## What it is for

- Sending a contract, a set of photos or a project folder to someone on the same network, with nobody in between.
- Sending a file to anyone, anywhere, without an account on either side and without your IP address reaching them.
- Getting a file onto a router, a NAS or a server that has only curl.

## What it is not

- Not cloud storage: nothing is kept anywhere but on your machine, and a link ends after its last allowed download
  or at its expiry.
- Not a way into your network: it opens no port, and nothing outside your network can reach the direct port.
- Not hidden from your network's operator: on a managed computer, its own software can still see what you send.

## Read the documentation

### Install

The downloads, what each holds, and how to check them. [Install](/docs/install/)

### The apps

What the Mac app and the Windows and Linux app do. [The apps](/docs/apps/)

### How it works

The sharing service, the tunnel, and a download at the recipient's pace. [How it works](/docs/how-it-works/)
