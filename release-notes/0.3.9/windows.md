Updates are now checked against QuicFiles' own signature, links are held back until they open, downloads in the browser are safer, and many small fixes.

- **Signed updates:** from this version on, QuicFiles installs only updates that are signed with its own key. Anything else is refused and removed.
- **Links that do not open yet:** Cloudflare can take minutes to publish a new link's address. QuicFiles now holds the link back until then, and tells you when it opens.
- **Downloads in the browser:** when the browser's storage is nearly full, a sealed download stops and says so. Before, it could say it was done with a damaged file.
- **Declined is told:** when the recipient declines what you send with a transfer key, your transfer ends and says so, instead of waiting for them.
- **Received files:** a folder or a link that has the file's name stays as it is, and the file is saved beside it as "name (2)", also when the name is very long.
- **The window:** it goes on working while you choose a file, long messages are shown whole, and links and invites keep their order.
- **Transfer keys and invites:** each is used once, also when you press Enter twice, and Paste says when there is no text to paste.
- **Links:** a wrong number of downloads is refused with the reason, instead of becoming 1.
- **Settings:** a new port is in use at once, or refused with the reason.
- **Command line:** Ctrl-C twice ends `quicfiles send` at once, and a link that ends straight away is no longer waited for.
