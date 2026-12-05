---
title: "The apps"
description: "The QuicFiles app for macOS and the QuicFiles app for Windows and Linux: send, receive, contacts and links, with the sharing service inside."
order: 2
---

# The apps

Both apps drive the same sharing service, `quicfilesd`, and start it when it is not running. Shares keep running
in the service after the app quits; the app shows them again when it opens.

## QuicFiles for macOS

Drop a file or folder on the window and choose **Directly to QuicFiles**, **As a Download Link** or **With curl**.
**Receive with a Transfer Key** (⌥⌘N) takes the sender's transfer key, and **Contacts** pairs with another
QuicFiles once, after which files go between you without transfer keys or codes.

- **One window for everything.** A sidebar with new shares, receiving and contacts, the transfers and links running
  now and the ended ones; the chosen one beside it, with its link or transfer key, QR code, progress, checksum and
  activity.
- **Choose what goes.** Dropping a folder shows its whole tree with a checkbox on every file and folder: send all of
  it, or only what is ticked. A file that turns up in the folder after the tree was shown is not sent: nobody saw it
  to choose it.
- **Everywhere on the Mac.** File ▸ New Share… (⌘N); a Share menu (Copy Link ⇧⌘C, Show in Finder ⌘R, Stop Sharing
  ⌘⌫); a menu bar icon (turned off in Settings); notifications when a download starts and finishes. In the Finder,
  right-click a file and choose **Share with Link**, or drop it on the app's icon.
- **Quitting while files are shared** asks whether to keep sharing.
- **Updates itself**, once a day and only on your yes. The sharing service follows the app when nothing is shared,
  sent, received or paired.

The app carries the service, the command line and `cloudflared` inside it (`Contents/Helpers`), so it needs nothing
installed.

## QuicFiles for Windows and Linux

The same app for the other two systems: send (directly, as a link or for curl), receive, transfers, contacts, links
(with the checksum, one more download and one more day) and settings. It starts `quicfilesd` from beside itself, and
stops it when its window closes unless links are running, files are on their way or an invite waits.

Not there yet: email access for a link (the command line has it: `--allow`), choosing some files of a folder (a
folder goes whole), and renaming a contact.

## Settings

- **General:** open at login, the menu bar icon, notifications, asking before quitting while files are shared, and
  updates.
- **New Shares:** how long a new link works and how many downloads it allows; a new share starts with these.
- **Direct:** this machine's name as contacts see it, the folders received files go to, the UDP port, and a public
  address for a port you forwarded yourself. See [Direct transfers and contacts](direct.md).
- **Service:** whether the sharing service runs, its log, clearing the history, and stopping every share.
