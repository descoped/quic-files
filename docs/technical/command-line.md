---
title: "The command line"
description: "The quicfiles command: send a file or folder as a sealed link, a network link or directly, receive with a transfer key, and list, extend and stop shares."
order: 8
---

# The command line

`quicfiles` comes with QuicFiles for Windows and Linux. The Mac app does not include it: on a Mac, build it from
source with `just build` ([Development](development.md)). It starts the sharing service when it is not running.

```console
quicfiles send ~/Documents/Report --allow name@example.com --passphrase --qr --expires 1d
```

| Command | What it does |
|---|---|
| `quicfiles send PATH` | Share a file or folder; follows it until it ends (Ctrl-C stops it). `--detach` leaves it running. |
| `quicfiles send PATH --network` | A network link: prints and copies the curl command for a device on this network. |
| `quicfiles list` | The shares running now. |
| `quicfiles stop ID` | Stop a share at once; `--all` stops every share. |
| `quicfiles extend ID` | Allow more downloads (`--downloads 1`) or more time (`--time 1d`) on a running share. |
| `quicfiles secure send PATH` | Send directly to another QuicFiles on this network, end to end encrypted. `--only` part of a folder; `--port`, `--public` for a forwarded port. |
| `quicfiles secure receive TRANSFER_KEY` | Receive what the sender offers; `--to DIR`, `--yes`. |
| `quicfiles watch` | Follow downloads on every share. |
| `quicfiles status` | Whether the service runs. |
| `quicfiles quit` | Stop every share and the service. |

## Options of `send`

| Option | What it does |
|---|---|
| `--expires 1d` | How long the link works: 1 hour if left out, at most 30 days. Written as `30m`, `2h`, `1d`, `2w` or `1h30m`; months are not read. `--time` of `extend` is written the same way. |
| `--max-downloads 3` | How many downloads it allows. |
| `--allow EMAIL` | Only this address may open it, after a PIN sent by email; repeatable, or `*@domain`. |
| `--passphrase` | Ask for a passphrase too; five wrong ones end the share. |
| `--qr` | Print the link as a QR code. |
| `--notify` | Notify when a download starts and finishes. |
| `--no-copy` | Do not put the link on the clipboard. |
| `--detach` | Leave the share running and return. |
| `--open` | A plain link, not sealed: Cloudflare can read the file. |
| `--network` | curl on this network, see [curl on your network](network-link.md). |
| `--local` | No tunnel, for testing. |
