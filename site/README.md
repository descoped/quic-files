# The site of QuicFiles

The site that GitHub Pages serves at <https://quicfiles.app/>: a landing page, and the documentation in
`../docs` as pages. The documentation is for people using the apps; the technical documentation, in
`../docs/technical`, stays on GitHub and is not on the site (a collection reads one folder). It is a static site made with [krantho](https://krantho.com) and Next.js; nothing of it runs on a
server.

```sh
cd site
pnpm install
pnpm dev           # http://localhost:3000, read again when a file changes
pnpm build         # the whole site, as static files in out/
pnpm check-links   # every link of out/ leads to a page, a heading or a file of the repository that exists
```

The build reads the Markdown files as they are in the working tree. `.github/workflows/pages.yml` builds the site,
checks its links and publishes it when `docs/`, `site/` or the workflow changes on `main`, and again when a release
is published, so the download buttons lead to the new files.

## Where the pages come from

| Address | From |
|---|---|
| `/` | `content/landing/home.md`: the hero is its front matter, and each `##` section of the body is a row of the page, in the order the collection's section contract gives (`krantho.collections.ts`). The `###` headings of a section are its columns. The page says what QuicFiles is for and leaves the rest to the documentation |
| `/docs/` | `../docs/README.md` |
| `/docs/<name>/` | `../docs/<name>.md` |

Every page in `docs/` starts with front matter: `title` (the name in the sidebar and the browser tab), `description`
(the page's description for search engines, `llms.txt` and the sitemap) and `order` (its place in the sidebar). The
`# Title` of the file is the heading of the page.

## What the site adds to the Markdown

- A link to another file of `docs/` (`direct.md#contacts-pair-once-then-send-without-a-key`) becomes that page's
  address. krantho does this.
- A link to a file outside `docs/` (source code, a workflow) leads to the file on GitHub, as it does when the page is
  read there (`lib/html.ts`).
- Every heading gets the id GitHub gives it (`lib/html.ts`, with `github-slugger`), so a link to a section leads to
  the same place on the site as on GitHub. The `##` and `###` headings are the page's contents, beside it.
- Every code block is coloured by its language when the site is built, with Shiki in GitHub's light and dark themes,
  and has a button that copies it (`components/code-copy.tsx`); of a `console` block it copies the commands only. On
  the landing page, a comment `<!-- label: ... -->` before a block names it.
- **Download buttons.** Each has its system's logo (`os-mac`, `os-windows`, `os-linux` in its class; Apple and Linux
  from Simple Icons, CC0). Linux is one button with a segment on its right for the processor (`download-split`):
  the .deb for Intel and AMD by default, Arm and the Flatpaks in its menu. A link to
  `https://github.com/descoped/quic-files/releases/latest#<platform>` (`macos`, `windows-x64`, `linux-amd64`,
  `linux-arm64` for the .deb, `linux-flatpak-x86_64`, `linux-flatpak-aarch64`) with the class `download-button`
  is a button. Before the build,
  `scripts/download-link.mjs` asks GitHub for the latest published release and writes the file of each platform to
  `generated/download.json`; `lib/download.ts` then points each button at its file. Without a release, or offline, a
  button leads to the release page.
- **Pictures.** A picture is put in `../docs/images/` and linked as `images/<name>.png`, so it shows on GitHub too.
  Before the build `scripts/copy-images.mjs` copies them to `public/images/`, and krantho's `prepareImages`
  (`next.config.ts`, with sharp) writes AVIF and WebP copies to `public/_krantho/images/`, which the pages show as a
  `<picture>`; the Pages workflow keeps the copies in the Actions cache. Pictures show example data only, never
  anyone's own files.
- **The app's pictures** (`docs/images/app-*.png`) are drawn by the Mac app's own tests from their sample data
  (Trip photos, `/Users/me`, `name@example.com`), offscreen, in English: `just app-snapshots` (with
  `-testLanguage en -testRegion US`), then cropped with sharp. The sidebar's selected row is drawn plain (a solid
  row) in them; the app on screen draws it rounded and translucent, which only the screen can draw. Nothing is taken
  from a screen, so nothing of anyone's own can show. On the landing page, the section "In the app" is the picture
  beside the headline, and a picture in a section stands beside its text.
- **The Slint badge** on the install page (`docs/images/made-with-slint.png`, Slint's own MadeWithSlint-logo-light.png) is the credit
  Slint's royalty-free license asks of the Windows and Linux app (its section 2 (b)); keep it while that app uses
  Slint.
- **The landing page's layout.** On a wide screen the sections take turns: the hero half and half, the three steps
  in thirds, the downloads in the middle with the three platforms side by side (no frame), then one third beside two
  thirds, the wider side swapping from section to section (`app/globals.css`, "The landing page's proportions"). Each
  row has the class `row-<the section's id>`, so a section can have a look of its own. On a phone every section is
  one column.

## Look

The tokens of colour, type and space are in `app/globals.css`, once for light and once for dark; the accent is the
blue of the app's icon. The theme follows the system until the reader picks light or dark with the button in the
header.

## Icons

Every icon is the app's own, made from the Mac app's 1024 px icon by `scripts/app-icons.swift` (cropped to the
rounded square, without the clear margin a macOS icon has):

```sh
swift scripts/app-icons.swift ../macos-app/QuicFiles/Assets.xcassets/AppIcon.appiconset/icon_512x512@2x.png .
```

| File | For |
|---|---|
| `app/favicon.ico` | 16, 32 and 48 px, for browsers that ask for `/favicon.ico` |
| `app/icon.png` | 512 px, the tab icon, and the large icon of the manifest |
| `app/apple-icon.png` | 180 px with the corners filled, the home screen of an iPhone or iPad |
| `public/icon-192.png` | the small icon of `app/manifest.ts`, the home screen of an Android phone |
| `public/logo.png` | 96 px, the icon in the header, shown at 32 px |
| `app/opengraph-image.png` | 1200 × 630, the picture a chat shows with a link to the site (`.alt.txt` beside it) |

Run it again when the app icon changes.

## Phones, tablets and desktops

The pages lay out at the screen's width, upright or on its side: one column with the menu button on a phone, the
sidebar beside the text from a tablet up, and the contents of the page beside it on a wide screen. The page reaches
under a phone's notch and rounded corners (`viewport-fit=cover`), and the gutter keeps the content clear of them
(`env(safe-area-inset-*)`). Every link in the header is a 44 px target. Code blocks and tables scroll on their own,
so no page is wider than the screen.
