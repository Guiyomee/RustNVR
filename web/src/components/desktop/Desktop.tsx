// The desktop: the pages as icons, opened in windows (see lib/desktop.ts).

import { AppWindow, PanelsTopLeft, X } from 'lucide-react'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useIsViewer } from '../../auth/AuthGate'
import { useData, useLive } from '../../data/DataContext'
import { useEvents } from '../../hooks/useEvents'
import { diskPercent, useStorage } from '../../hooks/useStorage'
import { useGlobalStatus } from '../../hooks/useSystemStatus'
import { useMediaQuery, useNow } from '../../hooks/useUi'
import { BASE_PATH } from '../../lib/build'
import { SPARE_PATH, readMessage, tellWindow, useDesktopChoice, windowOf, type ToDesktop } from '../../lib/desktop'
import { formatBitrate, formatBytes, formatDate, formatPercent, formatTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import { navigate, setOpener, useLocation } from '../../lib/router'
import type { NvrEvent } from '../../types/api'
import { EventRow } from '../events/EventCard'
import { Banners } from '../layout/AppLayout'
import { Logo } from '../layout/Logo'
import { NAV_ITEMS, navItems } from '../layout/nav'
import { Notifications, PILL, PILL_DOT, Profile } from '../layout/Topbar'
import { Meter } from '../ui/Meter'
import { Popover } from '../ui/Popover'
import { WhatsNewButton, WhatsNewProvider } from '../whatsnew/WhatsNew'
import { AppTile } from './AppTile'
import { firstRect, isHref, loadMemory, saveMemory, snapRect, type Area, type Snap, type Win } from './layout'
import { DesktopWindow, type WindowActions } from './Window'

/** The next frame is loaded this long after a window opened, once its page has settled. */
const SPARE_DELAY_MS = 1_500
/** A notification of a page is dropped if the desktop got the same one around that time. */
const SAME_NOTIFICATION_MS = 10_000
const DAY = 86_400_000

interface Desk {
  wins: Win[]
  /** Frame loaded in advance: the next window opens at once. */
  spare: number | null
  nextId: number
}

const top = (wins: Win[]) => wins.reduce((z, w) => Math.max(z, w.z), 0)
/** The window in front, if any is shown. */
const front = (wins: Win[]) => wins.filter((w) => !w.min).reduce<Win | null>((a, w) => (a && a.z > w.z ? a : w), null)
/** In sight: neither minimized nor behind a maximized window. */
const inSight = (w: Win, wins: Win[]) => !w.min && !wins.some((o) => o.snap === 'max' && !o.min && o.z > w.z)

function firstDesk(): Desk {
  const wins = loadMemory()
    .open.sort((a, b) => a.z - b.z)
    .map((w, i) => ({ ...w, id: i + 1, z: i + 1 }))
  return { wins, spare: null, nextId: wins.length + 1 }
}

/** The windows and everything done to them. */
function useWindows(area: Area | null) {
  const { source } = useData()
  const [desk, setDesk] = useState(firstDesk)
  const [loaded, setLoaded] = useState<ReadonlySet<number>>(new Set())
  const [preview, setPreview] = useState<Snap | null>(null)
  // Read by the message handlers, which outlive a render.
  const now = useRef(desk)
  const areaRef = useRef(area)
  areaRef.current = area
  const frames = useRef(new Map<number, HTMLIFrameElement>())
  const ready = useRef(new Set<number>())
  const places = useRef(loadMemory().places)

  const update = useCallback((change: (d: Desk) => Desk) => {
    now.current = change(now.current)
    setDesk(now.current)
  }, [])

  const focus = useCallback(
    (id: number) => {
      const f = front(now.current.wins)
      if (f?.id === id) return
      update((d) => ({ ...d, wins: d.wins.map((w) => (w.id === id ? { ...w, min: false, z: top(d.wins) + 1 } : w)) }))
    },
    [update],
  )

  const open = useCallback(
    (to: string) => {
      // `https://nvr//other.site` must not become the address of a frame.
      if (!isHref(to)) return
      const app = windowOf(to)
      const known = now.current.wins.find((w) => w.app === app)
      if (known) {
        focus(known.id)
        // An icon brings the page back as it was; a link goes to its address.
        if (to !== app && to !== known.href) tellWindow(frames.current.get(known.id), { kind: 'go', to })
        return
      }
      const size = areaRef.current ?? { w: window.innerWidth, h: window.innerHeight }
      update((d) => {
        const place = places.current[app]
        const id = d.spare ?? d.nextId
        const win: Win = { id, app, href: to, rect: place?.rect ?? firstRect(app, d.wins.length, size), snap: place?.snap ?? null, min: false, z: top(d.wins) + 1 }
        return { wins: [...d.wins, win], spare: null, nextId: d.spare === null ? d.nextId + 1 : d.nextId }
      })
      const id = now.current.wins.at(-1)?.id
      // Not ready yet: its address is sent when it is (see `ready` below).
      if (id !== undefined && ready.current.has(id)) tellWindow(frames.current.get(id), { kind: 'go', to })
    },
    [focus, update],
  )

  const remove = useCallback(
    (id: number) => {
      ready.current.delete(id)
      update((d) => ({ ...d, wins: d.wins.filter((w) => w.id !== id) }))
    },
    [update],
  )

  const actions = useMemo<WindowActions>(
    () => ({
      frame: (id, el) => {
        if (el) frames.current.set(id, el)
        else frames.current.delete(id)
      },
      focus,
      close: (id) => {
        if (!ready.current.has(id)) return remove(id)
        focus(id)
        tellWindow(frames.current.get(id), { kind: 'close' })
      },
      change: (id, patch) => update((d) => ({ ...d, wins: d.wins.map((w) => (w.id === id ? { ...w, ...patch } : w)) })),
      preview: setPreview,
    }),
    [focus, remove, update],
  )

  // Links of the desktop itself (banners, account, what's new).
  useEffect(() => {
    setOpener((to) => {
      open(to)
      return true
    })
    return () => setOpener(null)
  }, [open])

  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      const message = readMessage<ToDesktop>(e)
      const id = message && [...frames.current].find(([, f]) => f.contentWindow === e.source)?.[0]
      if (!message || !id) return
      const win = now.current.wins.find((w) => w.id === id)
      if (message.kind === 'loaded' || message.kind === 'ready') setLoaded((s) => (s.has(id) ? s : new Set(s).add(id)))
      switch (message.kind) {
        case 'ready':
          ready.current.add(id)
          if (!win) break
          if (message.href !== win.href) tellWindow(frames.current.get(id), { kind: 'go', to: win.href })
          tellWindow(frames.current.get(id), { kind: 'shown', shown: inSight(win, now.current.wins) })
          break
        case 'moved':
          if (win && windowOf(message.href) === win.app && message.href !== win.href) actions.change(id, { href: message.href })
          break
        case 'open':
          open(message.to)
          break
        case 'focus':
          // A click in a page is not seen here: it closes the open menus too.
          document.dispatchEvent(new MouseEvent('mousedown'))
          if (win) focus(id)
          break
        case 'closed':
          remove(id)
          break
        case 'notify': {
          const { level, message: text, camera } = message
          // Every frame hears the server: only what a page says itself is new.
          window.setTimeout(() => {
            const known = source.store.getState().notifications.some((n) => n.message === text && Date.now() - n.at < SAME_NOTIFICATION_MS)
            if (!known) source.store.notify(level, text, camera)
          }, 1_000)
        }
      }
    }
    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  }, [actions, focus, open, remove, source])

  // Hidden windows are told so: their live video stops.
  const sight = useRef(new Map<number, boolean>())
  useEffect(() => {
    const next = new Map(desk.wins.map((w) => [w.id, inSight(w, desk.wins)]))
    for (const [id, shown] of next) if ((sight.current.get(id) ?? true) !== shown) tellWindow(frames.current.get(id), { kind: 'shown', shown })
    sight.current = next
  }, [desk.wins])

  useEffect(() => {
    for (const w of desk.wins) places.current[w.app] = { rect: w.rect, snap: w.snap }
    const timer = window.setTimeout(() => saveMemory({ open: desk.wins.map(({ id: _, ...w }) => w), places: places.current }), 300)
    return () => window.clearTimeout(timer)
  }, [desk.wins])

  useEffect(() => {
    if (desk.spare !== null) return
    const timer = window.setTimeout(() => update((d) => (d.spare === null ? { ...d, spare: d.nextId, nextId: d.nextId + 1 } : d)), SPARE_DELAY_MS)
    return () => window.clearTimeout(timer)
  }, [desk.spare, update])

  return { desk, loaded, preview, open, focus, actions }
}

export function Desktop() {
  const { mode } = useData()
  const { path, query } = useLocation()
  const areaRef = useRef<HTMLDivElement>(null)
  const [area, setArea] = useState<Area | null>(null)
  useLayoutEffect(() => {
    const el = areaRef.current
    if (!el) return
    const measure = () => setArea({ w: el.clientWidth, h: el.clientHeight })
    measure()
    const obs = new ResizeObserver(measure)
    obs.observe(el)
    return () => obs.disconnect()
  }, [])
  const { desk, loaded, preview, open, focus, actions } = useWindows(area)

  // Opened at the address of a page (a link, a bookmark): in its window.
  const search = query.toString()
  useEffect(() => {
    if (path === '/' && !search) return
    window.history.replaceState(null, '', `${BASE_PATH}/`)
    if (path !== '/' && path !== SPARE_PATH) open(path + (search ? `?${search}` : ''))
  }, [])

  // The language is read once: the desktop starts again in the one chosen in a window.
  useEffect(() => {
    const onStorage = (e: StorageEvent) => e.key === 'rustnvr.lang' && window.location.reload()
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [])

  const cameras = useLive((s) => s.cameras)
  const names = useMemo(() => new Map(cameras.map((c) => [`/cameras/${encodeURIComponent(c.id)}`, c.name])), [cameras])
  const titleOf = (app: string) => NAV_ITEMS.find((i) => i.to === app)?.label ?? names.get(app) ?? t('common.cameras')

  const active = front(desk.wins)
  // One list in the order of creation: an element moved in the page would load its frame again.
  const ids = [...desk.wins.map((w) => w.id), ...(desk.spare === null ? [] : [desk.spare])].sort((a, b) => a - b)
  const snapped = preview && area ? snapRect(preview, area) : null

  const layout = (
    <div className="flex h-screen flex-col overflow-hidden">
      <TopBar
        wins={desk.wins}
        active={active?.id ?? null}
        titleOf={titleOf}
        onOpen={open}
        onPick={(w) => (active?.id === w.id ? actions.change(w.id, { min: true }) : focus(w.id))}
        onCloseAll={() => desk.wins.forEach((w) => actions.close(w.id))}
      />
      <Banners />
      <main ref={areaRef} className="relative isolate min-h-0 flex-1 overflow-hidden">
        <Wallpaper />
        <Icons onOpen={open} eventsShown={desk.wins.some((w) => w.app === '/events' && inSight(w, desk.wins))} />
        <Widgets />
        {area &&
          ids.map((id) => {
            const win = desk.wins.find((w) => w.id === id) ?? null
            return <DesktopWindow key={id} id={id} win={win} title={win ? titleOf(win.app) : ''} area={area} active={active?.id === id} loaded={loaded.has(id)} actions={actions} />
          })}
        {snapped && (
          <div
            aria-hidden
            className="pointer-events-none absolute rounded-(--radius-card) border-2 border-accent/60 bg-accent/15"
            style={{ left: snapped.x, top: snapped.y, width: snapped.w, height: snapped.h, zIndex: top(desk.wins) }}
          />
        )}
      </main>
    </div>
  )
  return mode === 'demo' ? layout : <WhatsNewProvider>{layout}</WhatsNewProvider>
}

/** The lens of the logo, large and faint, in the colors of the theme. */
function Wallpaper() {
  return (
    <svg className="pointer-events-none absolute inset-0 h-full w-full" viewBox="0 0 1440 860" preserveAspectRatio="xMidYMid slice" aria-hidden>
      <g fill="var(--color-card)">
        <circle cx="690" cy="450" r="640" opacity="0.35" />
        <circle cx="690" cy="450" r="480" opacity="0.45" />
        <circle cx="690" cy="450" r="330" opacity="0.8" />
      </g>
      <circle cx="690" cy="450" r="236" fill="none" stroke="var(--color-accent)" strokeWidth="44" opacity="0.14" />
      <circle cx="690" cy="450" r="128" fill="var(--color-accent)" opacity="0.14" />
      <circle cx="690" cy="450" r="54" fill="var(--color-bg)" />
      <circle cx="630" cy="388" r="24" fill="var(--color-muted)" opacity="0.3" />
    </svg>
  )
}

function TopBar({
  wins,
  active,
  titleOf,
  onOpen,
  onPick,
  onCloseAll,
}: {
  wins: Win[]
  active: number | null
  titleOf: (app: string) => string
  onOpen: (to: string) => void
  onPick: (w: Win) => void
  onCloseAll: () => void
}) {
  const viewer = useIsViewer()
  const status = useGlobalStatus()
  const system = useLive((s) => s.system)
  const now = useNow(1000)
  const [, setDesktop] = useDesktopChoice()
  const received = useReceivedKbps()
  // As in the usual interface: out of all the cores when their number is known.
  const cpuOfOne = system?.service_cpu_percent ?? system?.process_cpu_percent
  const cpu = cpuOfOne != null && system?.cores ? cpuOfOne / system.cores : cpuOfOne
  const mem = system?.service_memory_bytes ?? system?.process_rss_bytes
  // The order of the buttons follows the opening, not the last one used.
  const ordered = [...wins].sort((a, b) => a.id - b.id)
  const entry = 'flex h-10 w-full items-center gap-3 px-4 text-left text-sm hover:bg-line/50 disabled:opacity-45 disabled:hover:bg-transparent'
  return (
    <header className="relative z-40 flex h-12 shrink-0 items-center gap-2 border-b border-line bg-bg-2 px-3">
      <Popover
        align="left"
        trigger={(isOpen, toggle) => (
          <button type="button" aria-label={t('desktop.applications')} aria-expanded={isOpen} title={t('desktop.applications')} onClick={toggle} className="flex rounded-lg px-1.5 py-1 hover:bg-card [&_svg]:size-7">
            <Logo />
          </button>
        )}
      >
        {/* Any choice closes the menu: the click outside its panel does it. */}
        <div className="py-1.5" onClick={() => document.dispatchEvent(new MouseEvent('mousedown'))}>
          {navItems(viewer).map(({ to, label, icon: Icon }) => (
            <button key={to} type="button" className={entry} onClick={() => onOpen(to)}>
              <Icon className="size-4 text-muted" aria-hidden />
              {label}
            </button>
          ))}
          <div className="my-1.5 border-t border-line" />
          <button type="button" className={entry} disabled={wins.length === 0} title={wins.length === 0 ? t('desktop.noWindow') : undefined} onClick={onCloseAll}>
            <X className="size-4 text-muted" aria-hidden />
            {t('desktop.closeAll')}
          </button>
          <button type="button" className={entry} onClick={() => setDesktop(false)}>
            <PanelsTopLeft className="size-4 text-muted" aria-hidden />
            {t('desktop.leave')}
          </button>
        </div>
      </Popover>
      <nav aria-label={t('desktop.openWindows')} className="flex h-full min-w-0 flex-1 items-center gap-1 overflow-x-auto border-l border-line pl-2">
        {ordered.map((w) => {
          const on = active === w.id
          const title = titleOf(w.app)
          return (
            <button
              key={w.id}
              type="button"
              aria-pressed={on}
              title={title}
              onClick={() => onPick(w)}
              className={`flex h-9 max-w-44 min-w-10 items-center gap-2 rounded-lg border-b-2 px-2.5 text-[13px] font-medium ${
                on ? 'border-accent bg-accent/15 text-fg' : w.min ? 'border-transparent text-muted hover:bg-card' : 'border-line bg-card/60 text-muted hover:bg-card hover:text-fg'
              }`}
            >
              <AppTile app={w.app} size="sm" />
              <span className="truncate">{title}</span>
            </button>
          )
        })}
      </nav>
      <span title={status.detail} className={`inline-flex shrink-0 items-center gap-2 rounded-full px-3 py-1 text-[13px] font-medium ${PILL[status.tone]}`}>
        <span className={`size-2 rounded-full ${PILL_DOT[status.tone]}`} aria-hidden />
        {status.label}
        {status.counts && status.counts.expected > 0 && t('topbar.onlineExpectedCameras', { online: status.counts.online, expected: status.counts.expected })}
      </span>
      <dl className="m-0 hidden shrink-0 gap-4 px-2 xl:flex">
        <Figure label="CPU" value={formatPercent(cpu)} />
        <Figure label="RAM" value={mem == null ? '—' : formatBytes(mem)} />
        <Figure label={t('desktop.bandwidth')} value={formatBitrate(received)} title={t('desktop.bandwidthHelp')} />
      </dl>
      <div className="flex shrink-0 items-center gap-1">
        <WhatsNewButton />
        <Notifications />
        <Profile />
        <span className="pl-1 font-mono text-xs text-muted" title={formatDate(now)}>
          {formatTime(now)}
        </span>
      </div>
    </header>
  )
}

/** Bit rate received from the cameras, read again every 5 s while the desktop is in sight. */
function useReceivedKbps(): number | null {
  const { source } = useData()
  const [kbps, setKbps] = useState<number | null>(null)
  useEffect(() => {
    let stopped = false
    const read = () => {
      if (document.hidden) return
      source.receivedKbps().then(
        (v) => !stopped && setKbps(v),
        () => !stopped && setKbps(null),
      )
    }
    read()
    const timer = window.setInterval(read, 5_000)
    return () => {
      stopped = true
      window.clearInterval(timer)
    }
  }, [source])
  return kbps
}

function Figure({ label, value, title }: { label: string; value: string; title?: string }) {
  return (
    <div className="flex items-baseline gap-1.5" title={title}>
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="m-0 font-mono text-[13px]">{value}</dd>
    </div>
  )
}

function Icons({ onOpen, eventsShown }: { onOpen: (to: string) => void; eventsShown: boolean }) {
  const viewer = useIsViewer()
  // Events that came since the « Events » window was last in sight.
  const recent = useLive((s) => s.recentEvents)
  const [seenAt, setSeenAt] = useState(() => Date.now())
  useEffect(() => {
    if (eventsShown) setSeenAt(Date.now())
  }, [eventsShown, recent])
  const fresh = eventsShown ? 0 : recent.filter((e) => e.start_ms > seenAt).length
  return (
    <nav aria-label={t('sidebar.mainNavigation')} className="absolute inset-y-3 left-3 grid grid-flow-col auto-cols-[104px] grid-rows-[repeat(auto-fill,100px)] gap-x-1 gap-y-2">
      {navItems(viewer).map(({ to, label }) => (
        <button key={to} type="button" onClick={() => onOpen(to)} className="group flex flex-col items-center gap-1.5 rounded-xl py-1.5 text-[13px] font-medium">
          <span className="relative">
            <AppTile app={to} size="lg" />
            {to === '/events' && fresh > 0 && (
              <span title={t('desktop.newEvents', { count: fresh })} className="absolute -top-1.5 -right-1.5 flex h-5 min-w-5 items-center justify-center rounded-full bg-err px-1 text-[11px] font-semibold text-white">
                {fresh > 9 ? '9+' : fresh}
              </span>
            )}
          </span>
          <span className="max-w-full truncate px-1">{label}</span>
        </button>
      ))}
    </nav>
  )
}

/** Recording and last events, on the right of the desktop. */
function Widgets() {
  return useMediaQuery('(min-width: 1280px)') ? (
    <div className="absolute top-4 right-4 flex w-[330px] flex-col gap-4">
      <StorageWidget />
      <EventsWidget />
    </div>
  ) : null
}

function StorageWidget() {
  const { data } = useStorage()
  const disk = data?.destinations.find((d) => d.id === data.default_destination)?.disk
  const pct = diskPercent(disk)
  if (!data) return null
  return (
    <section className="card space-y-2.5 px-4 py-3 text-sm">
      <h2 className="font-semibold">{t('common.storage')}</h2>
      <div className="flex justify-between gap-3">
        <span className="text-muted">{t('desktop.recordings')}</span>
        <span className="font-medium">{formatBytes(data.recordings_bytes)}</span>
      </div>
      {disk && pct !== null && (
        <>
          <div className="flex justify-between gap-3">
            <span className="text-muted">{t('desktop.disk')}</span>
            <span className="font-medium">{t('desktop.usedOf', { used: formatBytes(disk.used_bytes), total: formatBytes(disk.total_bytes) })}</span>
          </div>
          <Meter value={pct} label={t('desktop.disk')} />
        </>
      )}
    </section>
  )
}

function EventsWidget() {
  const now = useNow(60_000)
  const events = useEvents(useMemo(() => ({ camera: null, fromMs: now - DAY, toMs: now, kinds: null }), [now]))
  const cameras = useLive((s) => s.cameras)
  const play = (e: NvrEvent) => navigate(`/playback?camera=${encodeURIComponent(e.camera)}&t=${e.start_ms}`)
  if (!events.data || events.data.length === 0) return null
  return (
    <section className="card overflow-hidden">
      <div className="flex items-center justify-between px-4 py-3 text-sm">
        <h2 className="font-semibold">{t('desktop.lastEvents')}</h2>
        <button type="button" className="inline-flex items-center gap-1.5 text-xs text-accent hover:underline" onClick={() => navigate('/events')}>
          <AppWindow className="size-3.5" aria-hidden />
          {t('overview.seeAll')}
        </button>
      </div>
      <ul className="divide-y divide-line border-t border-line">
        {events.data.slice(0, 4).map((e) => (
          <EventRow key={e.id} event={e} cameraName={cameras.find((c) => c.id === e.camera)?.name ?? e.camera} onClick={() => play(e)} />
        ))}
      </ul>
    </section>
  )
}
