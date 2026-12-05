---
title: "curl on your network"
description: "A network link serves a file over HTTPS on your machine's own network address for a router, NAS or server that has only curl, with the server's key pinned in the command."
order: 5
---

# curl on your network

For a device on the same network that has nothing but a shell and curl: a router, a NAS, a server.
`quicfiles send --network` (**With curl** in the app) serves the file over HTTPS on this machine's own network address,
and puts on the clipboard a command to paste into the device's terminal:

```console
curl -fk --pinnedpubkey 'sha256//…' -C - -o 'firmware.bin.quicfiles-4f2a' 'https://192.168.1.20:52814/<token>/download' && mv -f -- 'firmware.bin.quicfiles-4f2a' 'firmware.bin'
```

- **Nothing in between.** No Cloudflare, no relay: the device connects straight to this machine. No port is opened
  in the router, and a connection from outside the private address ranges is closed before the TLS handshake.
- **Only to this machine.** Each link gets a new key, made for it and kept in memory only. No authority signs a
  certificate for a private address, so `-k` skips that check, but `--pinnedpubkey` still applies: curl compares the
  key the server shows with the one in the command and stops before a byte moves if they differ, so nothing else on
  the network can pose as this machine.
- **The same limits as a link:** the 256-bit token, the number of downloads, the expiry, and Stop. No passphrase or
  email access: curl cannot type them, and the token is the secret.
- **Resumes.** The file arrives under a name of this link's own and gets its real name only when all of it is
  there, so after a break, run the same command again: `-C -` goes on from where it stopped, and never onto an older
  file that has the same name. `-f` keeps an error page from being saved as the file.

On a Mac, the device can reach this machine only with the local network allowed for QuicFiles
([Install](../install.md#allow-the-local-network)).

## On Windows

Copy the Windows form (**Copy for Windows**). It runs `curl.exe`, as `curl` in Windows PowerShell is its own
`Invoke-WebRequest`, and it is quoted so it works in PowerShell and the Command Prompt alike: what either shell would
act on in a file name, and anything that would point outside the folder, becomes `_`. Windows' curl checks the pinned
key too. One command for both shells cannot rename on success, so it does not resume: run again, it fetches the whole
file.
