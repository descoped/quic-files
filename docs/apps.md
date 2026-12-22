---
title: "The app"
description: "How the QuicFiles app works on Mac, Windows and Linux: sending, receiving, contacts, the menu bar and settings."
order: 2
---

# The app

QuicFiles looks and works much the same on Mac, Windows and Linux.

## Send

Drop a file or a folder on the QuicFiles window, and choose how it goes:

- **As a Download Link**, for anyone with a browser. See [Send a link](sealed-link.md).
- **Directly to QuicFiles**, for someone on your network. See [Send directly](direct.md).
- **With curl**, for a device on your network. See [To a device on your network](network-link.md).

When you drop a folder, you see everything in it, with a tick box for each file and folder: send all of it, or only
what you tick. A file that turns up in the folder later is not sent, as you never chose it.

## Receive

Someone sent you a transfer key? Choose **Receive with a Transfer Key**, paste it, and choose where the files go. A
link opens in your browser, with no app needed.

## Follow what you share

The sidebar lists what you are sharing now and what has ended. Choose one to see its link or transfer key, a QR code
for a phone, how far each download has come, and who opened it. You can stop a share at any time, or give a link one
more download or more time.

Closing the window does not stop your shares: on a Mac, QuicFiles moves to the menu bar (leaving the Dock and Force
Quit) while shares keep going in the background, and opens again from the menu bar icon or Applications. Quitting stops
the sharing service too, asking first when links or transfers are active so you do not end a download by mistake.
On Windows and Linux, the sharing service goes on after the window closes while links run, files are on their way or
an invite waits, and the window finds them again when it opens. The Flatpak cannot leave the service running without
it, so there QuicFiles stays in the background (GNOME lists it under Background Apps) until they are done; Quit
does the same, and the close button in Background Apps ends it and its shares.

## Contacts

Pair once with someone you send to often, and after that files go between you without a transfer key or a code. See
[contacts](direct.md#contacts-pair-once-then-send-without-a-key).

## Always at hand on a Mac

- **The menu bar.** Paste Transfer Key receives with the key on your clipboard, into the folder you last received into.
  Drop a file on the QuicFiles icon, copy a link, see active downloads, direct transfers and waiting
  invites, or open Settings and Quit directly from the panel. You can hide the icon in Settings.
- **The Finder.** Right-click a file and choose **Share with Link**, or drop it on the app's icon.
- **Notifications** tell you when a download starts and finishes.
- **Shortcuts:** New Share ⌘N, Receive with a Transfer Key ⌥⌘N, Copy Link ⇧⌘C, Show in Finder ⌘R, Stop Sharing ⌘⌫.

On Windows and Linux, version 0.3.9 does not have these yet; the next version does: limiting a link to certain email
addresses, choosing some files of a folder (a folder goes whole), renaming a contact, a link's QR code and who opened
it, and the list of shares that have ended. On Windows, dropping a file on the window comes with it too; until then,
use **Choose File…** or **Choose Folder…**. A link's card does show how far a download has come, and QuicFiles tells
you when someone types a wrong passphrase.

## On Linux

QuicFiles on Linux is made for GNOME. Its pages are in a sidebar: **Send**, **Receive**, **Transfers**, **Contacts**
and **Links**. In a narrow window the sidebar and the page take turns. It follows your light or dark style and your
accent colour.

- **Preferences** are in the main menu (Ctrl+,): the name others see for this computer, the folder files from your
  contacts go to, and the port for direct connections.
- **Notifications** tell you when a download of a link starts and finishes, when a transfer is done, and when a
  code waits to be compared, while the QuicFiles window is not in front.
- **Links** lists the links that ended under those that run, and **Transfers** keeps the finished ones, also after
  you close QuicFiles: the last 100 of each. No link, transfer key or code is kept; a link's activity has the
  IP address of each download.
- **Paste** fills in a transfer key or an invite from what you copied. QuicFiles looks at what you copied only when
  you press it.
- **Shortcuts:** Choose a File to Send Ctrl+O, Preferences Ctrl+, and the pages Alt+1 to Alt+5. Ctrl+? shows them
  all.

## Settings

- **General:** open at login, the menu bar icon, notifications, asking before you quit while sharing, and updates.
- **New Shares:** how long a new link works and how many downloads it allows.
- **Direct:** the name others see for this computer, and the folder received files go to.
- **Service:** the part of QuicFiles that keeps your shares going in the background. Here you can stop every share
  at once, and clear the list of ended ones.

On Windows, the pages are in a sidebar: **Send**, **Receive**, **Transfers**, **Contacts**, **Links** and
**Settings**. The shares that have ended are at the foot of **Links**, with **Clear History** beside them.

On Windows, Settings holds the name others see for this computer, the folder files from your contacts go to, the
port for direct connections, and **Updates**: the version you have and **Check for Updates…**. When a new version is
ready, a line across the top of the window offers **Install and Restart**.
