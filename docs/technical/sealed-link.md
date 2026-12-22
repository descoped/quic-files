---
title: "The sealed link"
description: "A download link for anyone with a browser, encrypted end to end with AES-256-GCM: Cloudflare carries the file but cannot see inside it, and the recipient never sees your IP address."
order: 3
---

# The sealed link

For a recipient anywhere, with nothing but a browser. Nothing to install on their side, no account, and no port
opened on your router.

```text
https://….trycloudflare.com/<256-bit token>#<256-bit key>
```

The link goes through a Cloudflare quick tunnel that your machine dials out to, so nothing connects in to you.

## Encrypted from your machine to their browser

- **The key never reaches a server.** Each link gets its own AES-256 key, and it travels only in the link after
  `#`: browsers never send that part to any server, so neither Cloudflare nor your machine's web side sees it.
- **Sealed pieces.** The file goes out in sealed 1 MB pieces, and the page in the recipient's browser opens them.
  The name, size and checksum are sealed too: Cloudflare sees only that some bytes went from you to them, and when.
- **Nothing changed gets through.** Each piece is sealed with its place in the file and whether it is the last,
  under a fresh random nonce each time it is sent. A piece changed, moved, swapped, left out or cut short does not
  open, and the download stops without keeping it.

## A broken download resumes

The browser keeps the opened pieces in its own storage for the site (OPFS) and fetches the next one; a dropped
connection is tried again from the same piece, and even a page or computer restart goes on from there. When all are
in, the file is saved to Downloads.

It needs a current Chrome, Edge, Firefox or Safari (not a private window), and room for the file twice while it
downloads; Firefox gives a site about a tenth of the disk.

## Who may open it, and for how long

- **Downloads:** the link stops after its last allowed download. A download counts when it finishes, so a dropped
  one can resume. While it is under way it holds one of the downloads left, so a second person with the same link
  waits rather than getting a copy beyond the limit.
- **Time:** the link stops at its expiry, at most 30 days.
- **People:** limit it to email addresses (or a whole `*@domain`), who then get a PIN by email, and add a passphrase;
  five wrong passphrases end the share.
- **You:** stop it at any time. Allow one more download, or more time, while it runs.

## What Cloudflare still sees

Cloudflare sees your IP address, the recipient's, the time and the amount. The page that opens the file comes
through the same tunnel, so a Cloudflare bent on it could serve a page that steals the key; the page allows only its
own scripts and talks only to the link (Content-Security-Policy), which keeps anything else out. The recipient never
sees your IP address.

For files that should touch no one else's servers at all, and a recipient on the same network, send
[directly](direct.md).

## A link without encryption

`quicfiles send --open` skips the sealing for a recipient without a current browser; Cloudflare can then read the
file. For a device on the same network, use [a network link](network-link.md) instead.

Cloudflare connects a new tunnel first and publishes its name in the DNS after that: mostly at once, but at times many
minutes later. The service asks Cloudflare's own name servers for the name (over UDP port 53, only the name, never the
rest of the link), and until it is there the link is marked as not opening yet. It does not ask a resolver, as one
asked too early remembers "no such name" for a minute. Where the name servers cannot be reached, it asks this
machine's resolver instead, every 65 seconds.
