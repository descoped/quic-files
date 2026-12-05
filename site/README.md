# The site of QuicFiles

The site that GitHub Pages serves at <https://quicfiles.descoped.io/>: a landing page, and the documentation in
`../docs` as pages. It is a static site made with [krantho](https://krantho.com) and Next.js; nothing of it runs on a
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
| `/` | `content/landing/home.md`: the hero is its front matter, and each `##` section of the body is a row of the page, in the order the collection's section contract gives (`krantho.collections.ts`). A section's text stands beside its code blocks; the `###` headings of a section are its columns; "What it is for" and "What it is not" share a row |
| `/docs/` | `../docs/README.md` |
| `/docs/<name>/` | `../docs/<name>.md` |

Every page in `docs/` starts with front matter: `title` (the name in the sidebar and the browser tab), `description`
(the page's description for search engines, `llms.txt` and the sitemap) and `order` (its place in the sidebar). The
`# Title` of the file is the heading of the page.

## What the site adds to the Markdown

- A link to another file of `docs/` (`direct.md#contacts-pair-once-then-no-transfer-keys`) becomes that page's
  address. krantho does this.
- A link to a file outside `docs/` (source code, a workflow) leads to the file on GitHub, as it does when the page is
  read there (`lib/html.ts`).
- Every heading gets the id GitHub gives it (`lib/html.ts`, with `github-slugger`), so a link to a section leads to
  the same place on the site as on GitHub. The `##` and `###` headings are the page's contents, beside it.
- Every code block is coloured by its language when the site is built, with Shiki in GitHub's light and dark themes,
  and has a button that copies it (`components/code-copy.tsx`); of a `console` block it copies the commands only. On
  the landing page, a comment `<!-- label: ... -->` before a block names it.
- **Download buttons.** A link to `https://github.com/descoped/quic-files/releases/latest#<platform>` (`macos`,
  `windows-x64`, `linux-x86_64`, `linux-arm64`) with the class `download-button` is a button. Before the build,
  `scripts/download-link.mjs` asks GitHub for the latest published release and writes the file of each platform to
  `generated/download.json`; `lib/download.ts` then points each button at its file. Without a release, or offline, a
  button leads to the release page.
- **Pictures.** A picture is put in `../docs/images/` and linked as `images/<name>.png`, so it shows on GitHub too.
  Before the build `scripts/copy-images.mjs` copies them to `public/images/`, and krantho's `prepareImages`
  (`next.config.ts`, with sharp) writes AVIF and WebP copies to `public/_krantho/images/`, which the pages show as a
  `<picture>`; the Pages workflow keeps the copies in the Actions cache. Pictures show example data only, never
  anyone's own files.

## Look

The tokens of colour, type and space are in `app/globals.css`, once for light and once for dark; the accent is the
blue of the app's icon. The theme follows the system until the reader picks light or dark with the button in the
header. The mark in the header is Descoped's, `|>o|`, drawn as shapes in `components/brand.tsx`; the tab icon
(`app/icon.png`, `app/apple-icon.png`) is the app's.
