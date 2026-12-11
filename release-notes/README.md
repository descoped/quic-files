# Release notes

One folder per release, `<version>/`, written before the release is tagged, with one file per app:

| File | Who reads it | Where it shows |
|---|---|---|
| `macos.md` | people with the Mac app | the Mac app's update offer (embedded in the signed feed), and the GitHub release under **Mac** |
| `windows.md` | people with the Windows app | the Windows app's update (Velopack), and the GitHub release under **Windows** |
| `linux.md` | people with the Linux app (.deb, Flatpak) | the GitHub release under **Linux**; its gist is the `<release>` in `packaging/linux/io.descoped.QuicFiles.metainfo.xml`, which GNOME Software and Discover show |

The release refuses to start without all three, each with some text (`release.sh --check`, which
`just release-tag` runs, and the release workflow). `just app-publish`, the Mac-only release made from this Mac
without the workflow, puts only `macos.md` in its GitHub release, as it carries only the Mac app.

How to write them:
- **Each file is for the people using that app, and only for them.** It says what changed for them, in that
  app's words (the menu bar on a Mac, Background Apps on GNOME, Narrator on Windows). It never names another
  platform, never says "all", and never tells what changed only in another app.
- **A change in the shared parts** (the service, links, the recipient's download page, direct transfers) goes in
  each file it reaches, written for that app's people: on Windows a folder swapped for "a link or a directory
  junction", on a Mac "a link".
- **If nothing changed for an app** but the shared parts, say that in one line; a file is never empty.
- Plain words, what is new, what was fixed, and anything they must do. A first line that sums it up, then a short
  list. The product's words: the recipient, the transfer key, the code, the invite.

Files named `<version>.md` (0.3.0 to 0.3.6) are the older notes, one text for every app.
