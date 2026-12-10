import { readFile } from 'node:fs/promises'
import { join } from 'node:path'

/** Where a download button leads before the build knows the file: the latest release's page, the platform after # */
const latestRelease = 'https://github.com/descoped/quic-files/releases/latest'

// The file of each platform, as scripts/download-link.mjs accepts it
const version = '[0-9][0-9A-Za-z.+-]*'
const base = String.raw`^https://github\.com/descoped/quic-files/releases/download/v${version}/QuicFiles-${version}`
// The Windows installer's name has no version, so that releases/latest/download/<name> is always the newest
const release = String.raw`^https://github\.com/descoped/quic-files/releases/download/v${version}/`
const platforms: Record<string, RegExp> = {
  macos: new RegExp(String.raw`${base}\.dmg$`),
  'windows-x64': new RegExp(String.raw`${release}QuicFiles-windows-x64-Setup\.exe$`),
  // Ubuntu and Debian, then every other distribution
  'linux-amd64': new RegExp(String.raw`${base}-amd64\.deb$`),
  'linux-arm64': new RegExp(String.raw`${base}-arm64\.deb$`),
  'linux-flatpak-x86_64': new RegExp(String.raw`${base}-x86_64\.flatpak$`),
  'linux-flatpak-aarch64': new RegExp(String.raw`${base}-aarch64\.flatpak$`),
}

// generated/download.json, read once per build; without it (the script did not run) no button changes
let read: Promise<Record<string, unknown>> | undefined
const downloads = (): Promise<Record<string, unknown>> => {
  read ??= readFile(join(process.cwd(), 'generated', 'download.json'), 'utf8')
    .then((text) => JSON.parse(text) as Record<string, unknown>)
    .catch(() => ({}))
  return read
}

/**
 * A page's HTML with each download button (`…/releases/latest#<platform>`) pointed at that platform's file of the
 * latest release, as scripts/download-link.mjs found it before the build. A button without one keeps the release
 * page.
 */
export async function withDownloadLinks(html: string): Promise<string> {
  const found = await downloads()
  let out = html
  for (const [platform, pattern] of Object.entries(platforms)) {
    const url = found[platform]
    if (typeof url === 'string' && pattern.test(url)) {
      out = out.replaceAll(`href="${latestRelease}#${platform}"`, `href="${url}"`)
    }
  }
  return out
}
