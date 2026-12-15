import { Camera as CameraIcon, RefreshCw, Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getAi, getCameraPhoto, getMotion, setMotion, snapshotUrl } from '../../api/endpoints'
import { formatBytes } from '../../lib/format'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { OBJECT_GROUPS, objectLabel } from '../../lib/objects'
import type { AiView, Camera, MotionSettings } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { CameraPlayer } from './CameraPlayer'
import { LineEditor } from './LineEditor'
import { MaskEditor } from './MaskEditor'
import { TimelapseRulesEditor } from './TimelapseRulesEditor'
import { ZoneEditor } from './ZoneEditor'
import { ScheduleEditor } from '../ui/ScheduleEditor'
import { t } from '../../lib/i18n'

const DEFAULTS: MotionSettings = { enabled: false, sensitivity: 50, zones: [] }

function sensitivityHelp(s: number): string {
  if (s >= 80) return t('motionPanel.verySensitiveTheSlightestChange')
  if (s >= 40) return t('motionPanel.balancedAPersonOrA')
  return t('motionPanel.notVerySensitiveOnlyLarge')
}

/** Live state of the detection of a camera. */
export function MotionStatus({ camera }: { camera: Camera }) {
  const m = camera.motion
  if (!m.enabled) return <Badge>{t('motionPanel.detectionOff')}</Badge>
  if (m.off_schedule) return <Badge>{t('motionPanel.outsideItsSchedule')}</Badge>
  if (m.error) return <Badge tone="err">{t('motionPanel.detectionError')}</Badge>
  if (!m.running) return <Badge tone="warn">{t('motionPanel.detectionWaitingForTheStream')}</Badge>
  if (m.picture === 'frozen') return <Badge tone="err">{t('motionPanel.pictureFrozen')}</Badge>
  if (m.picture === 'covered') return <Badge tone="err">{t('motionPanel.pictureCoveredOrBlack')}</Badge>
  return m.active ? <Badge tone="warn">{t('motionPanel.motionNow')}</Badge> : <Badge tone="ok">{t('motionPanel.detectionOn')}</Badge>
}

/** Snapshot of the camera, refreshed on demand (the zone editor background). */
function Snapshot({ camera, stamp }: { camera: Camera; stamp: number }) {
  const [failed, setFailed] = useState<number | null>(null)
  if (failed === stamp || camera.status !== 'online') {
    return (
      <div className="flex h-full w-full items-center justify-center bg-[linear-gradient(var(--color-line)_1px,transparent_1px),linear-gradient(90deg,var(--color-line)_1px,transparent_1px)] bg-[size:10%_10%] text-xs text-muted">
        {camera.status === 'online' ? t('motionPanel.snapshotUnavailable') : t('motionPanel.cameraOffline')}
      </div>
    )
  }
  return <img src={snapshotUrl(camera.id, stamp)} alt={t('motionPanel.currentPictureOfName', { name: camera.name })} className="h-full w-full object-fill" onError={() => setFailed(stamp)} />
}


/** Objects recognized for this camera, among those of the AI settings. */
/** Objects the AI settings let cameras choose from (empty when the AI is off). */
function offeredObjects(ai: AiView | null): string[] {
  if (!ai?.active) return []
  return ai.settings.labels.length > 0 ? ai.settings.labels : OBJECT_GROUPS.flatMap((g) => g.labels)
}

function CameraObjects({ offered, value, onChange, disabled }: { offered: string[]; value: string[]; onChange: (v: string[]) => void; disabled: boolean }) {
  if (offered.length === 0) {
    return <p className="text-xs text-muted">{t('motionPanel.objectRecognitionOffSettingsArtificial')}</p>
  }
  const toggle = (label: string) => onChange(value.includes(label) ? value.filter((l) => l !== label) : [...value, label])
  return (
    <div>
      <div className="flex flex-wrap gap-1.5">
        {offered.map((label) => (
          <label key={label} className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${value.includes(label) ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted'} ${disabled ? 'pointer-events-none opacity-60' : ''}`}>
            <input type="checkbox" className="size-3.5 accent-accent" checked={value.includes(label)} disabled={disabled} onChange={() => toggle(label)} />
            {objectLabel(label)}
          </label>
        ))}
      </div>
      <p className="mt-1 text-xs text-muted">{value.length === 0 ? t('motionPanel.noneTickedAllTheObjects') : t('motionPanel.onlyTheseObjectsCountFor')}</p>
    </div>
  )
}

/** « Photo pleine résolution de la caméra » and its « Essayer » button. */
function CameraPhotoOption({ camera, checked, width, reason, onChange, onWidth }: { camera: Camera; checked: boolean; width: number; reason: string | null; onChange: (on: boolean) => void; onWidth: (width: number) => void }) {
  const [trying, setTrying] = useState(false)
  const [tried, setTried] = useState<{ url: string; bytes: number; ms: number; size: string } | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  useEffect(() => () => { if (tried) URL.revokeObjectURL(tried.url) }, [tried])
  const noOnvif = camera.ptz !== true
    ? t('motionPanel.setTheCamerasONVIFPort')
    : null
  const tryIt = async () => {
    setTrying(true)
    setFailed(null)
    const started = performance.now()
    try {
      const blob = await getCameraPhoto(camera.id, width)
      setTried({ url: URL.createObjectURL(blob), bytes: blob.size, ms: Math.round(performance.now() - started), size: '' })
    } catch (e) {
      setTried(null)
      setFailed(describeError(e))
    } finally {
      setTrying(false)
    }
  }
  return (
    <div className="space-y-2">
      <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={checked} disabled={reason !== null || (noOnvif !== null && !checked)} onChange={(e) => onChange(e.target.checked)} />
        <span>
          {t('motionPanel.fullResolutionPhotoFromThe')}
          <span className="block text-xs text-muted">
            {t('motionPanel.eventPicturesThumbnailAINotifications')}
            {noOnvif && <span className="block">{noOnvif}</span>}
          </span>
        </span>
      </label>
      <div className="ml-6 flex flex-wrap items-center gap-2">
        <label className="flex items-center gap-1.5 text-xs text-muted">
          {t('motionPanel.size')}
          <select
            className="h-8 rounded border border-line bg-card px-2 text-xs text-fg"
            value={width}
            disabled={reason !== null}
            title={reason ?? t('motionPanel.largerMoreDetailUsefulFor')}
            onChange={(e) => onWidth(Number(e.target.value))}
          >
            <option value={1280}>{t('motionPanel.t1280PxLight')}</option>
            <option value={1920}>{t('motionPanel.t1920PxAdvised')}</option>
            <option value={0}>{t('motionPanel.theCamerasOwnSize')}</option>
          </select>
        </label>
        <Button size="sm" icon={<CameraIcon className="size-4" />} disabledReason={reason ?? noOnvif ?? (trying ? t('motionPanel.asking') : null)} onClick={() => void tryIt()}>
          {t('motionPanel.try')}
        </Button>
        {tried && <span className="text-xs text-muted">{[tried.size, formatBytes(tried.bytes), `${tried.ms} ms`].filter(Boolean).join(' · ')}</span>}
        {failed && <span className="text-xs text-err">{failed}</span>}
      </div>
      {tried && (
        <img
          src={tried.url}
          alt={t('motionPanel.photoOfName', { name: camera.name })}
          className="ml-6 max-h-64 rounded border border-line"
          onLoad={(e) => {
            const img = e.currentTarget
            const size = `${img.naturalWidth}×${img.naturalHeight}`
            setTried((old) => (old && old.size !== size ? { ...old, size } : old))
          }}
        />
      )}
    </div>
  )
}

/** Camera page, Détection tab: enable detection, sensitivity, zones. */
export function MotionPanel({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const { source } = useData()
  const available = useCapability('motion_detection') === true
  const viewerReason = useReadOnly()
  const snapshots = useCapability('snapshots') === true
  const ai = useCapability('ai') === true
  const aiView = useAsync(() => (ai && !demo ? getAi() : Promise.resolve(null)), [ai, demo])
  const offered = offeredObjects(aiView.data ?? null)
  // The editors show the whole picture, whatever its shape (5120×1552 dual
  // lens, 4:3 doorbell): zones are fractions of the full picture.
  const aspect = camera.width && camera.height ? camera.width / camera.height : 16 / 9
  const loaded = useAsync(() => (demo || !available ? Promise.resolve(DEFAULTS) : getMotion(camera.id)), [camera.id, demo, available])
  const [draft, setDraft] = useState<MotionSettings | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [shot, setShot] = useState(() => Date.now())

  if (loaded.error) return <ErrorState error={loaded.error} onRetry={loaded.reload} compact />
  if (!loaded.data) return <LoadingState compact />
  const saved = loaded.data
  const s = draft ?? saved
  const dirty = draft !== null && JSON.stringify(draft) !== JSON.stringify(saved)
  const edit = (patch: Partial<MotionSettings>) => {
    setDraft({ ...s, ...patch })
    setError(null)
  }
  const incomplete = s.zones.find((z) => z.points.length < 3)
  const reason = demo
    ? t('common.notAvailableInDemoMode')
    : viewerReason
      ? viewerReason
    : !available
      ? t('motionPanel.detectionIsNotAvailableOn')
      : null

  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const result = await setMotion(camera.id, s)
      loaded.reload()
      setDraft(null)
      source.store.notify('info', t('motionPanel.nameDetectionSettingsSaved', { name: camera.name }), camera.id)
      return result
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-2">
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.enabled} disabled={reason !== null} onChange={(e) => edit({ enabled: e.target.checked })} />
            <span>
              {t('motionPanel.detectMotionOnThisCamera')}
              <span className="block text-xs text-muted">
                {t('motionPanel.analyses')}{camera.has_sub_stream ? t('motionPanel.theSubStream') : t('motionPanel.theMainStream')}{t('motionPanel.aFewTimesPerSecond')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={!s.mute_notifications} disabled={reason !== null} onChange={(e) => edit({ mute_notifications: !e.target.checked })} />
            <span>
              {t('motionPanel.sendTheNotificationsOfThis')}
              <span className="block text-xs text-muted">
                {t('motionPanel.untickedNoMoreNotificationsOf')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.timelapse === true} disabled={reason !== null} onChange={(e) => edit({ timelapse: e.target.checked })} />
            <span>
              {t('motionPanel.dailyTimeLapse')}
              <span className="block text-xs text-muted">
                {t('motionPanel.everyNightAVideoOf')}
              </span>
            </span>
          </label>
          <TimelapseRulesEditor value={s.timelapses ?? []} reason={reason} motionOnly={camera.record_mode === 'motion'} onChange={(v) => edit({ timelapses: v })} />
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={!s.no_picture_check} disabled={reason !== null} onChange={(e) => edit({ no_picture_check: !e.target.checked })} />
            <span>
              {t('motionPanel.reportAFrozenOrCovered')}
              <span className="block text-xs text-muted">
                {t('motionPanel.whileDetectingTheSamePicture')}
              </span>
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.ignore_specks === true} disabled={reason !== null} onChange={(e) => edit({ ignore_specks: e.target.checked })} />
            <span>
              {t('motionPanel.ignoreSmallSpecksRainSnow')}
              <span className="block text-xs text-muted">
                {t('motionPanel.onlyChangesInOnePiece')}
              </span>
            </span>
          </label>
          {ai && !demo && (
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={s.objects_required === true} disabled={reason !== null} onChange={(e) => edit({ objects_required: e.target.checked })} />
              <span>
                {t('motionPanel.onlyWhenTheAIRecognizes')}
                <span className="block text-xs text-muted">
                  {t('motionPanel.motionInWhichTheAI')}
                </span>
              </span>
            </label>
          )}
          {ai && !demo && s.objects_required === true && (
            <label className="ml-6 flex items-start gap-2 text-sm">
              <input
                type="checkbox"
                className="mt-0.5 size-4 accent-accent"
                checked={s.drop_video_without_objects === true}
                disabled={reason !== null || camera.record_mode !== 'motion'}
                onChange={(e) => edit({ drop_video_without_objects: e.target.checked })}
              />
              <span>
                {t('motionPanel.alsoDeleteTheVideoOf')}
                <span className="block text-xs text-muted">
                  {camera.record_mode !== 'motion'
                    ? t('motionPanel.onlyForACameraRecording')
                    : t('motionPanel.onceTheMotionIsWritten')}
                </span>
              </span>
            </label>
          )}
          <CameraPhotoOption camera={camera} checked={s.camera_photo === true} width={s.camera_photo_width ?? 1920} reason={reason} onChange={(camera_photo) => edit({ camera_photo })} onWidth={(camera_photo_width) => edit({ camera_photo_width })} />
          <div className="flex flex-wrap items-center gap-2">
            <MotionStatus camera={camera} />
            {camera.motion.error && <span className="text-xs text-err">{camera.motion.error}</span>}
          </div>
        </div>
        <Button
          variant="primary"
          icon={<Save className="size-4" />}
          disabledReason={reason ?? (incomplete ? t('motionPanel.zoneNameHasFewerThan', { name: incomplete.name }) : !dirty ? t('common.noChange') : busy ? t('common.saving') : null)}
          onClick={() => void save()}
        >
          {t('common.save')}
        </Button>
      </div>
      {camera.motion.paused && (
        <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">
          {t('motionPanel.detectionIsPausedOnEvery')}
        </p>
      )}
      {camera.recording_enabled && camera.record_mode === 'motion' && !s.enabled && (
        <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">
          {t('motionPanel.thisCameraRecordsOnlyOn')}
        </p>
      )}
      {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}

      <label className="block max-w-md text-xs text-muted">
        {t('motionPanel.sensitivity')}{s.zones.length > 0 ? t('motionPanel.noZone') : ''} : <span className="tabular text-fg">{s.sensitivity}</span>
        <input type="range" min={1} max={100} className="mt-1 w-full accent-accent" value={s.sensitivity} disabled={reason !== null || s.zones.length > 0} onChange={(e) => edit({ sensitivity: Number(e.target.value) })} />
        <span className="mt-1 block">{s.zones.length > 0 ? t('motionPanel.withZonesEachZoneHas') : sensitivityHelp(s.sensitivity)}</span>
      </label>

      {ai && !demo && (
        <div>
          <h3 className="mb-2 text-sm font-medium">{t('motionPanel.objectsToRecognizeAI')}</h3>
          <CameraObjects offered={offered} value={s.objects ?? []} onChange={(objects) => edit({ objects })} disabled={reason !== null} />
        </div>
      )}

      <div>
        <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-medium">{t('motionPanel.detectionZones')}</h3>
          {!demo && (
            <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={snapshots ? null : t('motionPanel.snapshotsUnavailableFFmpegMissing')} onClick={() => setShot(Date.now())}>
              {t('motionPanel.refreshThePicture')}
            </Button>
          )}
        </div>
        <ZoneEditor
          zones={s.zones}
          onChange={(zones) => edit({ zones })}
          objects={s.objects && s.objects.length > 0 ? s.objects : offered}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
        {s.zones.length > 0 && (
          <p className="mt-2 text-xs text-muted">
            {t('motionPanel.withZonesNothingIsDetected')}
          </p>
        )}
      </div>

      <div>
        <h3 className="mb-1 text-sm font-medium">{t('motionPanel.schedule')}</h3>
        <p className="mb-2 text-xs text-muted">
          {t(
            'motionPanel.daysAndHoursWhenMotion',
          )}
        </p>
        <ScheduleEditor value={s.schedule ?? []} onChange={(schedule) => edit({ schedule })} disabled={reason !== null} what={t('motionPanel.detectionCounts')} />
      </div>

      <div>
        <h3 className="mb-2 text-sm font-medium">{t('motionPanel.crossingLines')}</h3>
        <LineEditor
          lines={s.lines ?? []}
          onChange={(lines) => edit({ lines })}
          objects={offered}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
      </div>

      <div>
        <h3 className="mb-2 text-sm font-medium">{t('motionPanel.privacyMasks')}</h3>
        <MaskEditor
          masks={s.masks ?? []}
          onChange={(masks) => edit({ masks })}
          disabled={reason !== null}
          aspect={aspect}
          background={demo ? <CameraPlayer camera={camera} active={false} /> : snapshots ? <Snapshot camera={camera} stamp={shot} /> : null}
        />
      </div>
    </div>
  )
}
