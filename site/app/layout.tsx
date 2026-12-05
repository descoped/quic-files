import type { Metadata, Viewport } from 'next'
import Link from 'next/link'
import { Analytics } from '../components/analytics'
import { GitHubLink, Logo } from '../components/brand'
import { MenuButton } from '../components/menu-button'
import { NavLink } from '../components/nav-link'
import { ThemeSwitch, themeScript } from '../components/theme-switch'
import { docLinks, site } from '../lib/krantho'
import './globals.css'

const { name, description, baseUrl } = site.config.site

export const metadata: Metadata = {
  // Absolute URLs (canonical, Open Graph) start at the site's address, path included
  metadataBase: new URL(`${baseUrl.replace(/\/$/, '')}/`),
  title: { default: name, template: `%s — ${name}` },
  description,
  // The name under the icon on an iPhone's or iPad's home screen (the icon is app/apple-icon.png)
  appleWebApp: { title: name },
  // A link to the site shows app/opengraph-image.png large
  twitter: { card: 'summary_large_image' },
}

// A phone or tablet lays the page out at its own width, upright or on its side; its browser bars take the page's
// background, light or dark. viewport-fit=cover lets the page reach under a phone's rounded corners and notch on its
// side, and the header, the content and the footer keep clear of them (env(safe-area-inset-*), app/globals.css).
export const viewport: Viewport = {
  width: 'device-width',
  initialScale: 1,
  viewportFit: 'cover',
  themeColor: [
    { media: '(prefers-color-scheme: light)', color: '#fafbf9' },
    { media: '(prefers-color-scheme: dark)', color: '#0f1417' },
  ],
}

export default async function RootLayout({ children }: { children: React.ReactNode }): Promise<React.ReactElement> {
  const links = await docLinks()
  return (
    // The theme script sets data-theme before React hydrates, so the attribute differs from the server's HTML
    <html lang="en" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: themeScript }} />
      </head>
      <body>
        <a className="skip" href="#content">
          Skip to the content
        </a>
        <header className="site-header">
          <div className="site-header-inner">
            <Link href="/" className="site-name" aria-label={`${name}, home`}>
              <Logo />
            </Link>
            <nav id="header-nav" className="header-nav" aria-label="Site">
              <Link href="/docs/install/">Download</Link>
              <Link href="/docs/">Documentation</Link>
            </nav>
            <div className="header-actions">
              <ThemeSwitch />
              <GitHubLink />
              <MenuButton />
            </div>
          </div>
        </header>
        {/* The menu of a phone, the same on every page: the downloads, every page of the documentation and GitHub,
            over the page and under the header (the menu button opens it; globals.css, "The menu of a phone") */}
        <nav id="mobile-menu" className="mobile-menu" aria-label="Menu">
          <ul>
            <li>
              {/* A plain link, as in the header: the install page is marked as the current page in the list below */}
              <Link href="/docs/install/">Download</Link>
            </li>
          </ul>
          <h2>Documentation</h2>
          <ul>
            {links.map((link) => (
              <li key={link.href}>
                <NavLink href={link.href}>{link.title}</NavLink>
              </li>
            ))}
          </ul>
          <ul>
            <li>
              <a href="https://github.com/descoped/quic-files">QuicFiles on GitHub</a>
            </li>
          </ul>
        </nav>
        <div id="content" tabIndex={-1}>
          {children}
        </div>
        <footer className="site-footer">
          <div className="site-footer-inner">
            <span>
              A <a href="https://descoped.io/">Descoped</a> product · © 2026 ·{' '}
              <a href="https://github.com/descoped/quic-files/blob/main/LICENSE">MIT License</a> ·{' '}
              <Link href="/docs/acceptable-use/">Acceptable use</Link>
            </span>
            <span>
              Built with <a href="https://krantho.com">Krantho</a>
            </span>
          </div>
        </footer>
        <Analytics />
      </body>
    </html>
  )
}
