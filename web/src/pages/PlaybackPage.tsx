import { Bookmark as BookmarkIcon, ChevronLeft, ChevronRight, Download, Pause, Play, Radio, Shield } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { BookmarkDialog, BookmarkList } from '../components/playback/Bookmarks'
import { ExportDialog } from '../components/playback/ExportDialog'
import { ProtectDialog, ProtectedList } from '../components/playback/ProtectDialog'
import { RecordingPlayer } from '../components/playback/RecordingPlayer'
import { CameraPlayer } from '../components/cameras/CameraPlayer'
import { ControlTabs } from '../components/layout/ControlTabs'
import { EVENT_KIND_LABEL } from '../components/events/EventCard'
import { Timeline } from '../components/timeline/Timeline'
import { recordingPicture, useTimelineData } from '../components/timeline/useTimelineData'
import { Button } from '../components/ui/Button'
import { Badge, Card } from '../components/ui/Card'
import { EmptyState, ErrorState, LoadingState } from '../components/ui/States'
import { Segmented } from '../components/ui/Tabs'
import { useCapability, useIsDemo, useLive } from '../data/DataContext'
import { getBookmarks, getProtected } from '../api/endpoints'
import { useReadOnly } from '../auth/AuthGate'
import { useAsync, useInterval } from '../hooks/useAsync'
import { useNow } from '../hooks/useUi'
import { formatTime, fromDateInput, startOfDay, toDateInput } from '../lib/format'
import { objectLabel, parkedText } from '../lib/objects'
import { navigate, useLocation } from '../lib/router'
import type { Bookmark, Camera, NvrEvent, Recording } from '../types/api'
import { t } from '../lib/i18n'

const DAY = 86_400_000
const MINUTE = 60_000
const MAX_CAMERAS = 4
const SPEEDS = [1, 2, 4, 8] as const
type Speed = (typeof SPEEDS)[number]
/** Timeline scale, in minutes. */
const ZOOMS = [
  { value: 1440, label: '24 h' },
  { value: 360, label: '6 h' },
  { value: 60, label: '1 h' },
  { value: 10, label: '10 min' },
]
/** A click on an event starts this long before it. */
const LEAD_MS = 5_000

function sortedAll(recs: Record<string, Recording[]>, ids: string[]): Recording[] {
  return ids.flatMap((id) => recs[id] ?? []).sort((a, b) => a.start_ms - b.start_ms)
}

/** « Personne 87 % », « Véhicule 92 % (AB123CD) », « Voiture (garée) » when nothing else, else the kind of event. */
function eventTitle(e: NvrEvent): string {
  const best = [...e.objects].sort((a, b) => Number(a.parked === true) - Number(b.parked === true) || b.score - a.score)[0]
  if (!best) return EVENT_KIND_LABEL[e.kind]
  const plate = e.objects.find((o) => o.plate && !o.parked)?.plate
  const score = best.parked ? parkedText(best.label) : best.by_camera ? t('eventCard.byTheCamera') : `${Math.round(best.score * 100)} %`
  return `${objectLabel(best.label)} ${score}${plate ? ` (${plate})` : ''}`
}

const chip = (on: boolean) => `h-8 shrink-0 rounded-full border px-3 text-xs font-medium transition-colors disabled:opacity-40 ${on ? 'border-accent bg-accent/15 text-accent' : 'border-line text-muted hover:text-fg'}`

/** Live view of one camera, in the frame of its recordings. */
function LiveFrame({ camera, name, large }: { camera: Camera | undefined; name: string; large: boolean }) {
  return (
    <div className="card relative aspect-video overflow-hidden">
      {camera && <CameraPlayer camera={camera} active large={large} />}
      <span className="pointer-events-none absolute top-2 left-2 rounded bg-black/65 px-2 py-0.5 text-xs font-semibold text-white">{name}</span>
    </div>
  )
}

export function PlaybackPage() {
  const { query } = useLocation()
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)
  const demo = useIsDemo()
  const now = useNow(30_000)

  const initialT = Number(query.get('t')) || null
  const [selected, setSelected] = useState<string[]>(() => {
    // Several cameras (a journey): `camera=a,b,c`.
    const c = query.get('camera')
    return c ? [...new Set(c.split(',').filter(Boolean))] : []
  })
  const [day, setDay] = useState(() => startOfDay(initialT ?? Date.now()))
  const [position, setPosition] = useState<number | null>(initialT)
  const [playing, setPlaying] = useState(Boolean(initialT))
  // Live view in place of the recordings (`live=1`, from a camera tile).
  const [live, setLive] = useState(() => initialT === null && query.get('live') === '1')
  const clock = useNow(live ? 1_000 : 30_000)
  /** The instant shown: now in live view, else the playback position. */
  const at = live ? clock : position
  const [rate, setRate] = useState<Speed>(1)
  const [zoom, setZoom] = useState(60)
  const [exporting, setExporting] = useState(false)
  const canExport = useCapability('export') === true
  const canProtect = useCapability('protect') === true && !demo
  const readOnly = useReadOnly()
  const [protecting, setProtecting] = useState(false)
  const protectedList = useAsync(() => (canProtect ? getProtected() : Promise.resolve([])), [canProtect])
  const canBookmark = useCapability('bookmarks') === true && !demo
  const [bookmarking, setBookmarking] = useState(false)

  // Default selection once cameras are known.
  useEffect(() => {
    if (selected.length === 0 && cameras.length > 0) {
      const first = cameras.find((c) => c.enabled && c.recording_enabled) ?? cameras[0]
      if (first) setSelected([first.id])
    }
  }, [cameras, selected.length])

  const dayEnd = day + DAY
  const data = useTimelineData(selected, day, Math.min(dayEnd, Math.max(now, day + 1)))
  const isToday = day === startOfDay(now)
  useInterval(() => isToday && data.reload(), 60_000)
  const bookmarkList = useAsync((signal) => (canBookmark ? getBookmarks(day, dayEnd, signal) : Promise.resolve([] as Bookmark[])), [canBookmark, day, dayEnd])
  const shownBookmarks = useMemo(() => (bookmarkList.data ?? []).filter((b) => selected.includes(b.camera)), [bookmarkList.data, selected])
  const bookmarkMarkers = useMemo(() => {
    const out: Record<string, { id: string; at: number; label: string }[]> = {}
    for (const b of shownBookmarks) (out[b.camera] ??= []).push({ id: String(b.id), at: b.at_ms, label: b.note })
    return out
  }, [shownBookmarks])

  const recordings = data.data?.recordings ?? {}
  // Timeline preview: the picture of the recording under the pointer.
  const preview = useCallback((camera: string, at: number) => recordingPicture(data.data?.recordings, camera, at), [data.data])
  const all = useMemo(() => sortedAll(data.data?.recordings ?? {}, selected), [data.data, selected])
  const master = selected[0] ?? null

  // Without an explicit time, start on the latest recording of the day. Only
  // recordings of this day: just after another date is picked, `all` still
  // holds the previous day's until the new list comes, and a position there
  // showed nothing (and was kept).
  useEffect(() => {
    if (live || position !== null) return
    const ofDay = all.filter((r) => r.start_ms < dayEnd && r.end_ms > day)
    const last = ofDay[ofDay.length - 1]
    if (last) setPosition(Math.max(day, last.start_ms, Math.min(dayEnd - 1, last.end_ms) - 60_000))
  }, [all, position, day, dayEnd, live])

  // The live view follows the date past midnight.
  const today = startOfDay(now)
  useEffect(() => {
    if (live) setDay(today)
  }, [live, today])

  // Keep the URL shareable without adding history entries.
  useEffect(() => {
    const params = new URLSearchParams()
    if (master) params.set('camera', master)
    if (live) params.set('live', '1')
    else if (position !== null) params.set('t', String(Math.round(position)))
    navigate(`/playback?${params.toString()}`, { replace: true })
  }, [master, live, position === null ? null : Math.round(position / 5000)])

  const seek = useCallback(
    (t: number) => {
      setLive(false)
      setPosition(Math.max(day, Math.min(dayEnd - 1, t)))
    },
    [day, dayEnd],
  )
  const goLive = () => {
    setDay(startOfDay(Date.now()))
    setPosition(null)
    setPlaying(false)
    setLive(true)
  }
  const back10 = () => {
    if (!live) {
      if (position !== null) seek(position - 10_000)
      return
    }
    // The file being written may not be listed yet: start from what is.
    const end = Math.max(0, ...((master ? recordings[master] : undefined) ?? []).map((r) => r.end_ms))
    seek((end > 0 ? Math.min(clock, end) : clock) - 10_000)
    setPlaying(true)
  }
  const onGap = useCallback(
    (next: number | null) => {
      if (next === null || next >= dayEnd) setPlaying(false)
      else setPosition(next)
    },
    [dayEnd],
  )

  const toggleCamera = (id: string) =>
    setSelected((s) => (s.includes(id) ? s.filter((x) => x !== id) : s.length >= MAX_CAMERAS ? s : [...s, id]))

  const win = useMemo(() => {
    if (zoom >= 1440 || at === null) return { start: day, end: dayEnd }
    const half = (zoom * MINUTE) / 2
    const start = Math.max(day, Math.min(dayEnd - 2 * half, at - half))
    return { start, end: start + 2 * half }
  }, [zoom, at, day, dayEnd])

  // Events of the shown cameras, oldest first; the side list shows those of the timeline window.
  const events = useMemo(
    () => selected.flatMap((id) => data.data?.events?.[id] ?? []).sort((a, b) => a.start_ms - b.start_ms),
    [data.data, selected],
  )
  const inWindow = useMemo(() => events.filter((e) => e.start_ms >= win.start && e.start_ms < win.end).reverse(), [events, win])
  // The event being watched: the last one started before the clock.
  const current = live || position === null ? null : [...events].reverse().find((e) => e.start_ms <= position + LEAD_MS && (e.end_ms ?? e.start_ms) + 30_000 >= position) ?? null
  const playEvent = (e: NvrEvent) => {
    seek(e.start_ms - LEAD_MS)
    setPlaying(true)
  }
  const eventJump = (dir: -1 | 1) => {
    if (at === null) return
    const target = dir > 0 ? events.find((e) => e.start_ms - LEAD_MS > at + 1_000) : [...events].reverse().find((e) => e.start_ms - LEAD_MS < at - 3_000)
    if (target) playEvent(target)
  }

  const noVideo = demo ? t('playback.demoModeRecordingsAreFictional') : all.length === 0 ? t('playback.noRecordingOnThatDay') : null
  const noEvent = events.length === 0 ? t('playback.noEventOnThatDay') : null
  const nameOf = (id: string) => cameras.find((c) => c.id === id)?.name ?? id
  const codecOf = (id: string) => cameras.find((c) => c.id === id)?.codec ?? null

  return (
    <>
      <div className="mb-3">
        <ControlTabs current="playback" camera={selected.length === 1 ? selected[0] : null} />
      </div>
      <header className="mb-4 flex flex-wrap items-center gap-x-4 gap-y-3">
        <input
          type="date"
          aria-label={t('common.day')}
          className="h-9 rounded-md border border-line bg-bg-2 px-2 text-sm"
          value={toDateInput(day)}
          max={toDateInput(now)}
          onChange={(e) => {
            const d = fromDateInput(e.target.value)
            if (d === null) return
            setLive(false)
            setDay(d)
            setPosition(null)
            setPlaying(false)
          }}
        />
        <div role="group" aria-label={t('playback.shownCamerasMAXCAMERASAt', { MAX_CAMERAS })} className="flex max-w-full gap-1.5 overflow-x-auto">
          {!loaded ? (
            <span className="text-xs text-muted">{t('common.loading')}</span>
          ) : (
            cameras.map((c) => {
              const on = selected.includes(c.id)
              const full = !on && selected.length >= MAX_CAMERAS
              return (
                <button
                  key={c.id}
                  type="button"
                  aria-pressed={on}
                  disabled={full}
                  title={full ? t('playback.mAXCAMERASCamerasAtMost', { MAX_CAMERAS }) : undefined}
                  onClick={() => toggleCamera(c.id)}
                  className={chip(on)}
                >
                  {c.name}
                </button>
              )
            })
          )}
          {demo && <Badge tone="demo">{t('common.demo')}</Badge>}
        </div>
        <div className="flex flex-wrap gap-2 lg:ml-auto">
          {canBookmark && (
            <Button icon={<BookmarkIcon className="size-4" />} disabledReason={readOnly ?? (at === null ? t('playback.noPlaybackPosition') : null)} onClick={() => setBookmarking(true)}>
              {t('playback.bookmark')}
            </Button>
          )}
          {canProtect && (
            <Button icon={<Shield className="size-4" />} disabledReason={noVideo ?? readOnly} onClick={() => setProtecting(true)}>
              {t('playback.protect')}
            </Button>
          )}
          <Button
            variant="primary"
            icon={<Download className="size-4" />}
            disabledReason={selected.length === 0 ? t('playback.chooseAtLeastOneCamera') : noVideo ?? (canExport ? null : t('playback.exportNeedsFFmpegOnThe'))}
            onClick={() => setExporting(true)}
          >
            {t('playback.exportMP4')}
          </Button>
        </div>
      </header>

      {selected.length === 0 ? (
        <Card>
          <EmptyState title={t('playback.chooseAtLeastOneCamera')} />
        </Card>
      ) : data.error ? (
        <Card>
          <ErrorState error={data.error} onRetry={data.reload} />
        </Card>
      ) : !data.data ? (
        <LoadingState label={t('playback.loadingRecordings')} />
      ) : (
        <div className="space-y-4">
          <div className="flex flex-wrap gap-4">
            <div className={`grid min-w-0 flex-[999_1_640px] content-start gap-2 ${selected.length > 1 ? 'grid-cols-1 sm:grid-cols-2' : ''}`}>
              {selected.map((id) => live ? (
                <LiveFrame key={id} camera={cameras.find((c) => c.id === id)} name={nameOf(id)} large={selected.length === 1} />
              ) : (
                <RecordingPlayer
                  camera={id}
                  key={id}
                  name={nameOf(id)}
                  codec={codecOf(id)}
                  masks={cameras.find((c) => c.id === id)?.privacy_masks ?? []}
                  width={cameras.find((c) => c.id === id)?.width ?? null}
                  height={cameras.find((c) => c.id === id)?.height ?? null}
                  recordings={recordings[id] ?? []}
                  position={position ?? day}
                  playing={playing}
                  rate={rate}
                  master={id === master}
                  clock={selected.length > 1 && id === master}
                  onTime={id === master ? setPosition : undefined}
                  onGap={id === master ? onGap : undefined}
                />
              ))}
            </div>

            {data.data.events !== null && (
              <Card className="flex min-w-0 flex-[1_1_300px] flex-col lg:max-w-[340px]">
                <h2 className="px-4 pt-3.5 pb-2 text-[15px] font-semibold">{t('playback.inThisPeriod')}</h2>
                {inWindow.length === 0 ? (
                  <p className="px-4 pb-3 text-sm text-muted">{t('playback.noEventInTheShown')}</p>
                ) : (
                  <ul className="max-h-72 overflow-y-auto pb-2 lg:max-h-[min(60vh,560px)]">
                    {inWindow.map((e) => {
                      const ai = e.objects.length > 0
                      const on = e.id === current?.id
                      return (
                        <li key={e.id}>
                          <button
                            type="button"
                            aria-current={on ? 'true' : undefined}
                            onClick={() => playEvent(e)}
                            className={`flex w-full items-center gap-2.5 px-4 py-2 text-left transition-colors hover:bg-line/40 ${on ? 'bg-line/60' : ''}`}
                          >
                            <span className="w-16 shrink-0 font-mono text-xs text-muted tabular">{formatTime(e.start_ms, true)}</span>
                            <span className={`size-2 shrink-0 rounded-full ${ai ? 'bg-info' : 'bg-motion'}`} aria-hidden />
                            <span className="flex min-w-0 flex-col">
                              <span className="truncate text-[13px] font-semibold">{eventTitle(e)}</span>
                              <span className="truncate text-xs text-muted">{nameOf(e.camera)}</span>
                            </span>
                          </button>
                        </li>
                      )
                    })}
                  </ul>
                )}
                <p className="mt-auto border-t border-line px-4 py-3 text-xs text-muted">
                  {selected.length > 1
                    ? t('playback.clickAnEventTheCameras')
                    : t('playback.clickAnEventTheVideo')}
                </p>
              </Card>
            )}
          </div>

          <Card className="flex flex-col gap-3 px-4 py-3.5 sm:px-5">
            <div className="flex flex-wrap items-center gap-2.5">
              <button
                type="button"
                aria-label={t('playback.back10S')}
                title={noVideo ?? t('playback.back10S')}
                disabled={noVideo !== null}
                onClick={back10}
                className="size-10 rounded-lg border border-line font-mono text-xs hover:bg-line/40 disabled:opacity-40"
              >
                −10
              </button>
              <button
                type="button"
                aria-label={playing ? t('playback.pause') : t('common.play')}
                title={live ? t('playback.live') : noVideo ?? (playing ? t('playback.pause') : t('common.play'))}
                disabled={live || noVideo !== null}
                onClick={() => setPlaying(!playing)}
                className="flex size-12 items-center justify-center rounded-full bg-accent text-on-accent hover:brightness-110 disabled:opacity-40"
              >
                {playing ? <Pause className="size-[18px]" fill="currentColor" aria-hidden /> : <Play className="ml-0.5 size-[18px]" fill="currentColor" aria-hidden />}
              </button>
              <button
                type="button"
                aria-label={t('playback.forward10S')}
                title={live ? t('playback.live') : noVideo ?? t('playback.forward10S')}
                disabled={live || noVideo !== null}
                onClick={() => position !== null && seek(position + 10_000)}
                className="size-10 rounded-lg border border-line font-mono text-xs hover:bg-line/40 disabled:opacity-40"
              >
                +10
              </button>
              <span className="mx-1 font-mono text-[22px] tabular" aria-live="off">
                {at !== null ? formatTime(at, true) : '—'}
              </span>
              <Button size="sm" variant={live ? 'primary' : 'secondary'} aria-pressed={live} icon={<Radio className="size-4" />} title={t('playback.watchLive')} onClick={goLive}>
                {t('playback.live')}
              </Button>
              {!live && <Segmented label={t('playback.speed')} options={SPEEDS.map((s) => ({ value: s, label: `×${s}` }))} value={rate} onChange={setRate} />}
              <div className="flex gap-1.5">
                <Button size="sm" icon={<ChevronLeft className="size-4" />} disabledReason={noEvent} onClick={() => eventJump(-1)} aria-label={t('playback.previousEvent')} title={noEvent ?? t('playback.previousEvent')}>
                  <span className="sr-only">{t('playback.previousEvent')}</span>
                </Button>
                <Button size="sm" disabledReason={noEvent} onClick={() => eventJump(1)}>
                  {t('playback.nextEvent')}
                  <ChevronRight className="size-4" aria-hidden />
                </Button>
              </div>
              <div className="flex items-center gap-2 lg:ml-auto">
                <span className="text-xs text-muted">{t('playback.zoom')}</span>
                <Segmented label={t('playback.timelineScale')} options={ZOOMS} value={zoom} onChange={setZoom} />
              </div>
            </div>
            <div className="overflow-x-auto">
              <div className="min-w-[520px]">
                <Timeline
                  rows={selected.map((id) => ({ id, label: nameOf(id) }))}
                  start={win.start}
                  end={win.end}
                  now={now}
                  recordings={data.data.periods}
                  motion={data.data.motion}
                  events={data.data.markers}
                  bookmarks={canBookmark ? bookmarkMarkers : undefined}
                  cursor={at}
                  activeRow={master}
                  onSelect={(_, t) => {
                    if (live) {
                      if (t >= clock) return
                      setPlaying(true)
                    }
                    seek(t)
                  }}
                  preview={preview}
                />
              </div>
            </div>
          </Card>
          <ExportDialog
            open={exporting}
            onClose={() => setExporting(false)}
            cameras={selected.map((id) => ({ id, name: nameOf(id), codec: codecOf(id) }))}
            initialCamera={master}
            day={day}
            position={at}
          />
          {canBookmark && (
            <>
              <BookmarkDialog
                open={bookmarking}
                onClose={() => setBookmarking(false)}
                onAdded={bookmarkList.reload}
                cameras={selected.map((id) => ({ id, name: nameOf(id) }))}
                initialCamera={master}
                position={at}
              />
              <BookmarkList
                list={bookmarkList.data ? shownBookmarks : null}
                error={bookmarkList.error}
                onReload={bookmarkList.reload}
                names={nameOf}
                readOnly={readOnly}
                onPlay={(b) => {
                  seek(b.at_ms - LEAD_MS)
                  setPlaying(true)
                  window.scrollTo({ top: 0, behavior: 'smooth' })
                }}
              />
            </>
          )}
          {canProtect && (
            <>
              <ProtectDialog
                open={protecting}
                onClose={() => setProtecting(false)}
                onProtected={protectedList.reload}
                cameras={selected.map((id) => ({ id, name: nameOf(id) }))}
                initialCamera={master}
                day={day}
                position={at}
              />
              <ProtectedList
                list={protectedList.data}
                error={protectedList.error}
                onReload={protectedList.reload}
                names={nameOf}
                readOnly={readOnly}
                onPlay={(p) => {
                  setSelected((s) => (s.includes(p.camera) ? s : [p.camera, ...s].slice(0, MAX_CAMERAS)))
                  setLive(false)
                  setDay(startOfDay(p.start_ms))
                  setPosition(p.start_ms)
                  setPlaying(true)
                  window.scrollTo({ top: 0, behavior: 'smooth' })
                }}
              />
            </>
          )}
          <p className="text-xs text-muted">
            {t('playback.hLSPlaybackConsecutiveSegmentsPlay')}
          </p>
        </div>
      )}
    </>
  )
}
