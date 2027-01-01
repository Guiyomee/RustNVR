import { ChevronLeft, ChevronRight, CircleAlert, Clock, Download, FastForward, Loader2, Play } from 'lucide-react'
import { useMemo, useRef, useState } from 'react'
import { describeError } from '../api/client'
import { getMotion, getTimelapseRuleVideos, getTimelapses, timelapseRuleUrl, timelapseUrl } from '../api/endpoints'
import { ON_DEMAND } from '../components/cameras/TimelapseCard'
import { Button } from '../components/ui/Button'
import { Card, CardHeader, PageHeader } from '../components/ui/Card'
import { EmptyState, ErrorState, LoadingState } from '../components/ui/States'
import { useIsDemo, useLive } from '../data/DataContext'
import { useAsync, useInterval } from '../hooks/useAsync'
import { formatBytes } from '../lib/format'
import { t } from '../lib/i18n'
import { periodLabel, periodStart } from '../lib/timelapse'
import type { Timelapse } from '../types/api'

/** How often the lists are read again while a time-lapse is on its way. */
const REFRESH_MS = 15_000

/** A time-lapse of a camera: the daily one (`rule` empty) or one of a rule. */
interface Item extends Timelapse {
  key: string
  camera: string
  rule: string
  ruleName: string
}

interface Lists {
  items: Item[]
  /** Cameras whose lists could not be read, and why. */
  failures: { camera: string; error: unknown }[]
}

const ready = (i: Timelapse) => (i.state ?? 'ready') === 'ready'

/** Every time-lapse of a camera: daily, of its rules, on demand. */
async function itemsOf(camera: string): Promise<Item[]> {
  // Without the detection settings, the daily videos still show.
  const motion = await getMotion(camera).catch(() => null)
  const kinds = [
    { id: '', name: t('timelapseCard.daily') },
    ...(motion?.timelapses ?? []).map((r) => ({ id: r.id, name: r.name })),
    { id: ON_DEMAND, name: t('timelapseCard.onDemand') },
  ]
  const lists = await Promise.all(
    kinds.map(async (k) => {
      const list = k.id === '' ? await getTimelapses(camera) : await getTimelapseRuleVideos(camera, k.id)
      return list.map((v) => ({ ...v, key: `${camera}/${k.id}/${v.day}`, camera, rule: k.id, ruleName: k.name }))
    }),
  )
  return lists.flat()
}

/** The time-lapses of every camera; a camera that fails does not hide the others. */
async function readAll(cameras: string[]): Promise<Lists> {
  const results = await Promise.allSettled(cameras.map(itemsOf))
  const out: Lists = { items: [], failures: [] }
  results.forEach((r, i) => {
    if (r.status === 'fulfilled') out.items.push(...r.value)
    else out.failures.push({ camera: cameras[i] ?? '', error: r.reason })
  })
  return out
}

const urlOf = (i: Item) => (i.rule ? timelapseRuleUrl(i.camera, i.rule, i.day) : timelapseUrl(i.camera, i.day))

/** « Time-lapse »: the videos of every camera, by day, played one after the other. */
export function TimelapsesPage() {
  const demo = useIsDemo()
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)
  const ids = cameras.map((c) => c.id)
  const idsKey = ids.join(',')
  const name = (id: string) => cameras.find((c) => c.id === id)?.name ?? id
  const lists = useAsync(() => (demo || !loaded ? Promise.resolve(null) : readAll(ids)), [demo, loaded, idsKey])
  const [camera, setCamera] = useState('')
  const [chosen, setChosen] = useState<string | null>(null)
  const playerRef = useRef<HTMLDivElement>(null)
  const videoRef = useRef<HTMLVideoElement>(null)

  // Newest first; on the same day, the cameras in the order of the overview.
  const all = useMemo(() => {
    const order = new Map(idsKey.split(',').map((id, i) => [id, i]))
    return [...(lists.data?.items ?? [])].sort(
      (a, b) =>
        periodStart(b.day).localeCompare(periodStart(a.day)) ||
        a.day.localeCompare(b.day) ||
        (order.get(a.camera) ?? 0) - (order.get(b.camera) ?? 0) ||
        a.rule.localeCompare(b.rule),
    )
  }, [lists.data, idsKey])
  const pending = all.some((i) => !ready(i) && i.state !== 'failed')
  useInterval(lists.reload, pending ? REFRESH_MS : null)

  const cam = ids.includes(camera) ? camera : ''
  const shown = cam ? all.filter((i) => i.camera === cam) : all
  const days = [...new Set(shown.map((i) => i.day))]
  const current = shown.find((i) => i.key === chosen && ready(i)) ?? shown.find(ready) ?? null
  // Previous and next: the same time-lapse of the same camera, another day.
  const series = current ? shown.filter((i) => ready(i) && i.camera === current.camera && i.rule === current.rule) : []
  const at = series.findIndex((i) => i.key === current?.key)
  const older = series[at + 1]
  const newer = at > 0 ? series[at - 1] : undefined

  const pick = (i: Item) => {
    setChosen(i.key)
    // Already in the player: it is not loaded again, so it would not start.
    if (i.key === current?.key) void videoRef.current?.play().catch(() => undefined)
    // On a phone the player is above the list.
    playerRef.current?.scrollIntoView({ block: 'nearest' })
  }

  const header = <PageHeader title={t('nav.timeLapses')} description={t('timelapses.everyCameraByDay')} />
  if (demo) {
    return (
      <>
        {header}
        <Card>
          <EmptyState title={t('common.notAvailableInDemoMode')} icon={<FastForward className="size-7" />} />
        </Card>
      </>
    )
  }
  return (
    <>
      {header}
      {lists.error ? (
        <ErrorState error={lists.error} onRetry={lists.reload} />
      ) : !lists.data ? (
        <LoadingState />
      ) : (
        <div className="space-y-4">
          <label className="block w-fit text-sm">
            {t('common.camera')}
            <select className="mt-1 block h-9 rounded-md border border-line bg-bg-2 px-2 text-sm" value={cam} onChange={(e) => setCamera(e.target.value)}>
              <option value="">{t('common.all')}</option>
              {cameras.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          {lists.data.failures.map((f) => (
            <p key={f.camera} role="alert" className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">
              {name(f.camera)} : {describeError(f.error)}
            </p>
          ))}
          {shown.length === 0 ? (
            <Card>
              <EmptyState title={t('timelapseCard.noTimeLapse')} icon={<FastForward className="size-7" />}>
                {t('timelapses.tickDailyTimeLapseIn')}
              </EmptyState>
            </Card>
          ) : (
            <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_340px]">
              <div ref={playerRef} className="scroll-mt-20">
                <Card>
                  <CardHeader
                    title={current ? `${name(current.camera)} · ${periodLabel(current.day)}` : t('nav.timeLapses')}
                    subtitle={current?.ruleName}
                    actions={
                      current && (
                        <a
                          href={urlOf(current)}
                          download={`${current.camera}-${current.rule ? `${current.rule}-` : ''}${current.day}.mp4`}
                          className="inline-flex size-8 items-center justify-center rounded-md border border-line hover:bg-line/60"
                          title={t('timelapseCard.download')}
                          aria-label={t('timelapseCard.downloadTheTimeLapseOf', { day: periodLabel(current.day) })}
                        >
                          <Download className="size-3.5" aria-hidden />
                        </a>
                      )
                    }
                  />
                  <div className="space-y-3 p-4">
                    {current ? (
                      // Started by itself once a video was picked, not when the page opens.
                      <video ref={videoRef} key={current.key} src={urlOf(current)} controls playsInline autoPlay={current.key === chosen} preload="metadata" className="aspect-video w-full rounded-md bg-black" />
                    ) : (
                      <div className="flex aspect-video w-full items-center justify-center rounded-md bg-black text-sm text-muted">{t('timelapseCard.theVideoWillShowHere')}</div>
                    )}
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <Button size="sm" icon={<ChevronLeft className="size-4" />} disabledReason={older ? null : t('timelapses.noOlderVideo')} onClick={() => older && pick(older)}>
                        {t('timelapses.previous')}
                      </Button>
                      <Button size="sm" disabledReason={newer ? null : t('timelapses.noNewerVideo')} onClick={() => newer && pick(newer)}>
                        {t('timelapses.next')}
                        <ChevronRight className="size-4" aria-hidden />
                      </Button>
                    </div>
                  </div>
                </Card>
              </div>
              <Card className="max-h-[70vh] overflow-y-auto">
                {days.map((day) => (
                  <section key={day}>
                    <h2 className="sticky top-0 z-10 border-b border-line bg-card px-3 py-2 text-xs font-semibold text-muted">{periodLabel(day)}</h2>
                    <ul className="divide-y divide-line border-b border-line">
                      {shown
                        .filter((i) => i.day === day)
                        .map((i) => (
                          <li key={i.key}>
                            <Row item={i} camera={name(i.camera)} active={i.key === current?.key} onPick={() => pick(i)} />
                          </li>
                        ))}
                    </ul>
                  </section>
                ))}
              </Card>
            </div>
          )}
        </div>
      )}
    </>
  )
}

/** A time-lapse of the list: played on a click once it is ready, else where it is. */
function Row({ item, camera, active, onPick }: { item: Item; camera: string; active: boolean; onPick: () => void }) {
  if (ready(item)) {
    return (
      <button type="button" aria-current={active || undefined} onClick={onPick} className={`flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-line/40 ${active ? 'bg-line/40 text-accent' : ''}`}>
        <span className="min-w-0 flex-1">
          <span className="block truncate">{camera}</span>
          <span className="block truncate text-xs text-muted">
            {item.ruleName} · {formatBytes(item.bytes)}
          </span>
        </span>
        <Play className="size-3.5 shrink-0" aria-hidden />
      </button>
    )
  }
  return (
    <div className="px-3 py-2 text-sm">
      <span className="block truncate">{camera}</span>
      <span className="block truncate text-xs text-muted">{item.ruleName}</span>
      {item.state === 'failed' ? (
        <span className="flex items-start gap-1 text-xs text-err">
          <CircleAlert className="mt-px size-3.5 shrink-0" aria-hidden />
          <span className="min-w-0 break-words">{item.error ?? t('timelapseCard.failed')}</span>
        </span>
      ) : (
        <span className="flex items-center gap-1.5 text-xs text-muted">
          {item.state === 'making' ? <Loader2 className="size-3.5 animate-spin text-accent" aria-hidden /> : <Clock className="size-3.5" aria-hidden />}
          {item.state === 'making' ? `${t('timelapseCard.beingMade')} ${item.percent ?? 0} %` : t('timelapseCard.waitingOneAtATime')}
        </span>
      )}
    </div>
  )
}
