---
title: "How your files stay safe"
description: "How QuicFiles keeps your files private: a key for each file, nothing kept in a cloud, nobody outside your network let in, and a code to check it is really them."
order: 6
---

# How your files stay safe

QuicFiles is made so that only the person you send to can open your files, and nobody else learns what you sent.

## Every way of sending

- **No account.** QuicFiles knows nothing about you: no name, no email address, no password.
- **No tracking.** No ads, and nothing about what you send is collected.
- **Nothing kept in a cloud.** Files come from your computer while you share them, and are gone when the share ends.
- **Only what you chose goes out.** If a shared file is swapped for another before it is sent, it is refused, not
  sent. A shortcut inside a shared folder is never followed to somewhere else.
- **Shares end.** A link or a transfer key stops after its downloads, when its time is up, or when you stop it.
- **Your computer stays closed.** QuicFiles never opens a port in your router, and lets in nobody from outside your
  network.
- **Only you control it.** Other computers cannot tell QuicFiles what to do: only you can, on your own computer.

## Each way of sending

Each page says what keeps that way safe: [a link](sealed-link.md#why-it-is-safe),
[directly](direct.md#why-it-is-safe) and [to a device](network-link.md#why-it-is-safe).

| | A link | Directly | To a device |
|---|---|---|---|
| Who carries the file | Cloudflare, locked | nobody | nobody |
| Who can open it | the recipient | the recipient | your device |
| Who sees your IP address | Cloudflare, not the recipient | the recipient, on your network | the device |
| Who gets in | whoever has the whole link, and the passphrase or PIN if you asked for one | a contact, or whoever has the transfer key **and** reads you the right code | whoever has the command, on your network |

## What QuicFiles cannot protect against

- **A program on your own computer** that runs as you can do whatever you can, here as anywhere.
- **Whoever has the whole link** can download the file. Send it only to the recipient, and add a passphrase or limit
  it to their email address for more.
- **Cloudflare** sees who downloads a link, and when, though not what.
- **QuicFiles is private, not anonymous.** See [Acceptable use](acceptable-use.md).
