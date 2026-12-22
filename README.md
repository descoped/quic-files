# QuicFiles

A safe, privacy-first file exchange for Mac, Windows and Linux. Send a file or folder straight to another
QuicFiles on the same network (home, office or company VPN), end to end encrypted with nobody in between;
or to anyone anywhere through a sealed download link that Cloudflare carries but cannot read, and that stops
working after the download, after a set time, or when you stop it. QuicFiles never opens a port in your
router.

The site, with the downloads and the documentation: <https://quicfiles.app> (its pages are in `docs/`).

```
quicfiles send ~/Documents/Report --allow name@example.com --passphrase --qr --expires 1d
```

Or use the QuicFiles app: drop a file or folder on its window and choose **Directly to QuicFiles**
(private: direct and end-to-end encrypted, on this network; you get a transfer key to give the recipient) or **As a Download Link**
(through Cloudflare, end-to-end encrypted so Cloudflare cannot read the file: choose how long the link works
and who may open it, and the link is on your clipboard) or **With curl** (for a device on this network with
only curl, such as a router or a NAS: the curl command to paste into its terminal is on your clipboard). **Receive with a Transfer Key** (⌥⌘N) takes the sender's transfer key, and
**Contacts** pairs with another QuicFiles once, after which files go between you without transfer keys or codes. The
window lists every share and transfer with its link or transfer key, QR code,
progress, checksum and activity, and keeps a history of the ended ones. The app also has a menu bar icon
(it can be turned off in Settings), and in the Finder you can right-click a file and choose **Share with
Link**, or drop it on the app's icon.

The recipient opens the link in any current browser and downloads. Nothing to install on their side, no
account, no port opened on your router, and your IP address never reaches them.

## How it works

```
your file ─▶ quicfilesd ─▶ cloudflared ─▶ Cloudflare ─▶ recipient's browser
             127.0.0.1 only   dials out       https://….trycloudflare.com
```

- **quicfilesd**, the daemon, runs every share. Each share gets its own local web server, a Cloudflare
  quick tunnel (`cloudflared`: the app's own copy, else `brew install cloudflared`) and an unguessable
  256-bit link.
- **quicfiles**, the command, asks the daemon to start, list and stop shares, and starts the daemon
  when it is not running.
- **QuicFiles**, the Mac app (`macos-app/`, SwiftUI), carries the daemon and `cloudflared` inside it
  (`Contents/Helpers`), so it needs nothing installed, and starts the daemon when none runs. A window with
  a sidebar (new share, shares running now, ended shares) and the chosen share beside it; File ▸ New
  Share… (⌘N); a Share menu (Copy Link ⇧⌘C, Show in Finder ⌘R, Stop Sharing ⌘⌫); Settings (⌘,); a menu
  bar icon; notifications when a download starts and finishes. Closing the window hides QuicFiles from the
  Dock and Force Quit while keeping the menu bar icon (or quits if the menu bar icon is off). Quitting stops
  the daemon too, asking first when links, transfers or invites are active so you do not end a download by
  mistake.
- **QuicFiles for Windows** (`crates/quicfiles-app`, Rust and Slint) and **QuicFiles for Linux**
  (`crates/quicfiles-gnome`, Rust, GTK 4 and libadwaita: a GNOME app) are the same app for the other two
  systems: send (directly, as a link or for curl), receive, transfers, contacts, links (with the checksum,
  one more download and one more day) and settings. Each starts `quicfilesd` from beside itself, and stops
  it when its window closes unless links are running, files are on their way or an invite waits (the
  Flatpak, whose sandbox would end the service with the app, then stays in the background until they are
  done). On
  Windows an installer (Velopack) puts the app, the service, the command line and `cloudflared` in the user's
  own folder, with a Start menu shortcut and an uninstaller, and the app updates itself as the Mac app does:
  it looks once a day (and on Check for Updates… in Settings), downloads a new version and offers Install and
  Restart; it stops the service for the update only when nothing is shared or on its way, else it waits. The
  Linux app follows GNOME's style (light or dark, the accent colour), keeps its settings in Preferences, opens
  files and folders through the desktop's portals, and sends a notification when a download starts or
  ends, or a code waits to be compared, while its window is not in front. The Slint app still builds for
  Linux too. A link's card shows how far a download has come, and a wrong passphrase is told. Not there yet
  in the Linux app: email access for a link, choosing some files of a folder (a folder goes whole), renaming a
  contact, a link's QR code and activity, and the list of ended shares; the command line has the first
  (`--allow`). The Windows app keeps the ended shares and finished transfers in `app-history.json`, in the
  daemon's folder, without links, transfer keys or codes; what it lists for a share includes the IP address of
  each download.
- **quicfiles-core** is the engine: zipping a folder, the checksum, the download page, the tunnel, the API.
- **quicfiles-secure** is the direct transfer: the node, the transfer key, the code, pairing, contacts, the offer and
  the files over QUIC.
- **quicfiles-client** talks to the daemon, starting it when it is not running; the command line and the
  Windows and Linux apps use it.

Dropping a folder on the app shows its whole tree with a checkbox on every file and folder: share all of it,
or only what is ticked (`include` in `CreateShare`, paths relative to the folder). Either way it goes as one
zip. The app names each ticked file, so a file that turns up in the folder after the tree was shown is not
shared: nobody saw it to choose it.

A share ends after its download limit (a download counts when it finishes, so a dropped one can resume; while it
is under way it holds one of the downloads left, so no more people finish than the limit allows, and a dropped one
stays its recipient's for two minutes), its expiry (at most 30 days), five wrong passphrases, or `quicfiles stop`.
If cloudflared exits, the link leads nowhere, so the share ends at once as failed. A shared folder is zipped into
the daemon's own folder first and deleted when the share ends. Before zipping, the daemon checks that the disk
holds the zip with room to spare (512 MB at least), and refuses at once if not; a direct transfer checks the
receiving disk the same way before the first byte. The daemon's log is cut back to its last megabyte when it
passes 5 MB, each time the daemon starts.

## Three ways to share: a sealed link, directly on your network, or curl on your network

| | Sealed link (`send`) | Directly (`secure send`) |
|---|---|---|
| The recipient needs | a browser, anywhere | QuicFiles (Mac, Windows or Linux), on the same network |
| Goes through | Cloudflare, which carries sealed pieces it cannot open | nobody: the two machines connect directly |
| Encryption | end to end (AES-256-GCM, the key only in the link), inside HTTPS | end to end (QUIC with TLS 1.3), keys only on the two machines |
| Who learns your IP address | Cloudflare, not the recipient | the recipient (a local address), and nobody else |
| Who gets in | whoever has the whole link (and the passphrase or email) | a contact; or whoever has the transfer key **and** reads you the right code |

### The sealed link

```
https://….trycloudflare.com/<256-bit token>#<256-bit key>
```

- **Sealed end to end.** Each link gets its own AES-256 key, and it travels only in the link after `#`:
  browsers never send that part to any server, so neither Cloudflare nor your machine's web side sees it.
  The file goes out in sealed 1 MB pieces, and the page in the recipient's browser opens them. The name, size
  and checksum are sealed too: Cloudflare sees only that some bytes went from you to them, and when.
- **Nothing changed gets through.** Each piece is sealed with its place in the file and whether it is the
  last, under a fresh random nonce each time it is sent. A piece changed, moved, swapped, left out or cut
  short does not open, and the download stops without keeping it.
- **Resumes where it broke.** The browser keeps the opened pieces in its own storage for the site (OPFS) and
  fetches the next one; a dropped connection is tried again from the same piece, and even a page or
  computer restart goes on from there. When all are in, the file is saved to Downloads. Needs a current
  Chrome, Edge, Firefox or Safari (not a private window), and room for the file twice while it downloads;
  Firefox gives a site about a tenth of the disk.
- **What it cannot hide.** Cloudflare sees your IP address, the recipient's, the time and the amount. The
  page that opens the file comes through the same tunnel, so a Cloudflare bent on it could serve a page
  that steals the key; the page allows only its own scripts and talks only to the link
  (Content-Security-Policy), which keeps anything else out. The recipient never sees your IP address.
- **A plain link** (`send --open`) skips the sealing for a recipient without a current browser; Cloudflare
  can then read the file. For a device on the same network, use a network link instead.

### The network link: curl on this network

For a device on the same network that has nothing but a shell and curl (a router, a NAS, a server),
`send --network` (**With curl** in the app) serves the file over HTTPS on this machine's own network
address, and puts on the clipboard a command to paste into the device's terminal:

```
curl -fk --pinnedpubkey 'sha256//…' -C - -o 'firmware.bin.quicfiles-4f2a' 'https://192.168.1.20:52814/<token>/download' && mv -f -- 'firmware.bin.quicfiles-4f2a' 'firmware.bin'
```

- **Nothing in between.** No Cloudflare, no relay: the device connects straight to this machine. No port is
  opened in the router, and a connection from outside the private address ranges is closed before the TLS
  handshake.
- **Only to this machine.** Each link gets a new key, made for it and kept in memory only. No authority
  signs a certificate for a private address, so `-k` skips that check, but `--pinnedpubkey` still applies:
  curl compares the key the server shows with the one in the command and stops before a byte moves if they
  differ, so nothing else on the network can pose as this machine.
- **The same limits as a link:** the 256-bit token, the number of downloads, the expiry, and Stop. No
  passphrase or email access: curl cannot type them, and the token is the secret.
- **Resumes.** The file arrives under a name of this link's own and gets its real name only when all of
  it is there, so after a break, run the same command again: `-C -` goes on from where it stopped, and
  never onto an older file that has the same name. `-f` keeps an error page from being saved as the file.
- **On Windows,** copy the Windows form (**Copy for Windows**): it runs `curl.exe`, as `curl` in Windows
  PowerShell is its own `Invoke-WebRequest`, and it is quoted so it works in PowerShell and the Command
  Prompt alike: what either shell would act on in a file name, and anything that would point outside the
  folder, becomes `_`. Windows' curl checks the pinned key too. One command for both shells cannot rename
  on success, so it does not resume: run again, it fetches the whole file.

For files that should touch no one else's servers at all, and a recipient on the same network, use
**secure send**:

```
quicfiles secure send ~/Documents/Contract          # prints a transfer key, qf1-…; give it to the recipient
quicfiles secure receive qf1-… --to ~/Downloads     # the recipient runs this
```

- **Nobody in between.** No relay, no lookup service, no Cloudflare. The transfer key holds your machine's public
  key, its addresses and a one-time 128-bit secret; the recipient's machine connects to yours directly over
  QUIC (iroh, with relays and address lookup switched off), and the connection is refused unless your end
  proves it holds the key in the transfer key. The app's machine has one key, kept in the system's keystore
  (Keychain, Windows Credential Manager, Secret Service), so contacts know it; the command line uses new
  keys for each transfer, so two of its transfers cannot be linked.
- **A code you read to each other.** When someone connects with the transfer key, both sides show a six-digit
  code made from the secret, both machines' keys and a challenge the sender draws once the other side has
  connected. You send only if the recipient reads you the same code, so a transfer key that leaked is no use
  to whoever has it: a stranger shows a different code, and cannot work out a matching one in advance.
- **Contacts: pair once, then no transfer keys.** One side makes an invite (`qf1p-…`), the other joins with it,
  and both compare a code, once. After that each knows the other's key: files go to a contact without a
  transfer key or a code (it is offered, and its owner takes it or not), the contact the files are for is let in
  with the transfer key without a code (any other contact is asked for it like anyone else), and only contacts can
  offer files at all; anyone else is turned away before a byte is
  read. If a contact cannot be reached, the sender falls back to a transfer key. Contacts live in the daemon's
  `contacts.json`; each machine keeps the same port, so contacts find it again.
- **Checked, resumable, no copies.** Every file is checked against its BLAKE3 hash before it gets its name;
  a damaged one is thrown away. A transfer that drops resumes where it stopped (run `receive` again); a file
  changed after it was chosen is not sent, and the transfer ends saying which. A folder goes as its files,
  read where they are: nothing is zipped or copied. QUIC's flow control keeps it at the recipient's pace.
- **Safe to receive.** Paths are checked before anything is written: nothing outside the chosen folder, no
  name Windows would turn into a device, and nothing already there is overwritten (`name (2).ext`).
- **This network only, no port opened.** QuicFiles never asks your router to open a port (no UPnP,
  NAT-PMP or PCP), so nothing on the internet can reach the direct port. Transfer keys carry only this machine's
  private addresses, and a connection from any address outside the private ranges (192.168.x, 10.x,
  172.16–31.x, 100.64/10 as used by company VPNs and Tailscale, IPv6 unique-local and link-local) is
  dropped unanswered, before the handshake, so the port does not even show it is there. It works at home,
  in an office, and across a company VPN. For someone elsewhere, use the sealed link: without a server in
  between, two machines on different networks can only meet through an open port, and QuicFiles opens none.
  If you choose to forward a UDP port in your router yourself, give it with your public address (Settings ▸
  Direct, `PUT /v1/me`, or `secure send PATH --port 47123 --public <your public IP>`); only then are
  connections from the internet let in.

## What anyone outside can reach

Only what you chose, and only with its secret:

- **A link** reaches one small web server for that share, on `127.0.0.1`, through the tunnel. It answers
  only the share's 256-bit token, and with the one file (or zip) made when you shared, in sealed pieces
  numbered from 0; every other path is "not found". There is no file browsing and no path in any request.
- **The direct port** (UDP, on this network only: nothing is opened in the router, and connections from
  outside the private address ranges are dropped unanswered) answers three kinds of connection. With a transfer key's 128-bit secret, the files go only after you confirmed the code, unless it is
  the contact you sent them to. With an invite's secret, pairing happens only after you confirmed the code.
  A contact may offer you files; anyone else is closed on at once. A peer then asks for a file by its
  number in the list you offered, never by a path. A stranger gets ten seconds and 64 KB to show a secret,
  and no more than 32 connections are taken in at once (someone on this network can still fill them, each
  for 30 seconds at most).
- **The control API** listens on `127.0.0.1` only and needs the access key in a file only you can read.
- **What goes out is pinned.** Each file is pinned when it is chosen: which file on disk it is, and its
  length. A transfer key may wait for hours and a link may live for weeks, so if something else is put at the
  path meanwhile (a link to a private file, by another program, another user or a synced folder), it is
  refused, not sent. Links inside a shared folder are never followed, nor a folder inside it swapped for a link
  (on Windows, a directory junction) while it is read: every file is reached only through the folders inside
  the shared one.

What it cannot protect: a program running as you on your own Mac can do whatever you can, here as
anywhere; another user who can write in a folder you share could put a hard link to a file of yours in
it beforehand, and it would be shared as a file of that folder (share folders only you can write in);
whoever has the whole link (and its passphrase) can download it; and Cloudflare sees who downloads a
link's file, and when, though it cannot read it.

## The download goes at the recipient's pace

The download is a pull stream from end to end. The file is read in 64 KiB chunks, and the next chunk only
when the connection has taken the last one, so a slow recipient slows the reading down and nothing is
buffered or read ahead; a test (`the_download_goes_at_the_recipients_pace`) holds the server to that.
Through the tunnel the same holds: measured with a recipient at 1 MB/s, `cloudflared` and Cloudflare keep a
fixed window of 16 MB in flight and no more. Because of that window the last bytes are still on their way
when this side counts the download as done, so the tunnel stays up until twice the window would have
drained at the recipient's measured speed (at least 30 seconds, at most an hour, counted from the last
download that completed; 30 seconds when none did), and the link meanwhile answers with a page saying it
has ended. A recipient's page that is open meanwhile asks the link (`HEAD`, every few seconds) and turns
its Download button into a disabled "No longer available", with the reason. A dropped download resumes
where it stopped (HTTP Range, with an ETag so a resumed download is of the same file).

## Commands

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
| `quicfiles status` | Whether the daemon runs. |
| `quicfiles quit` | Stop every share and the daemon. |

Options of `send`: `--expires 1d`, `--max-downloads 3`, `--allow EMAIL` (repeatable, or `*@domain`),
`--passphrase`, `--qr`, `--notify`, `--no-copy`, `--detach`, `--open` (a plain link), `--network` (curl on
this network), `--local` (no tunnel, for testing).

## Control API

The daemon writes `control.json` (mode 600) with its port and access key into its folder:
`~/Library/Application Support/quicfiles` on macOS, `%APPDATA%\quicfiles` on Windows, and
`$XDG_DATA_HOME/quicfiles` (or `~/.local/share/quicfiles`) on Linux. Every request needs `Authorization: Bearer <token>`; requests carrying an `Origin` header
(web pages) are refused. JSON types are in `crates/quicfiles-core/src/api.rs`.

| Request | Answer |
|---|---|
| `GET /v1/health` | `{version, pid}` |
| `GET /v1/shares` | `[ShareInfo]` |
| `POST /v1/shares` with `CreateShare` | `201 ShareInfo`, once the link works; `pending` when Cloudflare has yet to publish its name (the event `link_ready` tells when it has); with `network`, its `curl` and `curl_windows` hold the commands |
| `GET /v1/shares/{id}` | `ShareInfo` |
| `PATCH /v1/shares/{id}` with `ChangeShare` (`add_downloads`, `extend_secs`) | `ShareInfo`; `400` for a change past the limits, `409` once the share has ended |
| `DELETE /v1/shares/{id}` | `204`; stops the share at once |
| `GET /v1/transfers` | `[TransferInfo]`, the direct transfers under way |
| `POST /v1/transfers/send` with `SendDirect` (`path`, `include`, `to`) | `201 TransferInfo` with the `transfer_key`, once checksummed; with `to` (a contact's id) it is pushed to the contact, and the transfer key shown only if the contact cannot be reached (`show_transfer_key`) |
| `POST /v1/transfers/receive` with `ReceiveDirect` (`transfer_key`, `dest`) | `201 TransferInfo`; it connects in the background |
| `POST /v1/transfers/{id}/answer` with `{accept}` | `204`; the code matches (sending), or take the files (receiving); `404` for an unknown transfer, `409` when nothing is asked |
| `DELETE /v1/transfers/{id}` | `204`; cancels it |
| `GET /v1/me`, `PUT /v1/me` with `MeInfo` (`name`, `port`, `public`, `receive_dir`) | this machine as its contacts know it |
| `GET /v1/contacts` | `[ContactInfo]` |
| `PATCH /v1/contacts/{id}` with `{name}`, `DELETE /v1/contacts/{id}` | rename, remove; `404` for an unknown contact |
| `GET /v1/pairings` | `[PairingInfo]`, the pairings under way |
| `POST /v1/pairings/invite` | `201 PairingInfo` with the `invite` to give the other side |
| `POST /v1/pairings/join` with `{invite}` | `201 PairingInfo`; it connects in the background |
| `POST /v1/pairings/{id}/answer` with `{accept}`, `DELETE /v1/pairings/{id}` | the code matches; cancel; `404` for an unknown pairing, `409` when nothing is asked |
| `GET /v1/events` | Server-Sent Events, each `data:` one JSON `Event` tagged by `type` |
| `POST /v1/shutdown` | `202`; stops every share and the daemon |

Errors come as `{"error": "…"}`. `QUICFILES_HOME` moves the daemon's folder and `QUICFILES_PORT` fixes
its port.

## Acceptable use

QuicFiles is for sending files to people you know, and only for lawful use: Descoped does not permit any unlawful
use of it. You are solely responsible for what you send. QuicFiles is private, not anonymous. See
[Acceptable use](docs/acceptable-use.md).

## Build

Needs Rust, Xcode, XcodeGen and `cloudflared` (`brew install xcodegen cloudflared`), and Docker for the
Windows and Linux builds; `just` lists the recipes. The Xcode project is not in git: it is generated from
`macos-app/project.yml`, so run `just app-gen` before opening `macos-app/QuicFiles.xcodeproj` in Xcode (the
`app-*` recipes do it themselves).

```
just build        # quicfiles and quicfilesd in target/release
just check        # Rust formatting, clippy and tests
just app-run      # build the Mac app with the daemon inside, and open it
just app-test     # the app's tests, one of them against the real daemon in a throwaway folder
just app-snapshots  # draw the app's windows to PNGs, to check the layout
just app-install  # build the release and put it in /Applications
just app-package  # a release signed with Developer ID, in a disk image, not sent to Apple
just app-release-check  # is the version ready to be released? Builds nothing
just app-release  # the signed, notarised disk image and the signed update feed, in macos-app/build/release
just app-publish  # tag v<version> and make the GitHub release with the image and the feed
just release-tag  # the last version check, then tag v<version> and push it: the release workflow builds it
just desktop-build  # the Windows and Linux app, with the daemon and command line, in dist/ (Docker)
just desktop-run    # the Windows and Linux app, run here against a daemon of its own
just gnome-build    # the GNOME app for Linux with the daemon, built, checked and tested (Docker, Fedora)
just gnome-shots    # draw the GNOME app's pages to PNGs, light and dark, wide and narrow (Docker)
```

`just desktop-build` cross-compiles the Windows build with mingw-w64; the release workflow builds it on Windows
itself and packs it into the installer with Velopack's `vpk`. The Linux build was run under a virtual display
in Docker, paired with a second daemon and sent to and from it. A build in `dist/`
is not installed and does not update itself: put the three programs in one folder, with `cloudflared` beside
them or on the PATH for links.

Cloudflare publishes the name of a new tunnel in the DNS mostly at once, but at times many minutes later. The
service asks Cloudflare's name servers for it, and until it is there the apps and the command line say that the
link does not open yet.

The app's Xcode project is generated from `macos-app/project.yml`; change that file, not the project. The
icon is drawn by `macos-app/scripts/make-icon.swift`.

### Releasing

A release is built on GitHub's machines by `.github/workflows/release.yml`, from a pushed tag `v<version>`:

- **The Mac app** ships outside the App Store, as a disk image signed with the team's Developer ID and
  notarised by Apple, so that it opens on any Mac without a warning. Installed copies update themselves with
  [Sparkle](https://sparkle-project.org): once a day they read `appcast.xml` from the latest published GitHub
  release, offer a new version, and install it on the owner's yes. The feed and every update are signed with
  the team's update key (its public half is `SPARKLE_PUBLIC_KEY` in `macos-app/Developer.xcconfig`). After an
  update the sharing service still running is the old one; the app replaces it with its own when nothing is
  shared, sent, received or paired. The workflow runs `macos-app/scripts/release.sh`, the same script as
  `just app-release`.
- **Windows** x64 (built on Windows with MSVC, the C runtime linked in; it also runs on Windows on Arm) is
  packed by [Velopack](https://velopack.io) with the app, the service, the command line and Cloudflare's own
  `cloudflared` (pinned to a version and its SHA-256, its licence beside it). `QuicFiles-windows-x64-Setup.exe`
  installs it for the user, with no administrator, a Start menu shortcut and an uninstaller;
  `QuicFiles-windows-x64-Portable.zip` runs from any folder. Installed copies read `releases.win.json` from the
  latest published release (never a draft or a prerelease) and download the full package it names,
  `QuicFiles-<version>-full.nupkg`. The installer's name carries no version, so
  `releases/latest/download/QuicFiles-windows-x64-Setup.exe` is always the newest. Nothing is signed with a
  certificate yet, so Windows warns before the installer first runs (More info, then Run anyway). The
  update package is signed with the same update key as the Mac's, by `crates/quicfiles-update`, over the version
  and the package's SHA-256; the signature is the release file `QuicFiles-<version>-full.nupkg.sig`. An installed
  copy checks it before Velopack opens the package and again before it installs, and refuses a package that is
  changed, unsigned, or an older one offered as new. Copies up to 0.3.8 do not check: they take their next update
  as before, and check from then on.
- **Linux** is the GNOME app (`crates/quicfiles-gnome`) with the service, the command line and Cloudflare's
  `cloudflared` (the same pinned version and SHA-256), in two packages for x64 and Arm:
  `QuicFiles-<version>-amd64.deb` and `-arm64.deb` for Ubuntu 24.04+ and Debian 13+ (built on Ubuntu 24.04 by
  `packaging/deb/build-deb.sh`, installed and tried on the runner before it is kept), and
  `QuicFiles-<version>-x86_64.flatpak` and `-aarch64.flatpak` for every other distribution (`packaging/flatpak`;
  installing it fetches GNOME's runtime from Flathub). `just deb-build` and `just flatpak-build` make the same
  locally in Docker. Linux copies do not update themselves, and nothing goes to an app store or an apt repository
  yet: a new version is downloaded like the first.

On Windows and Linux too, the sharing service of the version before an update may still be running; the app and
the command line replace it with their own when they start and nothing is shared, sent, received or paired.

Each release:

1. Raise `version` in `Cargo.toml` (building brings `Cargo.lock` and, with the Mac app, `macos-app/Version.xcconfig`
   along: commit both), add a `<release>` to `packaging/linux/io.descoped.QuicFiles.metainfo.xml`, and write the
   release notes, one text per app:
   `release-notes/<version>/macos.md`, `windows.md` and `linux.md` (each app's update shows its own, and the
   GitHub release shows the three under Mac, Windows and Linux; see `release-notes/README.md`). Merge it all to
   `main`.
2. Optionally, a dry run: Actions > Release > Run workflow builds and signs everything without publishing
   (tick "notarise" to send it to Apple too); what it built is kept as the run's artifacts.
3. On `main`, run `just release-tag`: the last version check, then it tags `v<version>` and pushes the tag.
4. The workflow makes a **draft** release with the disk image and its feed, the Windows installer and
   portable zip, its update package and feed, the two `.deb` and two Flatpak packages for Linux, and their
   SHA-256 sums.
   Installed copies see nothing yet. Try the downloads, then press Publish on GitHub. (If a run fails after
   the draft was made, delete the draft before running it again: a tag has one release.)

The feed and the downloads are read from GitHub without signing in, so the repository must stay public.

Every file of a release has a signed build attestation (GitHub's Sigstore): proof that the release workflow built
it, from that commit. Anyone can check a download:

```sh
gh attestation verify <file> -R descoped/quic-files --signer-workflow descoped/quic-files/.github/workflows/release.yml
```

The release can still be made on a Mac instead: `just app-release`, then `just app-publish`.

## License

QuicFiles is open source under the [Apache License 2.0](LICENSE). The name QuicFiles and its icon are Descoped's
trademarks: a changed version may not use them ([TRADEMARKS.md](TRADEMARKS.md)). The [NOTICE](NOTICE) file, which
every copy carries with it, says QuicFiles may be used only lawfully.
