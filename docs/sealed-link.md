---
title: "Send a link"
description: "Send a private link to anyone with a browser. It is locked with a key of its own, and nothing is stored in a cloud."
order: 3
---

# Send a link

For a recipient anywhere, with nothing but a browser: nothing to install, and no account.

## How to send

1. Drop a file or a folder on QuicFiles, and choose **As a Download Link**.
2. Choose how long the link works, how many downloads it allows, and, if you like, who may open it.
3. Copy the link, or show its QR code, and send it to the recipient in a message.

A new link mostly opens at once. At times Cloudflare takes from a few minutes to half an hour to publish its address;
QuicFiles then says that the link does not open yet, and tells you when it does.

## What the recipient sees

They open the link in Chrome, Edge, Firefox or Safari (not in a private window). The page fetches the file and saves
it to their Downloads. If the connection drops, it carries on where it stopped, even after the computer restarts.

When the link stops working while the page is open (its last download is done, its time is up, or you stopped it),
the page says so: the Download button turns grey and reads "No longer available", with the reason beside it. Opening
the link afterwards shows the same.

The browser needs room for the file twice while it downloads. Firefox lets a page use only about a tenth of the disk,
so for a very large file, another browser is better.

The recipient never learns your IP address.

## Who may open it, and for how long

- **Downloads:** the link stops after its last allowed download. A download that drops halfway does not count.
- **Time:** the link stops when its time is up, after 30 days at most.
- **People:** limit it to certain email addresses, or a whole company's, and the recipient gets a PIN by email. Add a
  passphrase too, if you like: five wrong tries end the link.
- **You:** stop the link at any time, or give it one more download or more time while it runs.

The file comes from your computer, so keep it on, with QuicFiles running, while the link is in use.

## Why it is safe

- **The key is in the link.** Every link gets a key of its own, in the part of the link after the `#`. Browsers never
  send that part anywhere, so the key goes only where you send the link.
- **Locked all the way.** The file leaves your computer locked with that key, and only the recipient's browser opens
  it. On the way it passes through Cloudflare, which carries it but cannot see inside, not even its name.
- **Nothing broken gets through.** If any piece of the file is changed or missing on the way, it does not open, and
  nothing broken is saved.
- **Nothing is kept.** The file is never uploaded to a cloud to wait there. When the link stops, it is gone.

## What Cloudflare still sees

Cloudflare sees your IP address and the recipient's, when the file was sent, and how much. It cannot see the file or
its name.

For files that should pass through no one else at all, and a recipient on the same network, [send directly](direct.md).
