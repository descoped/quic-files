import type { MetadataRoute } from 'next'
import { site } from '../lib/krantho'

// Written once at build time (the site is static)
export const dynamic = 'force-static'

/**
 * /manifest.webmanifest: the name, colours and icons a phone uses when the site is added to its home screen (Android;
 * an iPhone or iPad reads app/apple-icon.png). It opens in the browser, as a site, not as an app of its own.
 */
export default function manifest(): MetadataRoute.Manifest {
  const { name, description } = site.config.site
  return {
    name,
    short_name: name,
    description,
    start_url: '/',
    scope: '/',
    display: 'browser',
    background_color: '#fafbf9',
    theme_color: '#1d5bd6',
    icons: [
      { src: '/icon-192.png', sizes: '192x192', type: 'image/png' },
      { src: '/icon.png', sizes: '512x512', type: 'image/png' },
    ],
  }
}
