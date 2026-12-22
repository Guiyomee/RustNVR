import { Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { describeError } from '../../api/client'
import { deleteEvents, getMotion, previewEventsDeletion } from '../../api/endpoints'
import { OBJECT_KINDS } from '../../data/liveSource'
import { useAsync } from '../../hooks/useAsync'
import { t } from '../../lib/i18n'
import type { EventSelection, EventsDeleted } from '../../types/api'
import { Button } from '../ui/Button'
import { Modal } from '../ui/Modal'
import { EVENT_KIND_LABEL } from './EventCard'

const HOUR = 3_600_000
const DAY = 24 * HOUR

/** Periods of the dialog: the last hours, or everything older than some days. */
export const DELETE_PERIODS = [
  { value: 'h1', label: t('deleteEventsDialog.lastHour'), recent: HOUR },
  { value: 'h6', label: t('deleteEventsDialog.last6Hours'), recent: 6 * HOUR },
  { value: 'h24', label: t('deleteEventsDialog.last24Hours'), recent: DAY },
  { value: 'd7', label: t('deleteEventsDialog.last7Days'), recent: 7 * DAY },
  { value: 'd30', label: t('deleteEventsDialog.last30Days'), recent: 30 * DAY },
  { value: 'older7', label: t('deleteEventsDialog.olderThan7Days'), older: 7 * DAY },
  { value: 'older30', label: t('deleteEventsDialog.olderThan30Days'), older: 30 * DAY },
  { value: 'all', label: t('deleteEventsDialog.all') },
] as const
export type DeletePeriod = (typeof DELETE_PERIODS)[number]['value']

type ObjectKind = 'person' | 'vehicle' | 'animal'
const OBJECT_CHOICES: ObjectKind[] = ['person', 'vehicle', 'animal']

/** Type of the dialog: `noise` is motion where the AI recognized nothing. */
type DeleteKind = '' | 'noise' | 'motion' | 'manual' | 'camera'

/** Filters the dialog opens with (those of the Events page). */
export interface DeleteEventsInitial {
  camera: string
  period: DeletePeriod
  objects: ObjectKind[]
  zone: string
}

interface Props {
  open: boolean
  initial: DeleteEventsInitial
  cameras: { id: string; name: string }[]
  ai: boolean
  onClose: () => void
  /** After a deletion, with what was done. */
  onDeleted: (r: EventsDeleted) => void
}

/** Deleting many events at once: filters, live count, then a second click. */
export function DeleteEventsDialog({ open, initial, cameras, ai, onClose, onDeleted }: Props) {
  const [camera, setCamera] = useState(initial.camera)
  const [period, setPeriod] = useState<DeletePeriod>(initial.period)
  // With the AI and no object asked for, motion without anything recognized
  // first: what is cleared most, and never a person by mistake.
  const firstKind = (): DeleteKind => (ai && initial.objects.length === 0 ? 'noise' : '')
  const [kind, setKind] = useState<DeleteKind>(firstKind)
  const [objects, setObjects] = useState<ObjectKind[]>(initial.objects)
  const [zone, setZone] = useState(initial.zone)
  const [armed, setArmed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // Back to the page's filters each time it opens.
  useEffect(() => {
    if (!open) return
    setCamera(initial.camera)
    setPeriod(initial.period)
    setKind(firstKind())
    setObjects(initial.objects)
    setZone(initial.zone)
    setError(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])
  const motion = useAsync(() => (open && camera ? getMotion(camera).catch(() => null) : Promise.resolve(null)), [open, camera])
  const zoneNames = motion.data?.zones.map((z) => z.name) ?? []

  // The period is taken when the dialog asks, so that « now » stays now.
  const selection = useMemo((): Omit<EventSelection, 'from_ms' | 'to_ms'> & { period: DeletePeriod } => {
    const noise = kind === 'noise'
    const labels = noise ? [] : objects.flatMap((k) => OBJECT_KINDS[k] ?? [])
    return {
      camera: camera || null,
      period,
      kind: noise ? 'motion' : kind || null,
      objects: labels.length ? labels : null,
      zones: zone ? [zone] : null,
      keep_recognized: noise,
    }
  }, [camera, period, kind, objects, zone])
  const body = (): EventSelection => {
    const { period: p, ...rest } = selection
    const chosen = DELETE_PERIODS.find((x) => x.value === p)
    const now = Date.now()
    let from_ms: number | null = null
    let to_ms: number | null = null
    if (chosen && 'recent' in chosen) from_ms = now - chosen.recent
    if (chosen && 'older' in chosen) to_ms = now - chosen.older
    return { ...rest, from_ms, to_ms }
  }

  // Live count, a moment after the last change.
  const [count, setCount] = useState<EventsDeleted | null>(null)
  useEffect(() => {
    setArmed(false)
    if (!open) return
    setCount(null)
    let gone = false
    const id = setTimeout(() => {
      previewEventsDeletion(body())
        .then((r) => !gone && (setCount(r), setError(null)))
        .catch((e) => !gone && setError(describeError(e)))
    }, 300)
    return () => {
      gone = true
      clearTimeout(id)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, selection])

  const remove = async () => {
    if (!armed) {
      setArmed(true)
      return
    }
    setBusy(true)
    setError(null)
    try {
      const r = await deleteEvents(body())
      onDeleted(r)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
      setArmed(false)
    }
  }

  const n = count?.matched ?? 0
  const field = 'h-8 rounded-md border border-line bg-bg-2 px-2 text-sm'
  return (
    <Modal
      open={open}
      title={t('deleteEventsDialog.deleteEvents')}
      onClose={() => !busy && onClose()}
      guarded={busy}
      footer={
        <>
          <Button onClick={onClose} disabledReason={busy ? t('deleteEventsDialog.deleting') : null}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="danger"
            icon={<Trash2 className="size-3.5" />}
            onClick={() => void remove()}
            disabledReason={
              busy
                ? t('deleteEventsDialog.deleting')
                : !count
                  ? t('deleteEventsDialog.counting')
                  : n === 0
                    ? t('deleteEventsDialog.noFinishedEventForThese')
                    : null
            }
          >
            {busy
              ? t('common.deleting')
              : armed
                ? t('deleteEventsDialog.yesDeleteNEventS', { n })
                : t('deleteEventsDialog.deleteCount', { count: count ? n : '…' })}
          </Button>
        </>
      }
    >
      <div className="grid gap-3 text-sm">
        <label className="flex items-center justify-between gap-3">
          <span className="text-muted">{t('common.camera')}</span>
          <select className={field} value={camera} onChange={(e) => (setCamera(e.target.value), setZone(''))}>
            <option value="">{t('common.all')}</option>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center justify-between gap-3">
          <span className="text-muted">{t('common.period')}</span>
          <select className={field} value={period} onChange={(e) => setPeriod(e.target.value as DeletePeriod)}>
            {DELETE_PERIODS.map((p) => (
              <option key={p.value} value={p.value}>
                {p.label}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center justify-between gap-3">
          <span className="text-muted">{t('common.type')}</span>
          <select className={field} value={kind} onChange={(e) => setKind(e.target.value as DeleteKind)}>
            <option value="">{t('deleteEventsDialog.all')}</option>
            {ai && <option value="noise">{t('deleteEventsDialog.motionWithoutAIDetection')}</option>}
            <option value="motion">{ai ? t('deleteEventsDialog.motionWithOrWithoutAI') : EVENT_KIND_LABEL.motion}</option>
            <option value="manual">{EVENT_KIND_LABEL.manual}</option>
            <option value="camera">{EVENT_KIND_LABEL.camera}</option>
          </select>
        </label>
        {zoneNames.length > 0 && (
          <label className="flex items-center justify-between gap-3">
            <span className="text-muted">{t('deleteEventsDialog.zone')}</span>
            <select className={field} value={zone} onChange={(e) => setZone(e.target.value)}>
              <option value="">{t('common.all')}</option>
              {zoneNames.map((z) => (
                <option key={z} value={z}>
                  {z}
                </option>
              ))}
            </select>
          </label>
        )}
        {ai && kind !== 'noise' && (
          <fieldset className="flex flex-wrap items-center justify-between gap-3">
            <legend className="sr-only">{t('common.recognizedObjects')}</legend>
            <span className="text-muted">{t('deleteEventsDialog.onlyWith')}</span>
            <span className="flex flex-wrap gap-3">
              {OBJECT_CHOICES.map((k) => (
                <label key={k} className="flex items-center gap-1.5">
                  <input
                    type="checkbox"
                    className="size-4 accent-accent"
                    checked={objects.includes(k)}
                    onChange={(e) => setObjects((o) => (e.target.checked ? [...o, k] : o.filter((x) => x !== k)))}
                  />
                  {EVENT_KIND_LABEL[k]}
                </label>
              ))}
            </span>
          </fieldset>
        )}
        {kind === 'noise' && (
          <p className="text-xs text-muted">
            {t('deleteEventsDialog.theNoiseShadowsRainLeaves')}
          </p>
        )}

        <div className="rounded-md border border-line bg-bg-2 px-3 py-2">
          {count ? (
            <>
              <p className="font-medium">
                {n === 0
                  ? t('deleteEventsDialog.noEventToDelete')
                  : t('deleteEventsDialog.nEventSWillBe', { n })}
              </p>
              {count.ongoing > 0 && (
                <p className="text-xs text-muted">{t('deleteEventsDialog.ongoingStillGoingOnWill', { ongoing: count.ongoing })}</p>
              )}
            </>
          ) : (
            <p className="text-muted">{t('deleteEventsDialog.counting2')}</p>
          )}
          <p className="mt-1 text-xs text-muted">{t('deleteEventsDialog.theVideosStayVideosPage')}</p>
        </div>
        {armed && <p className="text-xs text-err">{t('deleteEventsDialog.clickAgainToConfirmThe')}</p>}
        {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-err">{error}</p>}
      </div>
    </Modal>
  )
}
