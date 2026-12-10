import type { Metadata } from 'next'
import Link from 'next/link'
import { Fragment } from 'react'
import { notFound } from 'next/navigation'
import { getCMSContent, resolveSeoContent, SeoJsonLd } from '@krantho/ui-react/server'
import { collections } from '../krantho.collections'
import { CodeCopy } from '../components/code-copy'
import { SectionHash } from '../components/section-hash'
import { withDownloadLinks } from '../lib/download'
import { highlightCode } from '../lib/html'
import { site } from '../lib/krantho'

export async function generateMetadata(): Promise<Metadata> {
  const seo = await resolveSeoContent('landing', 'home')
  return {
    title: { absolute: seo.title },
    description: seo.description,
    alternates: { canonical: '/' },
    openGraph: { title: seo.title, description: seo.description, url: '/', siteName: 'QuicFiles', type: 'website' },
  }
}

const idOf = (name: string): string => name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')

/** The section whose picture stands beside the hero, rather than in a row of its own */
const heroPicture = 'In the app'

/**
 * A section's HTML cut in two: its text, and what stands beside it: its code blocks (as `highlightCode` makes them)
 * and its pictures (as krantho makes them, a `<picture>` alone in a paragraph)
 */
function codeOf(html: string): { text: string; code: string } {
  const blocks =
    html.match(/<div class="code-block[^"]*">[\s\S]*?<\/pre><\/div>|<p><picture>[\s\S]*?<\/picture><\/p>/g) ?? []
  let text = html
  for (const block of blocks) text = text.replace(block, '')
  return { text, code: blocks.join('') }
}

/** A section's HTML cut at its `###` headings: the text before the first, and a column for each */
function columnsOf(html: string): { intro: string; columns: { title: string; html: string }[] } {
  const parts = html.split(/(?=<h3[\s>])/)
  const intro = parts[0]?.startsWith('<h3') ? '' : (parts.shift() ?? '')
  const columns = parts.map((part) => {
    const [, title = '', body = ''] = /^<h3[^>]*>([\s\S]*?)<\/h3>([\s\S]*)$/.exec(part) ?? []
    return { title, html: body }
  })
  return { intro, columns }
}

/** Sections shown side by side in one row, half and half: the first names the second */
const pairOf: Record<string, string> = {
  'What it is for': 'What it is not',
}

/** A section's heading and its text */
function Part({ name, html, children }: Readonly<{ name: string; html: string; children?: React.ReactNode }>): React.ReactElement {
  return (
    <div className="row-part">
      <h2 id={idOf(name)}>{name}</h2>
      {html.trim() && <div className="prose" dangerouslySetInnerHTML={{ __html: html }} />}
      {children}
    </div>
  )
}

/**
 * The landing page: the hero from the fields of landing/home, then the sections of the section contract
 * (`collections.landing.sections`), in that order, each a row of one of three kinds (globals.css, "The landing
 * page"):
 *
 * - 40/60: a section's heading and text, beside its code; a section without code is its text alone;
 * - 50/50: two sections of a pair, side by side;
 * - thirds: a section whose `###` headings are columns, under its heading and text.
 *
 * A section the document lacks is left out. krantho has given a link to a page of the site (`/docs/...`) the path the
 * site is served under.
 */
export default async function Home(): Promise<React.ReactElement> {
  const doc = await site.loader.getPublished({ collection: 'landing', slug: 'home' })
  if (!doc) notFound()
  const f = doc.fields as Record<string, string>
  const { sections: raw } = await getCMSContent('landing', 'home')
  // The code blocks coloured as on the documentation pages, and the download buttons pointed at the latest release
  const sections = Object.fromEntries(
    await Promise.all(
      Object.entries(raw).map(async ([name, html]) => [name, await highlightCode(await withDownloadLinks(html))] as const),
    ),
  )
  // A second section of a pair is shown in the row of the first, when the document has the first
  const shownWithFirst = new Set(
    Object.entries(pairOf)
      .filter(([first]) => sections[first])
      .map(([, second]) => second),
  )
  const row = (name: string): React.ReactElement => {
    const html = sections[name] ?? ''
    const second = pairOf[name]
    if (second && sections[second]) {
      return (
        <section key={name} className={`row row-halves row-${idOf(name)}`}>
          <Part name={name} html={html} />
          <Part name={second} html={sections[second] ?? ''} />
        </section>
      )
    }
    const { intro, columns } = columnsOf(html)
    if (columns.length > 0) {
      return (
        <section
          key={name}
          className={`row row-thirds row-${idOf(name)}${columns.length === 4 ? ' row-quarters' : ''}`}
        >
          <Part name={name} html={intro} />
          {columns.map((column) => (
            <div key={column.title} className="row-column">
              <h3 dangerouslySetInnerHTML={{ __html: column.title }} />
              <div className="prose" dangerouslySetInnerHTML={{ __html: column.html }} />
            </div>
          ))}
        </section>
      )
    }
    const { text, code } = codeOf(html)
    if (!code) {
      return (
        <section key={name} className={`row row-${idOf(name)}`}>
          <Part name={name} html={text} />
        </section>
      )
    }
    return (
      <section key={name} className={`row row-wide row-${idOf(name)}`}>
        <Part name={name} html={text} />
        <div className="row-side">
          <div className="prose" dangerouslySetInnerHTML={{ __html: code }} />
        </div>
      </section>
    )
  }
  return (
    <main className="landing">
      <SeoJsonLd collection="landing" slug="home" />
      <section className={sections[heroPicture] ? 'row hero hero-pictured' : 'row hero'}>
        <div className="row-part">
          <p className="eyebrow">{f.eyebrow}</p>
          {/* Each sentence kept whole: the headline wraps between sentences, never inside one */}
          <h1>
            {(f.headline ?? '').split(/(?<=\.)\s+/).map((sentence, i) => (
              // The space goes between the sentences: inside one, at the start of a line, it would be dropped
              <Fragment key={sentence}>
                {i > 0 && ' '}
                <span className="sentence">{sentence}</span>
              </Fragment>
            ))}
          </h1>
          <p className="subline">{f.subline}</p>
          <p className="actions">
            <Link className="button primary" href={f['primary-href']}>
              {f['primary-label']}
            </Link>
            <Link className="button" href={f['secondary-href']}>
              {f['secondary-label']}
            </Link>
          </p>
        </div>
        {sections[heroPicture] && (
          <div className="hero-picture prose" dangerouslySetInnerHTML={{ __html: sections[heroPicture] }} />
        )}
      </section>
      {(collections.landing.sections ?? [])
        .filter((name) => name !== heroPicture && sections[name] && !shownWithFirst.has(name))
        .map(row)}
      <CodeCopy />
      <SectionHash selector="main h2[id]" />
    </main>
  )
}
