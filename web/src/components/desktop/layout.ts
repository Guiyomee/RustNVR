// Geometry of the desktop's windows, and their memory between visits.

import { DEMO_SITE } from '../../lib/build'
import { windowOf } from '../../lib/desktop'

export interface Rect {
  x: number
  y: number
  w: number
  h: number
}

export interface Area {
  w: number
  h: number
}

/** Where a window sticks: the whole desktop, a half or a quarter. */
export type Snap = 'max' | 'left' | 'right' | 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right'
const SNAPS: readonly string[] = ['max', 'left', 'right', 'top-left', 'top-right', 'bottom-left', 'bottom-right'] satisfies Snap[]

export interface Win {
  /** Its frame; never changes, so that the page is not loaded again. */
  id: number
  /** The page it belongs to (`windowOf`): one window for each. */
  app: string
  href: string
  /** Place when it does not stick to an edge. */
  rect: Rect
  snap: Snap | null
  min: boolean
  z: number
}

export const MIN_W = 360
export const MIN_H = 240
/** Height of a title bar (also in Window.tsx: h-10). */
const BAR = 40
/** Always left within reach at the edges. */
const REACH = 120
const EDGE = 12

/** `r` kept reachable in `area`. */
export function fit(r: Rect, area: Area): Rect {
  const w = Math.max(Math.min(r.w, area.w), Math.min(MIN_W, area.w))
  const h = Math.max(Math.min(r.h, area.h), Math.min(MIN_H, area.h))
  return {
    w,
    h,
    x: Math.min(Math.max(r.x, REACH - w), Math.max(area.w - REACH, 0)),
    y: Math.min(Math.max(r.y, 0), Math.max(area.h - BAR, 0)),
  }
}

export function snapRect(snap: Snap, area: Area): Rect {
  if (snap === 'max') return { x: 0, y: 0, w: area.w, h: area.h }
  const w = Math.floor(area.w / 2)
  const h = Math.floor(area.h / 2)
  const right = snap.endsWith('right')
  const quarter = snap.includes('-')
  const bottom = snap.startsWith('bottom')
  return { x: right ? w : 0, y: bottom ? h : 0, w: right ? area.w - w : w, h: !quarter ? area.h : bottom ? area.h - h : h }
}

export const rectOf = (w: Win, area: Area): Rect => (w.snap ? snapRect(w.snap, area) : fit(w.rect, area))

/** Where a window dropped with the pointer at (`x`, `y`) would stick. */
export function snapAt(x: number, y: number, area: Area): Snap | null {
  const side = x <= EDGE ? 'left' : x >= area.w - EDGE ? 'right' : null
  if (side) return y < area.h / 5 ? `top-${side}` : y > (area.h * 4) / 5 ? `bottom-${side}` : side
  return y <= 2 ? 'max' : null
}

const SIZES: Record<string, [number, number]> = {
  '/': [1180, 760],
  '/ai': [1120, 740],
  '/backup': [1000, 760],
  '/settings': [1120, 740],
  '/mur': [1040, 620],
  '/storage': [900, 640],
  '/about': [820, 620],
}

/** First place of the window of `app`, the `n`th one open. */
export function firstRect(app: string, n: number, area: Area): Rect {
  const [w, h] = SIZES[app] ?? [1000, 700]
  const step = (n % 8) * 30
  // Beside the icons when there is room.
  const left = area.w > 1200 ? 250 : 24
  const width = Math.min(w, area.w - left - 24)
  const height = Math.min(h, area.h - 32)
  return { x: Math.min(left + step, area.w - width), y: Math.min(16 + step, area.h - height), w: width, h: height }
}

const KEY = `rustnvr.desktop.windows${DEMO_SITE ? '.demo' : ''}`

interface Memory {
  open: Omit<Win, 'id'>[]
  /** Last place of each page's window, closed ones included. */
  places: Record<string, { rect: Rect; snap: Snap | null }>
}

const isRect = (r: unknown): r is Rect => typeof r === 'object' && r !== null && ['x', 'y', 'w', 'h'].every((k) => Number.isFinite((r as Record<string, unknown>)[k]))
const isSnap = (s: unknown): s is Snap | null => s === null || (typeof s === 'string' && SNAPS.includes(s))
/** An address of the interface, never of another site (`//…`). */
export const isHref = (h: unknown): h is string => typeof h === 'string' && /^\/(?![/\\])/.test(h)

export function loadMemory(): Memory {
  const memory: Memory = { open: [], places: {} }
  try {
    const s = JSON.parse(window.localStorage.getItem(KEY) ?? '{}') as Partial<Record<keyof Memory, unknown>>
    for (const w of Array.isArray(s.open) ? (s.open as Partial<Win>[]) : []) {
      if (!isHref(w?.href) || !isRect(w.rect) || !isSnap(w.snap) || memory.open.some((o) => o.app === windowOf(w.href ?? ''))) continue
      memory.open.push({ app: windowOf(w.href), href: w.href, rect: w.rect, snap: w.snap, min: w.min === true, z: Number(w.z) || 0 })
    }
    for (const [app, p] of Object.entries((s.places ?? {}) as Memory['places'])) {
      if (isRect(p?.rect) && isSnap(p.snap)) memory.places[app] = { rect: p.rect, snap: p.snap }
    }
  } catch {
    // Unreadable: an empty desktop.
  }
  return memory
}

export function saveMemory(memory: Memory): void {
  try {
    window.localStorage.setItem(KEY, JSON.stringify(memory))
  } catch {
    // Kept until the page is closed.
  }
}
