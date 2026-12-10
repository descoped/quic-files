// Finds the downloads of the latest published release, so the download buttons (docs/install.md and the landing page)
// download the file itself. Runs before `next build` (and `next dev`) and writes generated/download.json, which
// lib/download.ts reads.
//
// The buttons link to the latest release's page on GitHub, with the platform after # (…/releases/latest#macos), which
// is what a button keeps when GitHub cannot be asked (offline, no release yet, or a release without that file). The
// Pages workflow builds again when a release is published.

import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

const repo = 'descoped/quic-files'
const file = join(import.meta.dirname, '..', 'generated', 'download.json')

// The file of each platform, as the release workflow names it (.github/workflows/release.yml); only a file attached
// to this repository's own release is used
const version = '[0-9][0-9A-Za-z.+-]*'
const base = String.raw`^https://github\.com/descoped/quic-files/releases/download/v${version}/QuicFiles-${version}`
// The Windows installer's name has no version, so that releases/latest/download/<name> is always the newest
const release = String.raw`^https://github\.com/descoped/quic-files/releases/download/v${version}/`
const platforms = {
  macos: new RegExp(String.raw`${base}\.dmg$`),
  'windows-x64': new RegExp(String.raw`${release}QuicFiles-windows-x64-Setup\.exe$`),
  // Ubuntu and Debian, then every other distribution
  'linux-amd64': new RegExp(String.raw`${base}-amd64\.deb$`),
  'linux-arm64': new RegExp(String.raw`${base}-arm64\.deb$`),
  'linux-flatpak-x86_64': new RegExp(String.raw`${base}-x86_64\.flatpak$`),
  'linux-flatpak-aarch64': new RegExp(String.raw`${base}-aarch64\.flatpak$`),
}

async function latestDownloads() {
  const headers = { Accept: 'application/vnd.github+json', 'User-Agent': 'quicfiles-site-build' }
  // In the workflow the job's own read-only token, against the API's rate limit
  if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`
  const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
    headers,
    signal: AbortSignal.timeout(15_000),
  })
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`)
  const release = await response.json()
  const urls = (release.assets ?? []).map((asset) => asset.browser_download_url).filter((url) => typeof url === 'string')
  return Object.fromEntries(
    Object.entries(platforms).map(([platform, pattern]) => [platform, urls.find((url) => pattern.test(url)) ?? null]),
  )
}

let downloads = {}
try {
  downloads = await latestDownloads()
  console.log(`download buttons: ${JSON.stringify(downloads)}`)
} catch (error) {
  console.warn(`download buttons: the latest release's page (${error.message})`)
}
await mkdir(join(file, '..'), { recursive: true })
await writeFile(file, `${JSON.stringify(downloads, null, 2)}\n`)
