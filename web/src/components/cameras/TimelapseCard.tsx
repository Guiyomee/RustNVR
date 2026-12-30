import { CircleAlert, Clock, Download, Film, Loader2, Play, RotateCcw, Square, Trash2 } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { deleteTimelapse, deleteTimelapseRuleVideo, getMotion, getTimelapseRuleVideos, getTimelapses, makeTimelapse, makeTimelapseOnce, makeTimelapseRuleVideo, timelapseRuleUrl, timelapseUrl } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useData, useIsDemo } from '../../data/DataContext'
import { useAsync, useInterval } from '../../hooks/useAsync'
import { useNow } from '../../hooks/useUi'
import { formatBytes, fromDateInput, formatDate, startOfDay, toDateInput } from '../../lib/format'
import { t } from '../../lib/i18n'
import { PERIODS, STYLES, periodLabel, periodName } from '../../lib/timelapse'
import type { Camera, Timelapse, TimelapseRule } from '../../types/api'
import { Button } from '../ui/Button'
import { Card, CardHeader } from '../ui/Card'
import { ConfirmDialog, Modal } from '../ui/Modal'
import { NEW_RULE, RuleCard } from './TimelapseRulesEditor'
import { EmptyState, ErrorState, LoadingState } from '../ui/States'

const DAY = 86_400_000
/** How often the list is read again while a time-lapse is on its way. */
const REFRESH_MS = 3_000

const ready = (i: Timelapse) => (i.state ?? 'ready') === 'ready'

/** Id of the time-lapses made once with settings of their own (as the server). */
export const ON_DEMAND = 'demande'
const onDemand = (): TimelapseRule => ({ ...NEW_RULE, id: ON_DEMAND, name: t('timelapseCard.onDemand') })

/** The time-lapses of a camera, daily, of its rules and made on demand: watched, downloaded, made again. */
export function TimelapseCard({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const motion = useAsync(() => (demo ? Promise.resolve(null) : getMotion(camera.id)), [demo, camera.id])
  const [stamp, setStamp] = useState(0)
  const once = useAsync(() => (demo ? Promise.resolve([]) : getTimelapseRuleVideos(camera.id, ON_DEMAND)), [demo, camera.id, stamp])
  const [tab, setTab] = useState('')
  const [preparing, setPreparing] = useState(false)
  // The video asked last: shown once it is ready.
  const [asked, setAsked] = useState<string | null>(null)
  const saved = motion.data?.timelapses ?? []
  const rules = (once.data?.length ?? 0) > 0 || tab === ON_DEMAND ? [...saved, onDemand()] : saved
  const rule = rules.find((r) => r.id === tab) ?? null
  const tabs =
    rules.length === 0 ? null : (
      <div className="flex flex-wrap gap-1.5 border-b border-line px-4 py-2" role="tablist" aria-label={t('timelapseCard.timeLapses')}>
        {[{ id: '', name: t('timelapseCard.daily') }, ...rules].map((r) => (
          <button
            key={r.id}
            type="button"
            role="tab"
            aria-selected={(rule?.id ?? '') === r.id}
            onClick={() => setTab(r.id)}
            className={`rounded-full border px-2.5 py-1 text-xs ${(rule?.id ?? '') === r.id ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted hover:text-fg'}`}
          >
            {r.name}
          </button>
        ))}
      </div>
    )
  return (
    <>
      <TimelapseList key={`${rule?.id ?? ''}-${stamp}`} camera={camera} rule={rule} tabs={tabs} firstAsked={asked} onPrepare={() => setPreparing(true)} />
      <PrepareDialog
        open={preparing}
        camera={camera}
        rules={saved}
        start={rule?.id ?? ''}
        onClose={() => setPreparing(false)}
        onMade={(kind, name) => {
          setPreparing(false)
          setAsked(name)
          setTab(kind)
          setStamp((s) => s + 1)
        }}
      />
    </>
  )
}

/** « Préparer »: a day, and the time-lapse to make of it — daily, one of the rules, or made to measure once. */
function PrepareDialog({ open, camera, rules, start, onClose, onMade }: { open: boolean; camera: Camera; rules: TimelapseRule[]; start: string; onClose: () => void; onMade: (kind: string, name: string) => void }) {
  const { source } = useData()
  const readOnly = useReadOnly()
  const now = useNow(60_000)
  const yesterday = toDateInput(startOfDay(now) - DAY / 2)
  const [day, setDay] = useState(yesterday)
  const [kind, setKind] = useState(start)
  const [custom, setCustom] = useState<TimelapseRule>(onDemand())
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (open) setKind(start)
  }, [open, start])
  const rule = kind === ON_DEMAND ? custom : rules.find((r) => r.id === kind) ?? null
  const name = rule ? periodName(rule.period, day) : day
  const kinds = [{ id: '', name: t('timelapseCard.dailyOnePictureAMinute') }, ...rules.map((r) => ({ id: r.id, name: r.name })), { id: ON_DEMAND, name: t('timelapseCard.madeToMeasure') }]
  const make = async () => {
    setBusy(true)
    try {
      if (kind === ON_DEMAND) await makeTimelapseOnce(camera.id, name, custom)
      else if (rule) await makeTimelapseRuleVideo(camera.id, rule.id, name)
      else await makeTimelapse(camera.id, name)
      onMade(kind, name)
    } catch (err) {
      source.store.notify('error', `${camera.name} : ${describeError(err)}`, camera.id)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      open={open}
      title={t('timelapseCard.makeATimeLapse')}
      onClose={onClose}
      wide
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" icon={<Film className="size-3.5" />} disabledReason={readOnly ?? (busy ? t('timelapseCard.sending') : null)} onClick={() => void make()}>
            {t('timelapseCard.make')}
          </Button>
        </>
      }
    >
      <div className="space-y-3 text-sm">
        <label className="flex items-center gap-2">
          {t('common.day')}
          <input type="date" className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={day} max={yesterday} onChange={(e) => e.target.value && setDay(e.target.value)} />
        </label>
        <div className="space-y-1.5" role="radiogroup" aria-label={t('timelapseCard.timeLapse')}>
          {kinds.map((k) => (
            <label key={k.id} className="flex items-center gap-2">
              <input type="radio" className="size-4 accent-accent" checked={kind === k.id} onChange={() => setKind(k.id)} />
              {k.name}
            </label>
          ))}
        </div>
        {kind === ON_DEMAND && <RuleCard rule={custom} onChange={setCustom} reason={readOnly} compact motionOnly={camera.record_mode === 'motion'} />}
        <p className="text-xs text-muted">
          {rule && rule.period !== 'day'
            ? t('timelapseCard.theVideoCoversNameUp', { name: periodLabel(name) })
            : t('timelapseCard.theVideoOfThatDay')}{' '}
          {kind === ON_DEMAND && t('timelapseCard.storedInTheOnDemand')}
        </p>
      </div>
    </Modal>
  )
}

/** What a rule makes, in a few words. */
function ruleSummary(r: TimelapseRule): string {
  if (r.id === ON_DEMAND) return t('timelapseCard.madeWithMakeMadeTo')
  const style = STYLES.find((s) => s.value === r.style)?.label ?? r.style
  const period = PERIODS.find((p) => p.value === r.period)?.label.toLowerCase() ?? r.period
  return t('timelapseCard.styleOneVideoPerPeriod', { style, period, keep_days: r.keep_days })
}

function TimelapseList({ camera, rule, tabs, firstAsked, onPrepare }: { camera: Camera; rule: TimelapseRule | null; tabs: ReactNode; firstAsked: string | null; onPrepare: () => void }) {
  const demo = useIsDemo()
  const readOnly = useReadOnly()
  const { source } = useData()
  const calls = rule
    ? {
        list: () => getTimelapseRuleVideos(camera.id, rule.id),
        url: (n: string) => timelapseRuleUrl(camera.id, rule.id, n),
        make: (n: string) => makeTimelapseRuleVideo(camera.id, rule.id, n),
        remove: (n: string) => deleteTimelapseRuleVideo(camera.id, rule.id, n),
      }
    : {
        list: () => getTimelapses(camera.id),
        url: (n: string) => timelapseUrl(camera.id, n),
        make: (n: string) => makeTimelapse(camera.id, n),
        remove: (n: string) => deleteTimelapse(camera.id, n),
      }
  const list = useAsync(() => (demo ? Promise.resolve([]) : calls.list()), [demo, camera.id])
  const [day, setDay] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // The day asked here: shown in the player once it is ready.
  const [asked, setAsked] = useState<string | null>(firstAsked)
  const items = list.data ?? []
  const videos = items.filter(ready)
  const pending = items.some((i) => !ready(i) && i.state !== 'failed')
  useInterval(list.reload, pending ? REFRESH_MS : null)
  useEffect(() => {
    if (asked && videos.some((v) => v.day === asked)) {
      setDay(asked)
      setAsked(null)
    }
  }, [asked, videos])
  const shown = day && videos.some((i) => i.day === day) ? day : (videos[0]?.day ?? null)
  const label = (d: string) => {
    if (rule) return periodLabel(d)
    const ms = fromDateInput(d)
    return ms === null ? d : formatDate(ms)
  }

  const make = async (d: string) => {
    setBusy(true)
    try {
      await calls.make(d)
      setAsked(d)
      list.reload()
    } catch (err) {
      source.store.notify('error', `${camera.name} : ${describeError(err)}`, camera.id)
    } finally {
      setBusy(false)
    }
  }
  // Stop (on its way) or remove (a video, a failure): the same call.
  const [removing, setRemoving] = useState<string | null>(null)
  const [toRemove, setToRemove] = useState<string | null>(null)
  const remove = async (d: string) => {
    setRemoving(d)
    try {
      await calls.remove(d)
      if (asked === d) setAsked(null)
      list.reload()
    } catch (err) {
      source.store.notify('error', `${camera.name} : ${describeError(err)}`, camera.id)
    } finally {
      setRemoving(null)
    }
  }
  const removeReason = (d: string) =>
    demo ? t('common.notAvailableInDemoMode') : readOnly ?? (removing === d ? t('common.inProgress') : null)
  const onItsWay = (d: string) => items.some((i) => i.day === d && (i.state === 'waiting' || i.state === 'making'))
  const makeReason = (d: string) =>
    demo
      ? t('common.notAvailableInDemoMode')
      : rule?.id === ON_DEMAND
        ? t('timelapseCard.makeItAgainWithMake')
        : readOnly ?? (busy ? t('timelapseCard.sending') : onItsWay(d) ? t('timelapseCard.thisDayIsAlreadyBeing') : null)
  const prepareReason = demo ? t('common.notAvailableInDemoMode') : readOnly

  return (
    <Card>
      <CardHeader
        title={rule ? rule.name : t('timelapseCard.dailyTimeLapse')}
        subtitle={rule ? ruleSummary(rule) : t('timelapseCard.oneVideoPerDayKept')}
        actions={
          <Button size="sm" icon={<Film className="size-3.5" />} disabledReason={prepareReason} onClick={onPrepare}>
            {t('timelapseCard.make2')}
          </Button>
        }
      />
      {tabs}
      {list.error ? (
        <ErrorState error={list.error} onRetry={list.reload} />
      ) : !list.data ? (
        <LoadingState />
      ) : items.length === 0 ? (
        <EmptyState title={t('timelapseCard.noTimeLapse')}>
          {rule ? t('timelapseCard.picturesAreTakenEveryNight') : t('timelapseCard.tickDailyTimeLapseIn')}
        </EmptyState>
      ) : (
        <div className="grid gap-4 p-4 lg:grid-cols-[minmax(0,1fr)_260px]">
          {shown ? (
            <video key={shown} src={calls.url(shown)} controls preload="metadata" className="aspect-video w-full rounded-md bg-black" />
          ) : (
            <div className="flex aspect-video w-full items-center justify-center rounded-md bg-black text-sm text-muted">
              {t('timelapseCard.theVideoWillShowHere')}
            </div>
          )}
          <ul className="max-h-[360px] divide-y divide-line overflow-y-auto rounded-md border border-line">
            {items.map((i) => (
              <li key={i.day} className={`flex items-center gap-2 px-3 py-2 text-sm ${i.day === shown ? 'bg-line/40' : ''}`}>
                {ready(i) ? (
                  <>
                    <button type="button" className="min-w-0 flex-1 text-left hover:text-accent" onClick={() => setDay(i.day)}>
                      {label(i.day)}
                      <span className="block text-xs text-muted">
                        {formatBytes(i.bytes)}
                        {i.coverage !== undefined && i.coverage < 100 && (
                          <span className={i.coverage < 90 ? 'text-warn' : ''} title={t('timelapseCard.shareOfTheTimeLapse')}>
                            {' · '}
                            {t('timelapseCard.coverageOfTheHoursRecorded', { coverage: i.coverage })}
                          </span>
                        )}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setDay(i.day)}
                      className="inline-flex size-8 items-center justify-center rounded-md border border-line hover:bg-line/60"
                      title={t('common.play')}
                      aria-label={t('timelapseCard.playTheTimeLapseOf', { day: label(i.day) })}
                    >
                      <Play className="size-3.5" aria-hidden />
                    </button>
                    <a
                      href={calls.url(i.day)}
                      download={`${camera.id}-${rule ? `${rule.id}-` : ''}${i.day}.mp4`}
                      className="inline-flex size-8 items-center justify-center rounded-md border border-line hover:bg-line/60"
                      title={t('timelapseCard.download')}
                      aria-label={t('timelapseCard.downloadTheTimeLapseOf', { day: label(i.day) })}
                    >
                      <Download className="size-3.5" aria-hidden />
                    </a>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon={<Trash2 className="size-3.5" />}
                      aria-label={t('timelapseCard.deleteTheTimeLapseOf', { day: label(i.day) })}
                      disabledReason={removeReason(i.day)}
                      onClick={() => setToRemove(i.day)}
                    />
                  </>
                ) : i.state === 'failed' ? (
                  <>
                    <div className="min-w-0 flex-1">
                      {label(i.day)}
                      <span className="flex items-start gap-1 text-xs text-err">
                        <CircleAlert className="mt-px size-3.5 shrink-0" aria-hidden />
                        <span className="break-words">{i.error ?? t('timelapseCard.failed')}</span>
                      </span>
                    </div>
                    <Button size="sm" variant="ghost" icon={<RotateCcw className="size-3.5" />} aria-label={t('timelapseCard.tryAgain')} disabledReason={makeReason(i.day)} onClick={() => void make(i.day)} />
                    <Button size="sm" variant="ghost" icon={<Trash2 className="size-3.5" />} aria-label={t('timelapseCard.removeFromTheList')} disabledReason={removeReason(i.day)} onClick={() => void remove(i.day)} />
                  </>
                ) : (
                  <div className="min-w-0 flex-1" aria-live="polite">
                    {label(i.day)}
                    <span className="flex items-center gap-1.5 text-xs text-muted">
                      {i.state === 'making' ? (
                        <>
                          <Loader2 className="size-3.5 animate-spin text-accent" aria-hidden />
                          {t('timelapseCard.beingMade')} {i.percent ?? 0} %
                        </>
                      ) : (
                        <>
                          <Clock className="size-3.5" aria-hidden />
                          {t('timelapseCard.waitingOneAtATime')}
                        </>
                      )}
                    </span>
                    {i.state === 'making' && (
                      <span className="mt-1 block h-1 overflow-hidden rounded bg-line">
                        <span className="block h-full bg-accent transition-[width]" style={{ width: `${i.percent ?? 0}%` }} />
                      </span>
                    )}
                  </div>
                )}
                {(i.state === 'waiting' || i.state === 'making') && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<Square className="size-3.5" />}
                    aria-label={t('timelapseCard.stopTheTimeLapseOf', { day: label(i.day) })}
                    disabledReason={removeReason(i.day)}
                    onClick={() => void remove(i.day)}
                  />
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
      <ConfirmDialog
        open={toRemove !== null}
        title={t('timelapseCard.deleteTheTimeLapse')}
        message={toRemove ? t('timelapseCard.theVideoOfToRemoveWill', { toRemove: label(toRemove) }) : null}
        confirmLabel={t('common.delete')}
        danger
        onCancel={() => setToRemove(null)}
        onConfirm={() => {
          const d = toRemove
          setToRemove(null)
          if (d) void remove(d)
        }}
      />
    </Card>
  )
}
