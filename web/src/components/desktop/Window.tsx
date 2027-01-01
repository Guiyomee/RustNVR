// One window of the desktop. While it is moved or resized its element is
// changed directly, once per picture drawn, and React only learns the final
// place: neither the desktop nor the page inside is rendered again.

import { Maximize2, Minimize2, Minus, X } from 'lucide-react'
import { memo, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { flushSync } from 'react-dom'
import { BASE_PATH } from '../../lib/build'
import { FRAME_NAME, SPARE_PATH } from '../../lib/desktop'
import { t } from '../../lib/i18n'
import { LoadingState } from '../ui/States'
import { AppTile } from './AppTile'
import { MIN_H, MIN_W, fit, rectOf, snapAt, type Area, type Rect, type Snap, type Win } from './layout'

export interface WindowActions {
  frame: (id: number, el: HTMLIFrameElement | null) => void
  focus: (id: number) => void
  close: (id: number) => void
  change: (id: number, patch: Partial<Win>) => void
  /** Shows where the window would stick if it were dropped now. */
  preview: (snap: Snap | null) => void
}

interface Props {
  id: number
  /** `null`: the frame loaded in advance, kept out of sight. */
  win: Win | null
  title: string
  area: Area
  active: boolean
  /** The interface answered from the frame. */
  loaded: boolean
  actions: WindowActions
}

type Edge = 'n' | 's' | 'e' | 'w' | 'ne' | 'nw' | 'se' | 'sw'
const EDGES: [Edge, string][] = [
  ['n', 'top-0 inset-x-3 h-1.5 cursor-ns-resize'],
  ['s', 'bottom-0 inset-x-3 h-1.5 cursor-ns-resize'],
  ['e', 'right-0 inset-y-3 w-1.5 cursor-ew-resize'],
  ['w', 'left-0 inset-y-3 w-1.5 cursor-ew-resize'],
  ['ne', 'top-0 right-0 size-3 cursor-nesw-resize'],
  ['nw', 'top-0 left-0 size-3 cursor-nwse-resize'],
  ['se', 'bottom-0 right-0 size-3 cursor-nwse-resize'],
  ['sw', 'bottom-0 left-0 size-3 cursor-nesw-resize'],
]

/** Without an answer this long, the frame is said to be refused. */
const SILENT_AFTER_MS = 15_000

function resized(r: Rect, edge: Edge, dx: number, dy: number, area: Area): Rect {
  const out = { ...r }
  if (edge.includes('e')) out.w = Math.min(Math.max(r.w + dx, MIN_W), area.w - Math.max(r.x, 0))
  if (edge.includes('s')) out.h = Math.min(Math.max(r.h + dy, MIN_H), area.h - r.y)
  if (edge.includes('w')) {
    out.x = Math.min(Math.max(r.x + dx, 0), r.x + r.w - MIN_W)
    out.w = r.x + r.w - out.x
  }
  if (edge.includes('n')) {
    out.y = Math.min(Math.max(r.y + dy, 0), r.y + r.h - MIN_H)
    out.h = r.y + r.h - out.y
  }
  return fit(out, area)
}

export const DesktopWindow = memo(function DesktopWindow({ id, win, title, area, active, loaded, actions }: Props) {
  const root = useRef<HTMLDivElement>(null)
  // The address at which the frame starts; later ones are sent to its page.
  const [src] = useState(() => BASE_PATH + (win?.href ?? SPARE_PATH))
  const [silent, setSilent] = useState(false)
  useEffect(() => {
    if (loaded) return
    const timer = window.setTimeout(() => setSilent(true), SILENT_AFTER_MS)
    return () => window.clearTimeout(timer)
  }, [loaded])

  const rect = win ? rectOf(win, area) : { x: 0, y: 0, w: Math.min(1000, area.w), h: Math.min(700, area.h) }

  /** Follows the pointer until it is released; `edge` null moves the window. */
  const drag = (e: ReactPointerEvent<HTMLElement>, edge: Edge | null) => {
    const el = root.current
    if (!win || !el || e.button !== 0 || (e.target as HTMLElement).closest('button')) return
    const handle = e.currentTarget
    handle.setPointerCapture(e.pointerId)
    const origin = el.offsetParent?.getBoundingClientRect() ?? new DOMRect()
    const from = { x: e.clientX, y: e.clientY }
    let start = rect
    let now = rect
    let snap: Snap | null = null
    let moving = false
    let frame = 0
    let last = from

    const draw = () => {
      frame = 0
      const dx = last.x - from.x
      const dy = last.y - from.y
      if (edge) {
        now = resized(start, edge, dx, dy, area)
        Object.assign(el.style, { left: `${now.x}px`, top: `${now.y}px`, width: `${now.w}px`, height: `${now.h}px` })
        return
      }
      now = fit({ ...start, x: start.x + dx, y: start.y + dy }, area)
      el.style.transform = `translate3d(${now.x - start.x}px, ${now.y - start.y}px, 0)`
      const next = snapAt(last.x - origin.left, last.y - origin.top, area)
      if (next !== snap) {
        snap = next
        actions.preview(snap)
      }
    }
    const move = (ev: PointerEvent) => {
      last = { x: ev.clientX, y: ev.clientY }
      if (!moving) {
        if (Math.hypot(last.x - from.x, last.y - from.y) < 4) return
        moving = true
        // Frames would take the pointer, and select text, on its way.
        document.documentElement.classList.add('desktop-dragging')
        if (win.snap) {
          // Pulled off an edge: its own size again, still under the pointer.
          if (!edge) {
            const own = fit(win.rect, area)
            const share = (from.x - origin.left - rect.x) / rect.w
            start = { ...own, x: from.x - origin.left - own.w * share, y: rect.y }
          }
          flushSync(() => actions.change(id, { rect: start, snap: null }))
        }
      }
      frame ||= requestAnimationFrame(draw)
    }
    const end = () => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
      if (!moving) return
      if (frame) {
        cancelAnimationFrame(frame)
        draw()
      }
      document.documentElement.classList.remove('desktop-dragging')
      actions.preview(null)
      // Stuck to an edge, it keeps the place it had for when it leaves it.
      flushSync(() => actions.change(id, snap ? { snap } : { rect: now, snap: null }))
      el.style.transform = ''
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  const shown = win !== null && !win.min
  const max = win?.snap === 'max'
  const toggleMax = () => actions.change(id, { snap: max ? null : 'max' })
  const button = 'inline-flex size-8 items-center justify-center rounded-md text-muted hover:bg-line/60 hover:text-fg'
  return (
    <section
      ref={root}
      aria-label={win ? title : undefined}
      aria-hidden={!shown}
      inert={!shown}
      className={`absolute flex flex-col overflow-hidden border bg-bg shadow-2xl shadow-black/50 ${max ? '' : 'rounded-(--radius-card)'} ${active ? 'border-accent/60' : 'border-line'}`}
      // Hidden, not removed: a frame taken out of the page would load again.
      style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h, zIndex: win?.z ?? 0, visibility: shown ? 'visible' : 'hidden' }}
      onPointerDownCapture={() => win && actions.focus(id)}
    >
      <header
        className={`flex h-10 shrink-0 touch-none items-center gap-2 border-b border-line pr-1 pl-2.5 select-none ${active ? 'bg-card' : 'bg-bg-2'}`}
        onPointerDown={(e) => drag(e, null)}
        onDoubleClick={(e) => !(e.target as HTMLElement).closest('button') && toggleMax()}
      >
        {win && <AppTile app={win.app} size="sm" />}
        <h2 className={`min-w-0 flex-1 truncate text-sm font-semibold ${active ? '' : 'text-muted'}`}>{title}</h2>
        <button type="button" className={button} aria-label={t('desktop.minimize')} title={t('desktop.minimize')} onClick={() => actions.change(id, { min: true })}>
          <Minus className="size-4" aria-hidden />
        </button>
        <button type="button" className={button} aria-label={max ? t('desktop.restore') : t('desktop.maximize')} title={max ? t('desktop.restore') : t('desktop.maximize')} onClick={toggleMax}>
          {max ? <Minimize2 className="size-3.5" aria-hidden /> : <Maximize2 className="size-3.5" aria-hidden />}
        </button>
        <button type="button" className={`${button} hover:bg-err/20 hover:text-err`} aria-label={t('common.close')} title={t('common.close')} onClick={() => actions.close(id)}>
          <X className="size-4" aria-hidden />
        </button>
      </header>
      <div className="relative min-h-0 flex-1">
        <iframe
          ref={(el) => actions.frame(id, el)}
          name={`${FRAME_NAME}${id}`}
          title={title}
          src={src}
          allow="fullscreen; microphone; autoplay; clipboard-write; picture-in-picture; screen-wake-lock"
          className="absolute inset-0 h-full w-full border-0 bg-bg"
        />
        {!loaded && (
          <div className="absolute inset-0 flex items-center justify-center bg-bg p-6 text-center text-sm text-muted">
            {silent ? <p className="max-w-md">{t('desktop.frameRefused')}</p> : <LoadingState />}
          </div>
        )}
      </div>
      {!win?.snap && EDGES.map(([edge, cls]) => <div key={edge} aria-hidden className={`absolute touch-none ${cls}`} onPointerDown={(e) => drag(e, edge)} />)}
    </section>
  )
})
