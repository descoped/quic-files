---
title: "How it works"
description: "The parts of QuicFiles (the sharing service, the command line, the apps and the engine), how a share ends, and why a download goes at the recipient's pace."
order: 7
---

# How it works

```text
your file ─▶ quicfilesd ─▶ cloudflared ─▶ Cloudflare ─▶ recipient's browser
             127.0.0.1 only   dials out       https://….trycloudflare.com
```

## The parts

- **quicfilesd**, the sharing service, runs every share and transfer. Each link gets its own local web server, a
  Cloudflare quick tunnel (`cloudflared`) and an unguessable 256-bit token.
- **quicfiles**, the command line, asks the service to start, list and stop shares, and starts the service when it
  is not running. See [the command line](command-line.md).
- **The apps**: QuicFiles for macOS (SwiftUI), for Windows (Rust and Slint) and for Linux (Rust, GTK 4 and
  libadwaita: a GNOME app). Each carries the service and `cloudflared` with it. See [the apps](../apps.md).
- **quicfiles-core** is the engine: zipping a folder, the checksum, the download page, the tunnel, the API.
- **quicfiles-secure** is the direct transfer: the node, the transfer key, the code, pairing, contacts, the offer and
  the files over QUIC.
- **quicfiles-client** talks to the service, starting it when it is not running; the command line and the Windows and
  Linux apps use it.

The apps and the command line talk to the service through its [control API](control-api.md), on `127.0.0.1` only.

## How a share ends

A share ends after its download limit (a download counts when it finishes, so a dropped one can resume; while it is
under way it holds one of the downloads left, so no more people finish than the limit allows, and a dropped one stays
its recipient's for two minutes), its expiry
(at most 30 days), five wrong passphrases, or when you stop it. If cloudflared exits, the link leads nowhere, so the
share ends at once as failed.

A shared folder is zipped into the service's own folder first and deleted when the share ends. Before zipping, the
service checks that the disk holds the zip with room to spare (512 MB at least), and refuses at once if not; a direct
transfer checks the receiving disk the same way before the first byte. The service's log is cut back to its last
megabyte when it passes 5 MB, each time the service starts.

## The download goes at the recipient's pace

The download is a pull stream from end to end. The file is read in 64 KiB chunks, and the next chunk only when the
connection has taken the last one, so a slow recipient slows the reading down and nothing is buffered or read ahead;
a test holds the server to that.

Through the tunnel the same holds: measured with a recipient at 1 MB/s, `cloudflared` and Cloudflare keep a fixed
window of 16 MB in flight and no more. Because of that window the last bytes are still on their way when this side
counts the download as done, so the tunnel stays up until twice the window would have drained at the recipient's
measured speed (at least 30 seconds, at most an hour, counted from the last download that completed; 30 seconds when
none did), and the link meanwhile answers with a page saying it has ended. A dropped download resumes where it stopped
(HTTP Range, with an ETag so a resumed download is of the same file).