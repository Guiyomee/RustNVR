import { Activity, ArrowLeft, ArrowRight, ChevronLeft, ChevronRight, CirclePlay, Eye, EyeOff, Maximize, Settings2, Video } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { describeError, UnavailableError } from '../api/client'
import { getCameraOrder, setCameraOrder, type LiveStream } from '../api/endpoints'
import { CameraGrid, focusHref, type GridColumns } from '../components/cameras/CameraCard'
import { CameraPlayer } from '../components/cameras/CameraPlayer'
import { PtzPanel } from '../components/cameras/PtzPanel'
import { RecordingBadge } from '../components/cameras/RecordingBadge'
import { TalkButton } from '../components/cameras/TalkButton'
import { ZoomControls, ZoomFrame } from '../components/cameras/ZoomFrame'
import { ControlTabs } from '../components/layout/ControlTabs'
import { CameraStatusBadge } from '../components/ui/StatusIndicator'
import { PhoneCameras } from '../components/cameras/PhoneCameras'
import { EventRow } from '../components/events/EventCard'
import { StorageCard } from '../components/storage/StorageCard'
import { TimelineCard } from '../components/timeline/TimelineCard'
import { Button, buttonClass, IconButton } from '../components/ui/Button'
import { Card, CardHeader } from '../components/ui/Card'
import { useIsViewer } from '../auth/AuthGate'
import { Segmented } from '../components/ui/Tabs'
import { EmptyState, ErrorState, LoadingState, reloadPage, Skeleton, Unavailable } from '../components/ui/States'
import { useCapability, useIsDemo, useLive } from '../data/DataContext'
import { useAsync } from '../hooks/useAsync'
import { useEvents } from '../hooks/useEvents'
import { useStorage } from '../hooks/useStorage'
import { useMediaQuery, useNow, useStoredValue } from '../hooks/useUi'
import { formatNumber } from '../lib/format'
import { NO_ZOOM, neighbour, toggleId, type ZoomView } from '../lib/control'
import { IN_WINDOW } from '../lib/desktop'
import { Link, navigate, useLocation } from '../lib/router'
import type { Camera, EventKind } from '../types/api'
import { t } from '../lib/i18n'

const DAY = 86_400_000

const COLUMNS_KEY = 'rustnvr.overview.columns'
const COLUMN_OPTIONS: { value: GridColumns; label: string }[] = [
  { value: 'auto', label: 'Auto' },
  { value: 1, label: '1' },
  { value: 2, label: '2' },
  { value: 3, label: '3' },
  { value: 4, label: '4' },
]

/** Cameras per row on the overview, remembered by the browser. */
function useColumns(): [GridColumns, (c: GridColumns) => void] {
  const [columns, setColumns] = useState<GridColumns>(() => {
    const stored = window.localStorage.getItem(COLUMNS_KEY)
    return COLUMN_OPTIONS.find((o) => String(o.value) === stored)?.value ?? 'auto'
  })
  return [
    columns,
    (c) => {
      window.localStorage.setItem(COLUMNS_KEY, String(c))
      setColumns(c)
    },
  ]
}

/** Where versions before 2026.11.08 kept the order, in each browser. */
const OLD_ORDER_KEY = 'rustnvr.overview.order'

function oldOrder(): string[] {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(OLD_ORDER_KEY) ?? '[]')
    return Array.isArray(stored) ? stored.filter((x): x is string => typeof x === 'string') : []
  } catch {
    return []
  }
}

/**
 * Order of the cameras, kept on the server: the same on every device and
 * for every account (the camera list already comes in that order). A drag
 * shows the new order at once, until the server's list follows. Only
 * administrators change it; the demo keeps it on the page.
 */
function useCameraOrder(cameras: Camera[], canChange: boolean) {
  const demo = useIsDemo()
  const saved = useAsync((signal) => (demo ? Promise.resolve({ cameras: [] as string[], hidden: [] as string[] }) : getCameraOrder(signal)), [demo])
  const [pending, setPending] = useState<string[] | null>(null)
  const [pendingHidden, setPendingHidden] = useState<string[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const serverKey = cameras.map((c) => c.id).join('/')
  // The server's list changed (saved order, camera added): it is the truth again.
  useEffect(() => {
    if (!demo) setPending(null)
  }, [serverKey, demo])
  useEffect(() => {
    if (!demo) setPendingHidden(null)
  }, [saved.data, demo])
  const save = (ids: string[]) => {
    setPending(ids)
    setError(null)
    if (demo) return
    setCameraOrder(ids).then(saved.reload, (e: unknown) => {
      setPending(null)
      setError(describeError(e))
    })
  }
  // The order a browser kept before, sent once to the server if none is set.
  useEffect(() => {
    const old = oldOrder()
    if (old.length === 0 || demo || !canChange || !saved.data) return
    try {
      window.localStorage.removeItem(OLD_ORDER_KEY)
    } catch {
      // Storage blocked: nothing to clean.
    }
    if (saved.data.cameras.length === 0) save(old)
  }, [saved.data, canChange, demo])
  const custom = pending ? pending.length > 0 : (saved.data?.cameras.length ?? 0) > 0
  const hidden = pendingHidden ?? saved.data?.hidden ?? []
  // Hides or shows `id` on the overview, for every device and account.
  const toggleHidden = (id: string) => {
    const next = hidden.includes(id) ? hidden.filter((x) => x !== id) : [...hidden, id]
    setPendingHidden(next)
    setError(null)
    if (demo) return
    setCameraOrder(pending ?? saved.data?.cameras ?? [], next).then(saved.reload, (e: unknown) => {
      setPendingHidden(null)
      setError(describeError(e))
    })
  }
  return { shown: pending ? ordered(cameras, pending) : cameras, custom, save, error, hidden, toggleHidden }
}

/** `cameras` in the chosen order; cameras not placed yet keep their default order, at the end. */
function ordered(cameras: Camera[], order: string[]): Camera[] {
  const rank = new Map(order.map((id, i) => [id, i]))
  return [...cameras].sort((a, b) => (rank.get(a.id) ?? 1e9) - (rank.get(b.id) ?? 1e9))
}

const EVENT_FILTERS: { kind: EventKind | null; label: string }[] = [
  { kind: null, label: t('overview.all') },
  { kind: 'person', label: t('common.person') },
  { kind: 'vehicle', label: t('overview.vehicle') },
  { kind: 'animal', label: t('overview.animal') },
  { kind: 'motion', label: t('common.motion') },
]


const SOUND_KEY = 'rustnvr.control.sound'
const STREAM_KEY = 'rustnvr.control.stream'
const strings = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : null)

/** Cameras whose sound is on in the grid, remembered by the browser (off by default). */
function useHeard(): [string[], (id: string) => void] {
  const [heard, setHeard] = useStoredValue<string[]>(SOUND_KEY, [], strings)
  const latest = useRef(heard)
  latest.current = heard
  // Stable: the tiles are memoised.
  const toggle = useCallback((id: string) => setHeard(toggleId(latest.current, id)), [])
  return [heard, toggle]
}

const playbackAt = (camera: string, at: number) => `/playback?camera=${encodeURIComponent(camera)}&t=${Math.round(at)}`

/**
 * One camera large, live, in the control center (`/?camera=<id>`): digital
 * zoom, sound and « Parler » on the picture, PTZ and loudspeaker beside it,
 * its events and its timeline. The grid is unmounted meanwhile: its streams stop.
 */
function LiveFocus({ camera, cameras, ids, heard, onClose }: { camera: Camera; cameras: Camera[]; ids: string[]; heard: boolean; onClose: () => void }) {
  const viewer = useIsViewer()
  const demo = useIsDemo()
  const live = useCapability('live_video') === true
  const ptz = useCapability('ptz') === true
  const [stream, setStream] = useStoredValue<LiveStream>(STREAM_KEY, 'sub', (v) => (v === 'main' || v === 'sub' ? v : null))
  const [view, setView] = useState<ZoomView>(NO_ZOOM)
  const frame = useRef<HTMLDivElement>(null)
  // The frame is shown full screen: its zoom buttons go inside it.
  const [full, setFull] = useState(false)
  useEffect(() => {
    const onChange = () => setFull(document.fullscreenElement !== null && document.fullscreenElement === frame.current)
    document.addEventListener('fullscreenchange', onChange)
    return () => document.removeEventListener('fullscreenchange', onChange)
  }, [])
  const go = (delta: 1 | -1) => {
    const next = neighbour(ids, camera.id, delta)
    if (next && next !== camera.id) navigate(focusHref(next), { replace: true })
  }
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Keys typed in a field, or in the PTZ pad, stay theirs; so do a
      // shortcut (Ctrl, Alt…), an open menu or dialog, and the full screen.
      if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
      if (document.fullscreenElement || document.querySelector('dialog[open], [role="dialog"]')) return
      if (e.target instanceof Element && e.target.closest('input, textarea, select, [contenteditable], [role="group"], [role="radiogroup"]')) return
      if (e.key === 'Escape') onClose()
      else if (e.key === 'ArrowLeft') go(-1)
      else if (e.key === 'ArrowRight') go(1)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })
  const playing = !demo && live && camera.status === 'online'
  const alone = ids.length < 2 ? t('control.onlyOneCamera') : null
  const row = useMemo(() => [{ id: camera.id, label: camera.name }], [camera.id, camera.name])
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="ghost" icon={<ArrowLeft className="size-4" />} onClick={onClose} title={t('control.backToTheGridEsc')}>
          {t('control.allCameras')}
        </Button>
        <h2 className="min-w-0 truncate text-[15px] font-semibold">{camera.name}</h2>
        {camera.status !== 'online' && <CameraStatusBadge status={camera.status} demo={demo} />}
        {!demo && <RecordingBadge camera={camera} />}
        {camera.motion.active && <span className="rounded-md bg-motion px-2 py-0.5 text-[11px] font-bold tracking-wide text-[#1a1407] uppercase">{t('common.motion')}</span>}
        <span className="flex items-center">
          <IconButton label={t('control.previousCamera')} icon={<ChevronLeft className="size-4" />} disabledReason={alone} onClick={() => go(-1)} />
          <IconButton label={t('control.nextCamera')} icon={<ChevronRight className="size-4" />} disabledReason={alone} onClick={() => go(1)} />
        </span>
        <span className="flex-1" />
        {playing && camera.has_sub_stream && (
          <Segmented
            label={t('cameraDetail.liveStream')}
            options={[
              { value: 'sub', label: t('cameraDetail.subStream') },
              { value: 'main', label: t('cameraDetail.mainHD') },
            ]}
            value={stream}
            onChange={setStream}
          />
        )}
        {playing && <ZoomControls view={view} onView={setView} box={() => frame.current && { width: frame.current.clientWidth, height: frame.current.clientHeight }} />}
        <Button size="sm" icon={<CirclePlay className="size-4" />} onClick={() => navigate(`/playback?camera=${encodeURIComponent(camera.id)}`)}>
          {t('control.playBack')}
        </Button>
        <Link to={`/cameras/${encodeURIComponent(camera.id)}`} className={buttonClass('secondary', 'sm')} title={viewer ? undefined : t('control.cameraPageHelp')}>
          <Settings2 className="size-3.5" aria-hidden />
          {t('control.cameraPage')}
        </Link>
        <IconButton
          label={t('common.fullScreen')}
          icon={<Maximize className="size-4" />}
          disabledReason={playing || demo ? null : t('cameraCard.cameraOffline')}
          onClick={() => void frame.current?.requestFullscreen().catch(() => undefined)}
        />
      </div>
      <div className="grid grid-cols-1 gap-4 xl:grid-cols-[minmax(0,1fr)_360px]">
        <div className="flex min-w-0 flex-col gap-4">
          <div ref={frame} className="card @container relative aspect-video overflow-hidden bg-black">
            <ZoomFrame enabled view={view} onView={setView}>
              {/* Starts with the sound of its tile in the grid. */}
              <CameraPlayer key={camera.id} camera={camera} active large stream={camera.has_sub_stream ? stream : undefined} startSound={heard} />
            </ZoomFrame>
            {full && playing && (
              <div className="absolute top-3 left-3">
                <ZoomControls compact view={view} onView={setView} box={() => frame.current && { width: frame.current.clientWidth, height: frame.current.clientHeight }} />
              </div>
            )}
          </div>
          <TimelineCard rows={row} onSelect={(id, at) => navigate(playbackAt(id, at))} />
        </div>
        <aside aria-label={t('control.controlsOfName', { name: camera.name })} className="flex min-w-0 flex-col gap-4">
          {ptz && camera.ptz && <PtzPanel camera={camera} />}
          {!demo && camera.status === 'online' && <TalkButton camera={camera} />}
          <RecentEvents cameras={cameras} camera={camera.id} />
        </aside>
      </div>
    </div>
  )
}

/**
 * The control center, « Direct » tab: every camera live (low cost: sub
 * streams, nothing decoded on the server), each with its sound and a
 * digital zoom; a click shows it large (`?camera=`). Playback is its other
 * tab (`/playback`); the full screen wall (`/mur`) is one button away.
 */
export function ControlPage() {
  const viewer = useIsViewer()
  const { query } = useLocation()
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)
  const error = useLive((s) => s.error)
  const storage = useStorage()
  const order = useCameraOrder(cameras, !viewer)
  const [showHidden, setShowHidden] = useState(false)
  const [heard, toggleSound] = useHeard()
  const hiddenCount = order.shown.filter((c) => c.enabled && order.hidden.includes(c.id)).length
  // Cameras hidden from the grid (a second lens that only zooms…) still
  // record and stay in Playback, Videos, Events and the wall.
  const enabled = order.shown.filter((c) => c.enabled && (showHidden || !order.hidden.includes(c.id)))
  // Every camera on may be hidden (a single camera hidden by mistake): the
  // page then says so and offers to show them, never « no camera ».
  const anyEnabled = order.shown.some((c) => c.enabled)
  // Rows only change when cameras are added/renamed, not on every live update.
  const rowsKey = JSON.stringify(enabled.map((c) => [c.id, c.name]))
  const rows = useMemo(() => (JSON.parse(rowsKey) as [string, string][]).map(([id, label]) => ({ id, label })), [rowsKey])
  const [columns, setColumns] = useColumns()
  // Phones: one camera large, the others small (see PhoneCameras).
  const phone = !useMediaQuery('(min-width: 768px)')

  // The large view: any camera that is on, even hidden from the grid.
  const focusId = query.get('camera')
  const focus = focusId ? order.shown.find((c) => c.id === focusId && c.enabled) : undefined
  // Opened from the grid: closing goes back in the history (the browser's
  // back button does the same). From a link: the address is changed.
  const openedHere = useRef(false)
  const wasFocused = useRef(focusId)
  if (wasFocused.current !== focusId) {
    if (wasFocused.current === null) openedHere.current = true
    if (focusId === null) openedHere.current = false
    wasFocused.current = focusId
  }
  const close = () => {
    if (openedHere.current && !IN_WINDOW) window.history.back()
    else navigate('/', { replace: true })
  }
  const focusIds = (enabled.some((c) => c.id === focus?.id) ? enabled : order.shown.filter((c) => c.enabled)).map((c) => c.id)

  if (focusId && loaded && !focus)
    return (
      <>
        <ControlTabs current="live" />
        <Card className="mt-4">
          <EmptyState title={t('control.noSuchCamera', { id: focusId })}>
            <Link to="/" className="text-accent hover:underline">
              {t('control.allCameras')}
            </Link>
          </EmptyState>
        </Card>
      </>
    )

  return (
    <div className="flex flex-col gap-4">
      <ControlTabs current="live" camera={focus?.id ?? null} />
      {focus ? (
        <LiveFocus key={focus.id} camera={focus} cameras={cameras} ids={focusIds} heard={heard.includes(focus.id)} onClose={close} />
      ) : (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-[minmax(0,1fr)_360px]">
          <section aria-labelledby="cams-title" className="flex min-w-0 flex-col gap-4">
            <div className="flex flex-wrap items-center gap-3">
              <h2 id="cams-title" className="text-[15px] font-semibold">
                {t('control.liveCameras')}
              </h2>
              {order.custom && !viewer && (
                <Button size="sm" variant="ghost" title={t('overview.backToTheCameraOrder')} onClick={() => order.save([])}>
                  {t('overview.defaultOrder')}
                </Button>
              )}
              <span className="flex-1" />
              {hiddenCount > 0 && (
                <Button
                  size="sm"
                  variant="ghost"
                  icon={showHidden ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                  aria-pressed={showHidden}
                  title={t('overview.hiddenCamerasStillRecordThe')}
                  onClick={() => setShowHidden(!showHidden)}
                >
                  {showHidden
                    ? t('overview.hideTheHiddenCameras')
                    : t('overview.hiddenCountHiddenCameraPlural', { hiddenCount, plural: hiddenCount > 1 ? 's' : '' })}
                </Button>
              )}
              <span className="hidden items-center gap-2 text-xs text-muted md:flex">
                {t('overview.perRow')}
                <Segmented label={t('overview.camerasPerRow')} options={COLUMN_OPTIONS} value={columns} onChange={setColumns} />
              </span>
              {!viewer && (
                <Link to="/cameras" className="text-xs text-accent hover:underline">
                  {t('overview.manageCameras')}
                </Link>
              )}
            </div>
            {!loaded ? (
              error ? (
                <ErrorState error={error} onRetry={reloadPage} />
              ) : (
                <div role="status" aria-label={t('common.loading')} className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                  {[0, 1, 2].map((i) => (
                    <Skeleton key={i} className="aspect-video w-full rounded-[var(--radius-card)]" />
                  ))}
                </div>
              )
            ) : anyEnabled && enabled.length === 0 ? (
              <Card>
                <EmptyState title={t('overview.everyCameraIsHidden')} icon={<EyeOff className="size-7" />}>
                  <span className="block">{t('overview.theyStillRecordAndStay')}</span>
                  <Button className="mt-3" size="sm" icon={<Eye className="size-4" />} onClick={() => setShowHidden(true)}>
                    {t('overview.showTheHiddenCameras')}
                  </Button>
                </EmptyState>
              </Card>
            ) : enabled.length === 0 ? (
              <Card>
                <EmptyState title={t('overview.noCameraOn')} icon={<Video className="size-7" />}>
                  {t('overview.addACameraInCameras')}
                </EmptyState>
              </Card>
            ) : (
              <>
                {order.error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{t('overview.theOrderWasNotSaved')}{order.error}</p>}
                {phone ? (
                  <PhoneCameras cameras={enabled} heard={heard} onToggleSound={toggleSound} />
                ) : (
                  <CameraGrid
                    cameras={enabled}
                    columns={columns}
                    onReorder={viewer ? undefined : (ids) => order.save([...ids, ...order.shown.filter((c) => !enabled.includes(c)).map((c) => c.id)])}
                    hidden={order.hidden}
                    onToggleHidden={viewer ? undefined : order.toggleHidden}
                    heard={heard}
                    onToggleSound={toggleSound}
                  />
                )}
              </>
            )}
            {rows.length > 0 && !phone && <TimelineCard rows={rows} onSelect={(camera, at) => navigate(playbackAt(camera, at))} />}
          </section>
          <aside aria-label={t('overview.eventsAndStorage')} className="flex min-w-0 flex-col gap-4">
            <RecentEvents cameras={cameras} />
            <StorageCard storage={storage.data} error={storage.error} onRetry={storage.reload} />
          </aside>
        </div>
      )}
    </div>
  )
}

/** The events of the last 24 hours, of every camera or of `camera`; a click plays it. */
function RecentEvents({ cameras, camera = null }: { cameras: Camera[]; camera?: string | null }) {
  const now = useNow(60_000)
  const [kind, setKind] = useState<EventKind | null>(null)
  const query = useMemo(() => ({ camera, fromMs: now - DAY, toMs: now, kinds: kind ? [kind] : null }), [camera, now, kind])
  const events = useEvents(query)
  const names = useMemo(() => new Map(cameras.map((c) => [c.id, c.name])), [cameras])
  return (
    <Card className="flex min-h-0 flex-col">
      <CardHeader
        title={t('common.events')}
        subtitle={events.data ? t('overview.dataIn24H', { data: formatNumber(events.data.length) }) : undefined}
        icon={<Activity className="size-4" />}
        actions={
          <Button size="sm" variant="ghost" onClick={() => navigate('/events')}>
            {t('overview.seeAll')}<ArrowRight className="size-3.5" aria-hidden />
          </Button>
        }
      />
      <div role="group" aria-label={t('overview.filterTheEvents')} className="flex gap-1 overflow-x-auto border-b border-line px-3 py-2.5">
        {EVENT_FILTERS.map((f) => {
          const on = kind === f.kind
          return (
            <button
              key={f.label}
              type="button"
              aria-pressed={on}
              onClick={() => setKind(f.kind)}
              className={`h-8 shrink-0 rounded-full border px-2.5 text-xs ${on ? 'border-accent bg-accent/15 text-accent' : 'border-line text-muted hover:text-fg'}`}
            >
              {f.label}
            </button>
          )
        })}
      </div>
      {events.error instanceof UnavailableError ? (
        <Unavailable compact title={t('overview.eventsUnavailable')}>
          {t('overview.databaseUnavailableOnTheServer')}
        </Unavailable>
      ) : events.error ? (
        <ErrorState compact error={events.error} onRetry={events.reload} />
      ) : !events.data ? (
        <LoadingState compact />
      ) : events.data.length === 0 ? (
        <EmptyState title={t('overview.noEventIn24H')}>
          {cameras.some((c) => c.motion?.enabled && (camera === null || c.id === camera))
            ? kind
              ? t('overview.noneOfThisKindTry')
              : t('overview.detectionIsOnTheNext')
            : t('overview.turnDetectionOnInThe')}
        </EmptyState>
      ) : (
        <ul className="divide-y divide-line overflow-y-auto xl:max-h-[420px]">
          {events.data.slice(0, camera ? 30 : 8).map((e) => (
            <EventRow
              key={e.id}
              event={e}
              cameraName={names.get(e.camera) ?? e.camera}
              onClick={() => navigate(playbackAt(e.camera, e.start_ms))}
            />
          ))}
        </ul>
      )}
    </Card>
  )
}

