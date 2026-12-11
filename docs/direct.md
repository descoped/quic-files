---
title: "Send directly"
description: "Send files straight from your computer to someone else's on the same network, with nobody in between, after you both compare a six-digit code."
order: 4
---

# Send directly

For someone on the same network, at home, at the office or on your company's VPN, who has QuicFiles too. The files
go straight from your computer to theirs, with nobody in between.

## How to send

1. Drop a file or a folder on QuicFiles, and choose **Directly to QuicFiles**. You get a transfer key.
2. Give the recipient the transfer key, in a message.
3. The recipient chooses **Receive with a Transfer Key**, and pastes it.
4. You both see a six-digit code. Read it to each other. If it is the same, choose **Codes Match, Send**. If not,
   choose **Not the Same**, and nothing is sent.

If the transfer stops halfway, receive again: it carries on where it stopped. A file changed after you chose it is
not sent: the transfer ends and says which file, and you send it again.

## Contacts: pair once, then send without a key

For someone you send to often. Under **Contacts**, one of you makes an invite and the other joins with it, and you
compare a code, once. After that:

- You send to them without a transfer key or a code. They see what you offer, and take it or not.
- Only your contacts can offer you files. Anyone else is turned away.

If the code is not the same, choose **Not the Same**: someone else has the invite. Nobody is added, and the invite
waits on for the right person.

## Why it is safe

- **Nobody in between.** No server, no cloud: your computer and theirs talk to each other, and to no one else.
- **The code shows it is them.** It is made from both computers and the transfer key. Someone else who got hold of
  the transfer key sees a different code, and cannot make a matching one. That is why you compare it before anything
  is sent.
- **Locked all the way.** Everything between the two computers is encrypted.
- **Only on your own network.** QuicFiles never opens a port in your router, and it ignores anyone outside your
  network. Nobody on the internet can even see that it is there.
- **Every file checked.** Each file is checked when it arrives; a damaged one is thrown away.
- **Your folder, nowhere else.** Received files go only into the folder you chose, and never replace a file already
  there: a second `Report.pdf` becomes `Report (2).pdf`.

On a Mac, QuicFiles needs the local network allowed ([Install](install.md#allow-the-local-network)).

## Someone elsewhere?

Two computers on different networks can only meet through a server or an open port, and QuicFiles uses neither for
this. For someone elsewhere, [send a link](sealed-link.md).
