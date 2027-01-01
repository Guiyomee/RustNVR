// Desktop mode: the pages in windows, as on a computer's desktop (chosen in
// Paramètres → Interface, remembered by the browser, wide screens only).
//
// Each window is a frame (`<iframe>`) showing the interface itself at the
// address of its page: a page there has its own address, its own width (the
// layouts follow the window, not the screen) and its own unsaved changes.
// The desktop and its windows talk with the messages below, taken only from
// the same origin and from the frame expected.

import { useEffect, useRef, useState } from 'react'
import { useMediaQuery } from '../hooks/useUi'
import type { Notification } from '../state/liveStore'

const KEY = 'rustnvr.desktop'
const CHANGED = 'rustnvr:desktop'

/** Narrower screens (phones, tablets held upright) keep the usual interface. */
const WIDE = '(min-width: 1024px)'
/** Once shown, the desktop stays down to this width: its windows, and what is typed there, outlive a browser made smaller. */
const STILL_WIDE = '(min-width: 640px)'

/** Name of the frames of the desktop: how a page knows that it is in a window. */
export const FRAME_NAME = 'rustnvr-window-'

/** This page is shown in a window of the desktop. */
export const IN_WINDOW: boolean = window.parent !== window && window.name.startsWith(FRAME_NAME)

/** Address of the frame loaded in advance, which shows nothing until it is given a page. */
export const SPARE_PATH = '/fenetre'

/** Window → desktop. */
export type ToDesktop =
  /** The interface runs in the frame (maybe on the login page). */
  | { kind: 'loaded' }
  /** The page is shown and listens; `href` is its address. */
  | { kind: 'ready'; href: string }
  | { kind: 'moved'; href: string }
  /** A link leads to the page of another window. */
  | { kind: 'open'; to: string }
  | { kind: 'focus' }
  /** The answer to `close`: nothing unsaved, or the person accepted to lose it. */
  | { kind: 'closed' }
  | { kind: 'notify'; level: Notification['level']; message: string; camera: string | null }

/** Desktop → window. */
export type ToWindow = { kind: 'go'; to: string } | { kind: 'shown'; shown: boolean } | { kind: 'close' }

/**
 * The window a page belongs to: its path. Two addresses of one page
 * (`/playback?camera=…`) share a window; each camera has its own. Live and
 * Playback are the two tabs of the control center: one window. The old
 * addresses of the AI, backup and storage pages (`/settings?section=ai`, saved
 * desktops included) open their own windows.
 */
export function windowOf(href: string): string {
  const [path = '/', search = ''] = href.split('?')
  const page = path.length > 1 ? path.replace(/\/+$/, '') : '/'
  const section = page === '/settings' ? new URLSearchParams(search).get('section') : null
  if (section === 'ai' || section === 'backup' || section === 'storage') return `/${section}`
  return page === '/playback' ? '/' : page
}

/** Sends `message` to the desktop (from a window). */
export function tellDesktop(message: ToDesktop): void {
  if (IN_WINDOW) window.parent.postMessage({ rustnvr: message }, window.location.origin)
}

/** Sends `message` to the page of `frame` (from the desktop). */
export function tellWindow(frame: HTMLIFrameElement | null | undefined, message: ToWindow): void {
  frame?.contentWindow?.postMessage({ rustnvr: message }, window.location.origin)
}

/** The message of `e`, when it comes from this interface. */
export function readMessage<T>(e: MessageEvent): T | null {
  if (e.origin !== window.location.origin) return null
  const data = e.data as { rustnvr?: T } | null
  return typeof data === 'object' && data !== null && data.rustnvr ? data.rustnvr : null
}

function stored(): boolean {
  try {
    return window.localStorage.getItem(KEY) === '1'
  } catch {
    return false
  }
}

/** Whether the desktop is chosen; follows a change made in a window or another tab. */
export function useDesktopChoice(): [boolean, (on: boolean) => void] {
  const [on, setOn] = useState(stored)
  useEffect(() => {
    const update = () => setOn(stored())
    window.addEventListener('storage', update)
    window.addEventListener(CHANGED, update)
    return () => {
      window.removeEventListener('storage', update)
      window.removeEventListener(CHANGED, update)
    }
  }, [])
  return [
    on,
    (next) => {
      try {
        window.localStorage.setItem(KEY, next ? '1' : '0')
      } catch {
        // Storage refused: the usual interface stays.
      }
      window.dispatchEvent(new Event(CHANGED))
    },
  ]
}

/** Whether the desktop is shown: chosen, on a screen wide enough. */
export function useDesktop(): boolean {
  const [chosen] = useDesktopChoice()
  const wide = useMediaQuery(WIDE)
  const still = useMediaQuery(STILL_WIDE)
  const shown = useRef(false)
  shown.current = chosen && (wide || (shown.current && still))
  return shown.current
}
