// Minimal client-side router (History API), to avoid a routing dependency.
// The Axum server answers unknown non-API paths with index.html.

import { useSyncExternalStore, type AnchorHTMLAttributes, type MouseEvent, type ReactNode } from 'react'
import { BASE_PATH } from './build'
import { IN_WINDOW } from './desktop'
import { leave } from './unsaved'

const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  window.addEventListener('popstate', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('popstate', listener)
  }
}

/** The page's path in the interface (without the base path of the demo site). */
function snapshot(): string {
  let path = window.location.pathname
  if (BASE_PATH && path.startsWith(BASE_PATH)) path = path.slice(BASE_PATH.length) || '/'
  return path + window.location.search
}

/**
 * Desktop mode: takes the links that open a window instead of replacing the
 * page; answers false for those that stay in the page.
 */
let opener: ((to: string) => boolean) | null = null

export function setOpener(open: ((to: string) => boolean) | null): void {
  opener = open
}

/** Goes to `to`, after asking when a form holds unsaved changes. */
export function navigate(to: string, opts: { replace?: boolean } = {}): void {
  if (!opts.replace && opener?.(to)) return
  if (to === snapshot()) return
  leave(() => {
    // The windows of the desktop share one history: they add nothing to it.
    if (opts.replace || IN_WINDOW) window.history.replaceState(null, '', BASE_PATH + to)
    else window.history.pushState(null, '', BASE_PATH + to)
    listeners.forEach((l) => l())
    if (!opts.replace) window.scrollTo(0, 0)
  })
}

export interface Location {
  path: string
  query: URLSearchParams
}

export function useLocation(): Location {
  const href = useSyncExternalStore(subscribe, snapshot)
  const [path = '/', search = ''] = href.split('?')
  return { path, query: new URLSearchParams(search) }
}

/** Matches `/cameras/:id` style patterns; returns the parameters or null. */
export function matchPath(pattern: string, path: string): Record<string, string> | null {
  const p = pattern.split('/').filter(Boolean)
  const s = path.split('/').filter(Boolean)
  if (p.length !== s.length) return null
  const params: Record<string, string> = {}
  for (let i = 0; i < p.length; i++) {
    const part = p[i] ?? ''
    const seg = s[i] ?? ''
    if (part.startsWith(':')) params[part.slice(1)] = decodeURIComponent(seg)
    else if (part !== seg) return null
  }
  return params
}

type LinkProps = AnchorHTMLAttributes<HTMLAnchorElement> & { to: string; children: ReactNode }

export function Link({ to, onClick, children, ...rest }: LinkProps) {
  const handle = (e: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(e)
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
    e.preventDefault()
    navigate(to)
  }
  return (
    <a href={BASE_PATH + to} onClick={handle} {...rest}>
      {children}
    </a>
  )
}
