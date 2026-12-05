'use client'

import { usePathname } from 'next/navigation'
import { useEffect, useRef, useState } from 'react'

/** The width up to which the header has the menu button instead of its links (globals.css) */
const narrow = '(max-width: 48rem)'

/**
 * The menu button of a phone or a narrow window: opens and closes the menu (`#mobile-menu`: the downloads, every
 * page of the documentation and GitHub), which covers the page under the header, by the `menu-open` class on the
 * root element. While it is open the page behind does not scroll, on iOS and Android as on a desktop, and is inert:
 * Tab and a screen reader reach only the header and the menu.
 *
 * A link in the menu closes it, also one to this page; one opened in a new tab (a modifier or middle click) does not.
 * Escape closes it and gives the focus back to the button. A new page, or a window grown past the narrow width (a
 * tablet or phone turned on its side), closes it too.
 */
export function MenuButton(): React.ReactElement {
  const [open, setOpen] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  const pathname = usePathname()

  // A new page: the menu has done its work
  useEffect(() => {
    setOpen(false)
  }, [pathname])

  useEffect(() => {
    document.documentElement.classList.toggle('menu-open', open)
    for (const behind of document.querySelectorAll('#content, .site-footer')) behind.toggleAttribute('inert', open)
    if (!open) return
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        setOpen(false)
        button.current?.focus()
      }
    }
    const onClick = (event: MouseEvent): void => {
      const newTab = event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey
      if (!newTab && event.target instanceof Element && event.target.closest('.mobile-menu a')) setOpen(false)
    }
    const phone = window.matchMedia(narrow)
    const onWidth = (): void => {
      if (!phone.matches) setOpen(false)
    }
    document.addEventListener('keydown', onKey)
    document.addEventListener('click', onClick)
    phone.addEventListener('change', onWidth)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('click', onClick)
      phone.removeEventListener('change', onWidth)
    }
  }, [open])

  return (
    <button
      ref={button}
      type="button"
      className="menu-button"
      aria-controls="mobile-menu"
      aria-expanded={open}
      aria-label={open ? 'Close the menu' : 'Open the menu'}
      onClick={() => setOpen((value) => !value)}
    >
      <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
        {open ? <path d="M6 6l12 12M18 6L6 18" /> : <path d="M4 7h16M4 12h16M4 17h16" />}
      </svg>
    </button>
  )
}
