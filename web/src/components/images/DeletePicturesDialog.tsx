import { Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { describeError } from '../../api/client'
import { deleteCaptures, previewCapturesDeletion } from '../../api/endpoints'
import { OBJECT_KINDS } from '../../data/liveSource'
import { formatBytes } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { CaptureSelection, CapturesSelected } from '../../types/api'
import { DELETE_PERIODS, type DeletePeriod } from '../events/DeleteEventsDialog'
import { EVENT_KIND_LABEL } from '../events/EventCard'
import { Button } from '../ui/Button'
import { Modal } from '../ui/Modal'

type ObjectKind = 'person' | 'vehicle' | 'animal'
const OBJECT_CHOICES: ObjectKind[] = ['person', 'vehicle', 'animal']

/** `noise`: nothing counted for the camera; `found`: something did. */
type PictureKind = 'noise' | 'found' | ''

interface Props {
  open: boolean
  /** Camera chosen on the page, if any. */
  camera: string | null
  cameras: { id: string; name: string }[]
  onClose: () => void
  /** After a deletion, with what was done. */
  onDeleted: (r: CapturesSelected) => void
}

/** Deleting many kept pictures at once: filters, live count, then a second click. */
export function DeletePicturesDialog({ open, camera: pageCamera, cameras, onClose, onDeleted }: Props) {
  const [camera, setCamera] = useState(pageCamera ?? '')
  const [period, setPeriod] = useState<DeletePeriod>('all')
  // The noise first: never a person by mistake.
  const [kind, setKind] = useState<PictureKind>('noise')
  const [objects, setObjects] = useState<ObjectKind[]>([])
  const [armed, setArmed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    if (!open) return
    setCamera(pageCamera ?? '')
    setPeriod('all')
    setKind('noise')
    setObjects([])
    setError(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  const selection = useMemo(() => {
    const labels = kind === 'noise' ? [] : objects.flatMap((k) => OBJECT_KINDS[k] ?? [])
    return {
      camera: camera || null,
      period,
      kept: kind === 'noise' ? ('none' as const) : kind === 'found' ? ('some' as const) : null,
      objects: labels.length ? labels : null,
    }
  }, [camera, period, kind, objects])
  // The period is taken when asked, so that « now » stays now.
  const body = (): CaptureSelection => {
    const { period: p, ...rest } = selection
    const chosen = DELETE_PERIODS.find((x) => x.value === p)
    const now = Date.now()
    let from_ms: number | null = null
    let to_ms: number | null = null
    if (chosen && 'recent' in chosen) from_ms = now - chosen.recent
    if (chosen && 'older' in chosen) to_ms = now - chosen.older
    return { ...rest, from_ms, to_ms }
  }

  const [count, setCount] = useState<CapturesSelected | null>(null)
  useEffect(() => {
    setArmed(false)
    if (!open) return
    setCount(null)
    let gone = false
    const id = setTimeout(() => {
      previewCapturesDeletion(body())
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
      onDeleted(await deleteCaptures(body()))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
      setArmed(false)
    }
  }

  const n = count?.count ?? 0
  const field = 'h-8 rounded-md border border-line bg-bg-2 px-2 text-sm'
  return (
    <Modal
      open={open}
      title={t('deletePicturesDialog.deletePictures')}
      onClose={() => !busy && onClose()}
      guarded={busy}
      footer={
        <>
          <Button onClick={onClose} disabledReason={busy ? t('deletePicturesDialog.deleting') : null}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="danger"
            icon={<Trash2 className="size-3.5" />}
            onClick={() => void remove()}
            disabledReason={
              busy
                ? t('deletePicturesDialog.deleting')
                : !count
                  ? t('deletePicturesDialog.counting')
                  : n === 0
                    ? t('deletePicturesDialog.noPictureForTheseFilters')
                    : null
            }
          >
            {busy
              ? t('common.deleting')
              : armed
                ? t('deletePicturesDialog.yesDeleteNPictureS', { n })
                : t('deletePicturesDialog.deleteCount', { count: count ? n : '…' })}
          </Button>
        </>
      }
    >
      <div className="grid gap-3 text-sm">
        <label className="flex items-center justify-between gap-3">
          <span className="text-muted">{t('common.camera')}</span>
          <select className={field} value={camera} onChange={(e) => setCamera(e.target.value)}>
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
          <select className={field} value={kind} onChange={(e) => setKind(e.target.value as PictureKind)}>
            <option value="noise">{t('deletePicturesDialog.withoutAIDetection')}</option>
            <option value="found">{t('deletePicturesDialog.withARecognizedObject')}</option>
            <option value="">{t('common.all')}</option>
          </select>
        </label>
        {kind !== 'noise' && (
          <fieldset className="flex flex-wrap items-center justify-between gap-3">
            <legend className="sr-only">{t('common.recognizedObjects')}</legend>
            <span className="text-muted">{t('deletePicturesDialog.onlyWith')}</span>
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
            {t('deletePicturesDialog.thePicturesWhereTheAI')}
          </p>
        )}

        <div className="rounded-md border border-line bg-bg-2 px-3 py-2">
          {count ? (
            <p className="font-medium">
              {n === 0
                ? t('deletePicturesDialog.noPictureToDelete')
                : t('deletePicturesDialog.nPictureSWillBe', { n, bytes: formatBytes(count.bytes) })}
            </p>
          ) : (
            <p className="text-muted">{t('deletePicturesDialog.counting2')}</p>
          )}
          <p className="mt-1 text-xs text-muted">{t('deletePicturesDialog.theEventsAndTheVideos')}</p>
        </div>
        {armed && <p className="text-xs text-err">{t('deletePicturesDialog.clickAgainToConfirmThe')}</p>}
        {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-err">{error}</p>}
      </div>
    </Modal>
  )
}
