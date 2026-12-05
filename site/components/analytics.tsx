'use client'

import { init } from '@plausible-analytics/tracker'
import { useEffect } from 'react'

// Where a visit is counted, and nowhere else. Still the old address on purpose: the site is at quicfiles.app now, and
// one relay serves one registrable domain, so quicfiles.app counts nothing until it has a relay of its own (Ove's
// approval, from aws-platform). Then set DOMAIN to 'quicfiles.app' and ENDPOINT to that relay.
const DOMAIN = 'quicfiles.descoped.io'

// Events go to Descoped's own relay
const ENDPOINT = 'https://e.descoped.io/e'

let started = false

/**
 * Counts page views, without cookies. It is part of the site's own script and starts only at the published address,
 * so a local build is not counted.
 */
export function Analytics(): null {
  useEffect(() => {
    // init() throws when called twice, and effects run twice in development
    if (started || window.location.hostname !== DOMAIN) return
    started = true
    init({ domain: DOMAIN, endpoint: ENDPOINT, bindToWindow: false })
  }, [])

  return null
}
