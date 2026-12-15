import { Activity, ArrowRight, Eye, EyeOff, MonitorPlay, Video } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { describeError, UnavailableError } from '../api/client'
import { getCameraOrder, setCameraOrder } from '../api/endpoints'
import { CameraGrid, type GridColumns } from '../components/cameras/CameraCard'
import { PhoneCameras } from '../components/cameras/PhoneCameras'
import { EventRow } from '../components/events/EventCard'
import { StorageCard } from '../components/storage/StorageCard'
import { TimelineCard } from '../components/timeline/TimelineCard'
import { Button } from '../components/ui/Button'
import { Card, CardHeader } from '../components/ui/Card'
import { useIsViewer } from '../auth/AuthGate'
import { Segmented } from '../components/ui/Tabs'
import { EmptyState, ErrorState, LoadingState, Unavailable } from '../components/ui/States'
import { useIsDemo, useLive } from '../data/DataContext'
import { useAsync } from '../hooks/useAsync'
import { useEvents } from '../hooks/useEvents'
import { useStorage } from '../hooks/useStorage'
import { useMediaQuery, useNow } from '../hooks/useUi'
import { formatNumber } from '../lib/format'
import { Link, navigate } from '../lib/router'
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

function RecentEvents({ cameras }: { cameras: Camera[] }) {
  const now = useNow(60_000)
  const [kind, setKind] = useState<EventKind | null>(null)
  const query = useMemo(() => ({ camera: null, fromMs: now - DAY, toMs: now, kinds: kind ? [kind] : null }), [now, kind])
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
          {cameras.some((c) => c.motion?.enabled)
            ? kind
              ? t('overview.noneOfThisKindTry')
              : t('overview.detectionIsOnTheNext')
            : t('overview.turnDetectionOnInThe')}
        </EmptyState>
      ) : (
        <ul className="divide-y divide-line overflow-y-auto xl:max-h-[420px]">
          {events.data.slice(0, 8).map((e) => (
            <EventRow
              key={e.id}
              event={e}
              cameraName={names.get(e.camera) ?? e.camera}
              onClick={() => navigate(`/playback?camera=${encodeURIComponent(e.camera)}&t=${e.start_ms}`)}
            />
          ))}
        </ul>
      )}
    </Card>
  )
}

export function OverviewPage() {
  const viewer = useIsViewer()
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)
  const error = useLive((s) => s.error)
  const storage = useStorage()
  const order = useCameraOrder(cameras, !viewer)
  const [showHidden, setShowHidden] = useState(false)
  const hiddenCount = order.shown.filter((c) => c.enabled && order.hidden.includes(c.id)).length
  // Cameras hidden from the overview (a second lens that only zooms…) still
  // record and stay in Playback, Videos, Events and the wall.
  const enabled = order.shown.filter((c) => c.enabled && (showHidden || !order.hidden.includes(c.id)))
  // Every camera on may be hidden (a single camera hidden by mistake): the
  // overview then says so and offers to show them, never « no camera ».
  const anyEnabled = order.shown.some((c) => c.enabled)
  // Rows only change when cameras are added/renamed, not on every live update.
  const rowsKey = JSON.stringify(enabled.map((c) => [c.id, c.name]))
  const rows = useMemo(() => (JSON.parse(rowsKey) as [string, string][]).map(([id, label]) => ({ id, label })), [rowsKey])
  const [columns, setColumns] = useColumns()
  // Phones: one camera large, the others small (see PhoneCameras).
  const phone = !useMediaQuery('(min-width: 768px)')

  return (
    <div className="grid grid-cols-1 gap-5 xl:grid-cols-[minmax(0,1fr)_360px]">
      <section aria-labelledby="cams-title" className="flex min-w-0 flex-col gap-4">
        <div className="flex flex-wrap items-center gap-3">
          <h2 id="cams-title" className="text-[15px] font-semibold">
            {t('common.cameras')}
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
          <Link to="/mur" className="hidden h-9 items-center gap-2 sm:inline-flex rounded-lg bg-accent px-3.5 text-[13px] font-semibold text-on-accent hover:bg-accent/90">
            <MonitorPlay className="size-4" aria-hidden />
            {t('overview.openTheVideoWall')}
          </Link>
        </div>
        {!loaded ? (
          error ? <ErrorState error={error} /> : <LoadingState />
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
              <PhoneCameras cameras={enabled} />
            ) : (
              <CameraGrid
                cameras={enabled}
                columns={columns}
                onReorder={viewer ? undefined : (ids) => order.save([...ids, ...order.shown.filter((c) => !enabled.includes(c)).map((c) => c.id)])}
                hidden={order.hidden}
                onToggleHidden={viewer ? undefined : order.toggleHidden}
              />
            )}
          </>
        )}
        {rows.length > 0 && !phone && <TimelineCard rows={rows} onSelect={(camera, at) => navigate(`/playback?camera=${encodeURIComponent(camera)}&t=${Math.round(at)}`)} />}
      </section>
      <aside aria-label={t('overview.eventsAndStorage')} className="flex min-w-0 flex-col gap-4">
        <RecentEvents cameras={cameras} />
        <StorageCard storage={storage.data} error={storage.error} onRetry={storage.reload} />
      </aside>
    </div>
  )
}
