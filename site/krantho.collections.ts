import { join } from 'node:path'
import { defineCollection, defineDocumentArchetype } from '@krantho/schema'
import { z } from 'zod'

// The documentation is the markdown in the repository's docs/ folder, the same files GitHub shows; README.md is the
// documentation's home page. A collection reads one folder, so a folder added under docs/ becomes a collection of its
// own. Each path ends in a slash: every page is a folder in the static output.
const fields = z.object({
  title: z.string(),
  description: z.string(),
  order: z.number().describe("The page's place in the sidebar").optional(),
})

const docsCollection = (name: string, folder: string, path: string, indexFile?: string) =>
  defineCollection({
    name,
    source: 'filesystem',
    directory: join(process.cwd(), '..', 'docs', folder),
    ...(indexFile ? { indexFile } : {}),
    path,
    archetype: defineDocumentArchetype({ id: `site/${name}`, label: name, fields }),
  })

const docs = docsCollection('docs', '', '/docs/:slug/', 'README.md')

// The landing page, one document (home), rendered at /: its fields are the hero, and the `##` sections of its body
// the rows below it, in the order of the section contract. The `###` headings of a section are its columns.
const landing = defineCollection({
  name: 'landing',
  source: 'filesystem',
  directory: join(process.cwd(), 'content', 'landing'),
  path: '/',
  // Few on purpose: the page says what QuicFiles is for and lets the documentation explain the rest
  // 'In the app' is the picture beside the hero, not a row of its own (app/page.tsx)
  sections: [
    'In the app',
    'Download',
    'Send a file in three steps',
    'What is a sealed link?',
    'Check it is really them',
    'Your files stay yours',
    'Always at hand',
    'Near or far',
  ],
  archetype: defineDocumentArchetype({
    id: 'site/landing',
    label: 'Landing',
    fields: z.object({
      title: z.string(),
      description: z.string(),
      eyebrow: z.string(),
      headline: z.string(),
      subline: z.string(),
      'primary-label': z.string(),
      'primary-href': z.string(),
      'secondary-label': z.string(),
      'secondary-href': z.string(),
    }),
  }),
})

export const collections = { docs, landing }
