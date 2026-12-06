import { defineKranthoConfig } from '@krantho/config'

const description =
  'A safe, privacy-first file exchange for Mac, Windows and Linux: directly to another QuicFiles on your network ' +
  'with nobody in between, or to anyone through an encrypted link that Cloudflare carries but cannot see inside.'

/**
 * The site of QuicFiles: a landing page and the documentation. The documentation pages are the markdown files in
 * ../docs, the same files GitHub shows in the repository. The Pages workflow sets KRANTHO_SITE_BASE_URL to the
 * address Pages serves the site at; its path is the path every page is served under.
 */
export default defineKranthoConfig({
  site: {
    domain: 'localhost',
    name: 'QuicFiles',
    description,
    language: 'en',
    baseUrl: 'http://localhost:3000',
  },
  // The folder whose git history dates each page
  paths: { contentDir: '../docs' },
  // The markdown files are the content: no database, every page written at build
  persistence: { provider: 'filesystem' },
  cache: { pages: 'none' },
  // The docs hold addresses such as name@example.com: no @field substitution
  content: { atNotation: false },
  // The structured data each page carries
  seo: {
    identity: 'SoftwareApplication',
    // What the site is about, with only what the repository says; on every page's graph
    site: {
      entities: [
        {
          '@type': 'SoftwareApplication',
          properties: {
            name: 'QuicFiles',
            description,
            applicationCategory: 'UtilitiesApplication',
            // macos-app/project.yml (deploymentTarget, ARCHS) and the release workflow's archives
            operatingSystem: 'macOS 26 or later on Apple silicon, Windows, Linux',
            license: 'https://www.apache.org/licenses/LICENSE-2.0',
            author: { '@type': 'Organization', name: 'Descoped', url: 'https://descoped.io' },
          },
        },
      ],
    },
    collections: { docs: ['TechArticle'] },
  },
})
