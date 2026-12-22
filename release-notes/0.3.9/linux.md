Links held back until they open, safer downloads in the browser, clearer direct transfers, and many small fixes.

- **Links that do not open yet:** Cloudflare can take minutes to publish a new link's address. QuicFiles now holds the link back until then, and tells you when it opens.
- **Downloads in the browser:** when the browser's storage is nearly full, a sealed download stops and says so. Before, it could say it was done with a damaged file.
- **Declined is told:** when the recipient declines what you send with a transfer key, your transfer ends and says so, instead of waiting for them.
- **Received files:** a folder or a link that has the file's name stays as it is, and the file is saved beside it as "name (2)", also when the name is very long.
- **The window:** "ends in" and "last seen" stay current, a plain link has a warning sign, a renamed contact has its new name on the Send page, and links and invites keep their order.
- **Notifications:** "Download started" comes once, not at every resume, and an ended link says why in a full sentence.
- **Preferences:** they fill in when the sharing service is there, open once, and show errors where you can see them. A new port is in use at once, or refused with the reason.
- **Command line:** Ctrl-C twice ends `quicfiles send` at once, and a link that ends straight away is no longer waited for.
