---
title: "Direct transfers and contacts"
description: "Send straight to another QuicFiles on your network over QUIC, end to end encrypted, with no relay, no lookup service and no port opened in your router; a six-digit code or a paired contact decides who gets in."
order: 4
---

# Direct transfers and contacts

For files that should touch no one else's servers at all, and a recipient on the same network: home, office or
company VPN. Both sides run QuicFiles (Mac, Windows or Linux).

```console
quicfiles secure send ~/Documents/Contract          # prints a transfer key, qf1-…; give it to the recipient
quicfiles secure receive qf1-… --to ~/Downloads     # the recipient runs this
```

In the app: drop the file and choose **Directly to QuicFiles**; the recipient chooses **Receive with a Transfer
Key**.

## No server in between

No relay, no lookup service, no Cloudflare. The transfer key holds your machine's public key, its addresses and a
one-time 128-bit secret; the recipient's machine connects to yours directly over QUIC (iroh, with relays and address
lookup switched off), and the connection is refused unless your end proves it holds the key in the transfer key.

The app's machine has one key, kept in the system's keystore (Keychain, Windows Credential Manager, Secret Service),
so contacts know it; the command line uses new keys for each transfer, so two of its transfers cannot be linked.

## Compare the code before anything is sent

When someone connects with the transfer key, both sides show a six-digit code made from the secret, both machines'
keys and a challenge the sender draws once the other side has connected. You send only if the recipient reads you the
same code, so a transfer key that leaked is no use to whoever has it: a stranger shows a different code, and cannot
work out a matching one in advance.


## Contacts: pair once, then send without a key

One side makes an invite (`qf1p-…`), the other joins with it, and both compare a code, once. After that each knows
the other's key:

- Files go to a contact without a transfer key or a code: they are offered, and the contact takes them or not.
- With a transfer key, the contact the files are for is let in without a code; any other contact is asked for it
  like anyone else.
- Only contacts can offer files at all; anyone else is turned away before a byte is read.
- If a contact cannot be reached, the sender falls back to a transfer key.

Each machine keeps the same port, so contacts find it again.

## Every file checked, every transfer resumable

- **Checked.** Every file is checked against its BLAKE3 hash before it gets its name; a damaged one is thrown away.
- **Resumable.** A transfer that drops resumes where it stopped (run `receive` again). A file changed after it
  was chosen is not sent, now or on a later try: the transfer ends and says which file. The recipient is told
  which too, unless the file changed while its bytes were already on their way.
- **No copies.** A folder goes as its files, read where they are: nothing is zipped or copied. QUIC's flow control
  keeps it at the recipient's pace.
- **Room first.** The receiving disk is checked for room before the first byte.

## Received files stay in their folder

Paths are checked before anything is written: nothing outside the chosen folder, no name Windows would turn into a
device, and nothing already there is overwritten (`name (2).ext`).

## Only on your own network

QuicFiles never asks your router to open a port (no UPnP, NAT-PMP or PCP), so nothing on the internet can reach the
direct port. Transfer keys carry only this machine's private addresses, and a connection from any address outside
the private ranges is dropped unanswered, before the handshake, so the port does not even show it is there:

- 192.168.x, 10.x and 172.16–31.x;
- 100.64/10, as used by company VPNs and Tailscale;
- IPv6 unique-local and link-local.

On a Mac, QuicFiles needs the local network allowed ([Install](../install.md#allow-the-local-network)).

It works at home, in an office, and across a company VPN. For someone elsewhere, use [the sealed link](sealed-link.md):
without a server in between, two machines on different networks can only meet through an open port, and QuicFiles
opens none.

If you choose to forward a UDP port in your router yourself, give it with your public address (Settings ▸ Direct, or
`secure send PATH --port 47123 --public <your public IP>`); only then are connections from the internet let in. Only
a public address is taken there, and a port of 1024 or above: a private one typed by mistake would let the internet in
for nothing.
