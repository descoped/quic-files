---
title: "Introduction"
description: "QuicFiles is a safe, privacy-first file exchange for Mac, Windows and Linux: directly to another QuicFiles on your network with nobody in between, or to anyone through a sealed link that Cloudflare carries but cannot read."
order: 0
---

# QuicFiles

A safe, privacy-first file exchange for Mac, Windows and Linux.

Send a file or folder straight to another QuicFiles on the same network (home, office or company VPN), end to end
encrypted with nobody in between. Or send it to anyone, anywhere, through a sealed download link that Cloudflare
carries but cannot read, and that stops working after the download, after a set time, or when you stop it.
QuicFiles never opens a port in your router.

## Three ways to send

Drop a file or folder on the QuicFiles window and choose how it goes:

- **Directly to QuicFiles.** Private: the two machines connect directly, end to end encrypted, on this network. You
  get a transfer key to give the recipient, and you both read a six-digit code to each other before anything is
  sent. Or pair with a contact once, and send to them without transfer keys or codes.
  [Direct transfers and contacts](direct.md)
- **As a download link.** For anyone, anywhere, with a browser: the link goes through Cloudflare, sealed end to end so
  that Cloudflare cannot read the file. Choose how long the link works and who may open it.
  [The sealed link](sealed-link.md)
- **With curl.** For a device on this network that has only a shell and curl, such as a router, a NAS or a server:
  the command to paste into its terminal is on your clipboard. [curl on your network](network-link.md)

The recipient of a link opens it in any current browser and downloads. Nothing to install on their side, no account,
no port opened on your router, and your IP address never reaches them.

| | Sealed link | Directly |
|---|---|---|
| The recipient needs | a browser, anywhere | QuicFiles (Mac, Windows or Linux), on the same network |
| Goes through | Cloudflare, which carries sealed pieces it cannot open | nobody: the two machines connect directly |
| Encryption | end to end (AES-256-GCM, the key only in the link), inside HTTPS | end to end (QUIC with TLS 1.3), keys only on the two machines |
| Who learns your IP address | Cloudflare, not the recipient | the recipient (a local address), and nobody else |
| Who gets in | whoever has the whole link (and the passphrase or email) | a contact; or whoever has the transfer key **and** reads you the right code |

## Get it

QuicFiles is an app for macOS, and an app for Windows and Linux, each with the sharing service and the command line
inside. [Install](install.md) has the downloads.

From the command line, one line shares a folder with one person, behind a passphrase, for a day:

```console
quicfiles send ~/Documents/Report --allow name@example.com --passphrase --qr --expires 1d
```

## Read on

- [The apps](apps.md): what the Mac app and the Windows and Linux app do.
- [What anyone outside can reach](security.md): only what you chose, and only with its secret.
- [How it works](how-it-works.md): the service, the tunnel, and why a download goes at the recipient's pace.
- [The command line](command-line.md) and [the control API](control-api.md).
