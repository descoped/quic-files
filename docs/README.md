---
title: "Introduction"
description: "QuicFiles shares files with no accounts and no tracking, for Mac, Windows and Linux: directly to another QuicFiles on your network, or to anyone through an encrypted link. Only the key you give the recipient opens what you send."
order: 0
---

# QuicFiles

Share files with no accounts and no tracking. You give the recipient a key, only that key opens what you send, and
nothing is kept on the way. For Mac, Windows and Linux; QuicFiles never opens a port in your router.

## Three ways to send

Drop a file or folder on the QuicFiles window, and pick the way that fits the recipient.

- **To someone nearby**, on the same network (home, office or company VPN), who has QuicFiles. You get a transfer
  key and give it to them; you both see a six-digit code and read it to each other; if it is the same, the files go
  straight from your machine to theirs, with no server in between. Pair with a contact once, and after that you send
  to them without a key or a code. [Direct transfers and contacts](direct.md)
- **To anyone, anywhere**, who has a browser. You get a link and send it to them. The key is the part after the `#`,
  which browsers never send on, so the file travels encrypted: Cloudflare carries it and sees nothing inside. You
  choose how long the link works and who may open it. [The sealed link](sealed-link.md)
- **To a device** on your network that has only a terminal, such as a router, a NAS or a server. You get a curl
  command, paste it into the device, and it fetches the file after checking that it is talking to your machine.
  [curl on your network](network-link.md)

The recipient of a link needs nothing but a current browser: nothing to install, no account, and your IP address
never reaches them.

| | Sealed link | Directly |
|---|---|---|
| The recipient needs | a browser, anywhere | QuicFiles (Mac, Windows or Linux), on the same network |
| Goes through | Cloudflare, which carries encrypted pieces it cannot open | nobody: the two machines connect directly |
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
