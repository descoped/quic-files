---
title: "To a device on your network"
description: "Send a file to a home server, a NAS or a router on your network: QuicFiles gives you one command to paste into the device."
order: 5
---

# To a device on your network

For a device on your network that has only a command line: a home server, a NAS, a router.

## How to send

1. Drop a file on QuicFiles, and choose **With curl**. QuicFiles copies a command.
2. Paste the command into the device's terminal. The file arrives under its own name.

If the download stops halfway, run the same command again: it carries on where it stopped.

For a Windows computer, choose **Copy for Windows**. That command works in PowerShell and in the Command Prompt, but
starts over if it stops halfway.

## Why it is safe

- **Nobody in between.** The device fetches the file straight from your computer, and only on your own network.
- **Only from your computer.** The command knows your computer for this one file. If anything else answers, it stops
  before a byte is sent.
- **The same limits as a link.** It stops after its downloads, when its time is up, or when you stop it. Anyone on
  your network who has the command can fetch the file, so paste it only into your device.

On a Mac, QuicFiles needs the local network allowed ([Install](install.md#allow-the-local-network)).
