---
title: "What anyone outside can reach"
description: "What QuicFiles exposes and to whom: one small server per link behind a 256-bit token, a direct port closed to everyone outside your network, a control API on 127.0.0.1, and every file pinned when it is chosen."
order: 6
---

# What anyone outside can reach

Only what you chose, and only with its secret.

- **A link** reaches one small web server for that share, on `127.0.0.1`, through the tunnel. It answers only the
  share's 256-bit token, and with the one file (or zip) made when you shared, in sealed pieces numbered from 0; every
  other path is "not found". There is no file browsing and no path in any request.
- **The direct port** (UDP, on this network only: nothing is opened in the router, and connections from outside the
  private address ranges are dropped unanswered) answers three kinds of connection:
  - with a transfer key's 128-bit secret, the files go only after you confirmed the code, unless it is the contact
    you sent them to;
  - with an invite's secret, pairing happens only after you confirmed the code;
  - a contact may offer you files.

  Anyone else is closed on at once. A peer then asks for a file by its number in the list you offered, never by a
  path. A stranger gets ten seconds and 64 KB to show a secret, and no more than 32 connections are taken in at
  once (someone on this network can still fill them, each for 30 seconds at most).
- **The control API** listens on `127.0.0.1` only and needs the access key in a file only you can read.
- **What goes out is pinned.** Each file is pinned when it is chosen: which file on disk it is, and its length. A
  transfer key may wait for hours and a link may live for weeks, so if something else is put at the path meanwhile
  (a link to a private file, by another program, another user or a synced folder), it is refused, not sent.
  Links inside a shared folder are never followed, nor a folder inside it swapped for a link (on Windows, a
  directory junction) while it is read: every file is reached only through the folders inside the shared one.

## What QuicFiles cannot protect against

- A program running as you on your own computer can do whatever you can, here as anywhere.
- Another user of your computer who can write in a folder you share, and can reach a file of yours, could
  put a hard link to that file in the folder before you share it. A hard link is the file itself, so it is
  shared as a file of that folder. Whether the system lets them make it depends on the system and its
  settings (macOS lets them). Share folders that only you can write in.
- Whoever has the whole link (and its passphrase) can download it.
- Cloudflare sees who downloads a link's file, and when, though it cannot see inside it.

## Who sees what

| | Sealed link | Directly | curl on your network |
|---|---|---|---|
| Who carries the bytes | Cloudflare, sealed | nobody | nobody |
| Who can read the file | the recipient | the recipient | the device (HTTPS, key pinned) |
| Who learns your IP address | Cloudflare, not the recipient | the recipient (a local address) | the device (a local address) |
| Who gets in | whoever has the whole link (and the passphrase or email) | a contact; or whoever has the transfer key **and** reads you the right code | whoever has the command, on this network |
