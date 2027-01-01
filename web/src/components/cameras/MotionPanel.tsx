import { Camera as CameraIcon, RefreshCw, ScanSearch } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getAi, getCameraPhoto, getMotion, getPtz, setMotion, snapshotUrl, testAi } from '../../api/endpoints'
import { formatBytes } from '../../lib/format'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { OBJECT_GROUPS, objectLabel } from '../../lib/objects'
import type { AiTestResult, AiView, Camera, DetectedBy, DetectedObject, MotionSettings } from '../../types/api'
import { AdvancedFold } from '../ui/AdvancedFold'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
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
  if (m.camera_only) return <Badge tone="ok">{t('cameraSettings.detectionByTheCamera')}</Badge>
  if (m.error) return <Badge tone="err">{t('motionPanel.detectionError')}</Badge>
  if (!m.running) return <Badge tone="warn">{t('motionPanel.detectionWaitingForTheStream')}</Badge>
  if (m.picture === 'frozen') return <Badge tone="err">{t('motionPanel.pictureFrozen')}</Badge>
  if (m.picture === 'covered') return <Badge tone="err">{t('motionPanel.pictureCoveredOrBlack')}</Badge>
  if (m.picture === 'moved') return <Badge tone="err">{t('motionPanel.pictureMoved')}</Badge>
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

/** Objects the AI settings let cameras choose from (empty when the AI is off). */
function offeredObjects(ai: AiView | null): string[] {
  if (!ai?.active) return []
  return ai.settings.labels.length > 0 ? ai.settings.labels : OBJECT_GROUPS.flatMap((g) => g.labels)
}

function CameraObjects({ offered, value, onChange, disabled, hint }: { offered: string[]; value: string[]; onChange: (v: string[]) => void; disabled: boolean; hint?: string }) {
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
      <p className="mt-1 text-xs text-muted">{hint ?? (value.length === 0 ? t('motionPanel.noneTickedAllTheObjects') : t('motionPanel.onlyTheseObjectsCountFor'))}</p>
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

/** A tick box with its explanation, as every detection setting shows. */
function Check({ checked, onChange, disabled, label, help, className = '' }: { checked: boolean; onChange: (on: boolean) => void; disabled: boolean; label: ReactNode; help?: ReactNode; className?: string }) {
  return (
    <label className={`flex items-start gap-2 text-sm ${className}`}>
      <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span>
        {label}
        {help && <span className="block text-xs text-muted">{help}</span>}
      </span>
    </label>
  )
}

/**
 * The detection settings of a camera being edited: one draft shared by
 * every category of the camera settings (motion, ONVIF, zones, objects…),
 * saved together.
 */
export function useMotionEditor(camera: Camera) {
  const demo = useIsDemo()
  const { source } = useData()
  const available = useCapability('motion_detection') === true
  const viewerReason = useReadOnly()
  const snapshots = useCapability('snapshots') === true
  const aiOn = useCapability('ai') === true
  const viewer = viewerReason !== null
  const aiView = useAsync(() => (aiOn && !demo && !viewer ? getAi() : Promise.resolve(null)), [aiOn, demo, viewer])
  const loaded = useAsync(() => (demo || !available ? Promise.resolve(DEFAULTS) : getMotion(camera.id)), [camera.id, demo, available])
  const [draft, setDraft] = useState<MotionSettings | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [shot, setShot] = useState(() => Date.now())
  // On-demand AI pass over the current picture, to place zones where objects
  // actually land. Null until asked; replaces the editor background and
  // overlays its boxes.
  const [aiShot, setAiShot] = useState<AiTestResult | null>(null)
  const [aiBusy, setAiBusy] = useState(false)
  // A draft belongs to one camera.
  useEffect(() => {
    setDraft(null)
    setError(null)
    setAiShot(null)
  }, [camera.id])

  const saved = loaded.data
  const s = draft ?? saved ?? DEFAULTS
  const dirty = draft !== null && saved !== null && JSON.stringify(draft) !== JSON.stringify(saved)
  const edit = (patch: Partial<MotionSettings>) => {
    setDraft({ ...s, ...patch })
    setError(null)
  }
  const incomplete = s.zones.find((z) => z.points.length < 3)
  const reason = demo ? t('common.notAvailableInDemoMode') : viewerReason ? viewerReason : !available ? t('motionPanel.detectionIsNotAvailableOn') : null
  const saveReason = reason ?? (incomplete ? t('motionPanel.zoneNameHasFewerThan', { name: incomplete.name }) : !dirty ? t('common.noChange') : busy ? t('common.saving') : null)
  // What opens the events: RustNVR's analysis, the camera's detections.
  const by: DetectedBy = s.detected_by ?? 'rustnvr'
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      await setMotion(camera.id, s)
      loaded.reload()
      setDraft(null)
      source.store.notify('info', t('motionPanel.nameDetectionSettingsSaved', { name: camera.name }), camera.id)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  // The editors show the whole picture, whatever its shape (5120×1552 dual
  // lens, 4:3 doorbell): zones are fractions of the full picture.
  const aspect = camera.width && camera.height ? camera.width / camera.height : 16 / 9
  // When the AI was asked, its analysed picture is the background so that the
  // boxes line up exactly; otherwise the refreshed snapshot (or the demo
  // player).
  const background = aiShot ? (
    <img src={aiShot.image} alt={t('motionPanel.analysedPicture')} className="h-full w-full object-fill" />
  ) : demo ? (
    <CameraPlayer camera={camera} active={false} />
  ) : snapshots ? (
    <Snapshot camera={camera} stamp={shot} />
  ) : null
  // Boxes drawn over the editors: everything found, kept or filtered out.
  const detections: (DetectedObject & { kept?: boolean })[] = aiShot?.objects ?? []
  const showAi = async () => {
    setAiBusy(true)
    setError(null)
    try {
      setAiShot(await testAi(camera.id))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setAiBusy(false)
    }
  }
  return {
    loaded,
    s,
    dirty,
    edit,
    save,
    discard: () => {
      setDraft(null)
      setError(null)
    },
    error,
    reason,
    saveReason,
    by,
    /** RustNVR analyses the picture (sensitivity, lines). */
    analysed: by !== 'camera',
    offered: offeredObjects(aiView.data ?? null),
    ai: aiOn && !demo,
    /** A vision language model is set up in Paramètres → IA. */
    vision: Boolean(aiView.data?.settings.vision),
    demo,
    snapshots,
    aspect,
    background,
    /** Boxes the AI found on the current picture, when asked (empty otherwise). */
    detections,
    /** Analyse the current picture with the AI and overlay its boxes. */
    showAi,
    aiBusy,
    /** The AI pass is being shown (background is the analysed picture). */
    aiShown: aiShot !== null,
    refreshPicture: () => {
      setShot(Date.now())
      setAiShot(null)
    },
  }
}

/** The detection settings being edited, as `useMotionEditor` gives them. */
export type MotionEditor = ReturnType<typeof useMotionEditor>

/** « Rafraîchir l'image » (and « Voir l'IA ») above the editors. */
function PictureButton({ m }: { m: MotionEditor }) {
  if (m.demo) return null
  const noSnap = m.snapshots ? null : t('motionPanel.snapshotsUnavailableFFmpegMissing')
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={noSnap} onClick={m.refreshPicture}>
        {m.aiShown ? t('motionPanel.backToTheLivePicture') : t('motionPanel.refreshThePicture')}
      </Button>
      {m.ai && (
        <Button
          size="sm"
          variant="ghost"
          icon={<ScanSearch className="size-3.5" />}
          disabledReason={noSnap ?? (m.aiBusy ? t('motionPanel.analysing') : null)}
          onClick={m.showAi}
        >
          {t('motionPanel.seeTheAI')}
        </Button>
      )}
      {m.aiShown && m.detections.length === 0 && <span className="text-xs text-muted">{t('motionPanel.theAIFoundNothing')}</span>}
    </div>
  )
}

/** Help under each choice of « Déclenché par ». */
function detectedByHelp(by: DetectedBy): string {
  switch (by) {
    case 'rustnvr':
      return t('cameraSettings.detectedByRustnvrHelp')
    case 'camera':
      return t('cameraSettings.detectedByCameraHelp')
    case 'both':
      return t('cameraSettings.detectedByBothHelp')
  }
}

/** Camera settings › Déclenchement: what opens the events, and RustNVR's own detection on the picture. */
export function MotionBasics({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const { s, edit, reason, by } = m
  const off = reason !== null
  const ticked = (s.onvif_detections ?? []).length
  // Without the camera's ONVIF port, its detections cannot be heard.
  const noOnvif = camera.ptz !== true
  return (
    <div className="space-y-4">
      <Check checked={s.enabled} disabled={off} onChange={(enabled) => edit({ enabled })} label={t('cameraSettings.detectOnThisCamera')} help={t('cameraSettings.detectOnThisCameraHelp')} />
      <label className="block max-w-md text-xs text-muted">
        {t('cameraSettings.detectedBy')}
        <select
          className="mt-1 block h-9 w-full rounded border border-line bg-card px-2 text-sm text-fg"
          value={by}
          disabled={off}
          title={reason ?? undefined}
          onChange={(e) => edit({ detected_by: e.target.value as DetectedBy })}
        >
          <option value="rustnvr">{t('cameraSettings.detectedByRustnvr')}</option>
          <option value="camera" disabled={noOnvif && by !== 'camera'}>
            {t('cameraSettings.detectedByCamera')}
          </option>
          <option value="both" disabled={noOnvif && by !== 'both'}>
            {t('cameraSettings.detectedByBoth')}
          </option>
        </select>
        <span className="mt-1 block">{detectedByHelp(by)}</span>
        {noOnvif && <span className="mt-1 block">{t('cameraSettings.detectedByNeedsOnvif')}</span>}
      </label>
      {s.enabled && by !== 'rustnvr' && ticked === 0 && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.noCameraDetectionTicked')}</p>}
      {camera.motion.paused && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('motionPanel.detectionIsPausedOnEvery')}</p>}
      {camera.recording_enabled && camera.record_mode === 'motion' && !s.enabled && (
        <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('motionPanel.thisCameraRecordsOnlyOn')}</p>
      )}
      {!m.analysed ? (
        <>
          <p className="text-xs text-muted">{t('cameraSettings.noAnalysisByRustnvr')}</p>
          <div className="flex flex-wrap items-center gap-2">
            <MotionStatus camera={camera} />
          </div>
        </>
      ) : (
        <RustnvrMotion camera={camera} m={m} />
      )}
    </div>
  )
}

/** RustNVR's own motion detection: sensitivity, state, advanced options. */
function RustnvrMotion({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const { s, edit, reason } = m
  const off = reason !== null
  return (
    <>
      <p className="text-xs text-muted">
        {t('motionPanel.analyses')}
        {camera.has_sub_stream ? t('motionPanel.theSubStream') : t('motionPanel.theMainStream')}
        {t('motionPanel.aFewTimesPerSecond')}
      </p>
      <label className="block max-w-md text-xs text-muted">
        {t('motionPanel.sensitivity')}{s.zones.length > 0 ? t('motionPanel.noZone') : ''} : <span className="tabular text-fg">{s.sensitivity}</span>
        <input type="range" min={1} max={100} className="mt-1 w-full accent-accent" value={s.sensitivity} disabled={off || s.zones.length > 0} onChange={(e) => edit({ sensitivity: Number(e.target.value) })} />
        <span className="mt-1 block">{s.zones.length > 0 ? t('motionPanel.withZonesEachZoneHas') : sensitivityHelp(s.sensitivity)}</span>
      </label>
      <div className="flex flex-wrap items-center gap-2">
        <MotionStatus camera={camera} />
        {camera.motion.error && <span className="text-xs text-err">{camera.motion.error}</span>}
      </div>
      <AdvancedFold count={camera.ptz === true ? 3 : 2}>
        <Check checked={s.ignore_specks === true} disabled={off} onChange={(ignore_specks) => edit({ ignore_specks })} label={t('motionPanel.ignoreSmallSpecksRainSnow')} help={t('motionPanel.onlyChangesInOnePiece')} />
        <Check checked={!s.no_picture_check} disabled={off} onChange={(on) => edit({ no_picture_check: !on })} label={t('motionPanel.reportAFrozenOrCovered')} help={t('motionPanel.whileDetectingTheSamePicture')} />
        {camera.ptz === true && (
          <Check checked={s.motion_while_turning !== true} disabled={off} onChange={(on) => edit({ motion_while_turning: !on })} label={t('motionPanel.ignoreWhileTurning')} help={t('motionPanel.ignoreWhileTurningHelp')} />
        )}
      </AdvancedFold>
    </>
  )
}

/**
 * Zones, lines and masks stay fixed in the picture: said on a camera that
 * really moves (`GET …/ptz` answers; 404 for a fixed camera with ONVIF).
 */
function PtzFixedNote({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const ptz = useAsync(() => (demo || camera.ptz !== true ? Promise.resolve(demo && camera.ptz === true) : getPtz(camera.id).then(() => true)), [camera.id, camera.ptz, demo])
  if (ptz.data !== true) return null
  return <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.ptzFixed')}</p>
}

/** Camera settings › Zones. */
export function MotionZones({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const { s, edit } = m
  return (
    <div className="space-y-2">
      <PtzFixedNote camera={camera} />
      <div className="flex justify-end">
        <PictureButton m={m} />
      </div>
      <ZoneEditor zones={s.zones} onChange={(zones) => edit({ zones })} objects={s.objects && s.objects.length > 0 ? s.objects : m.offered} disabled={m.reason !== null} aspect={m.aspect} background={m.background} detections={m.detections} />
      {s.zones.length > 0 && <p className="text-xs text-muted">{t('motionPanel.withZonesNothingIsDetected')}</p>}
      {!m.analysed && <p className="text-xs text-muted">{t('cameraSettings.zonesCameraOnly')}</p>}
    </div>
  )
}

/** Camera settings › Lignes de passage. */
export function MotionLines({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const asking = (m.s.lines ?? []).some((l) => (l.objects ?? []).length > 0)
  return (
    <div className="space-y-2">
      <PtzFixedNote camera={camera} />
      {!m.analysed && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.linesNeedRustnvr')}</p>}
      {m.s.no_ai === true && asking && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.linesNeedAi')}</p>}
      <div className="flex justify-end">
        <PictureButton m={m} />
      </div>
      <LineEditor lines={m.s.lines ?? []} onChange={(lines) => m.edit({ lines })} objects={m.offered} disabled={m.reason !== null} aspect={m.aspect} background={m.background} detections={m.detections} />
    </div>
  )
}

/** Camera settings › Masques de confidentialité. */
export function MotionMasks({ camera, m }: { camera: Camera; m: MotionEditor }) {
  return (
    <div className="space-y-2">
      <PtzFixedNote camera={camera} />
      <div className="flex justify-end">
        <PictureButton m={m} />
      </div>
      <MaskEditor masks={m.s.masks ?? []} onChange={(masks) => m.edit({ masks })} disabled={m.reason !== null} aspect={m.aspect} background={m.background} detections={m.detections} />
    </div>
  )
}

/** Camera settings › Programmation. */
export function MotionSchedule({ m }: { m: MotionEditor }) {
  return <ScheduleEditor value={m.s.schedule ?? []} onChange={(schedule) => m.edit({ schedule })} disabled={m.reason !== null} what={t('motionPanel.detectionCounts')} />
}

/** Camera settings › Objets: what the AI looks for, and the event picture. */
export function MotionObjects({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const { s, edit, reason } = m
  const off = reason !== null
  return (
    <div className="space-y-4">
      {m.ai ? (
        <>
          <Check checked={s.no_ai !== true} disabled={off} onChange={(on) => edit({ no_ai: !on })} label={t('cameraSettings.recognizeObjects')} help={t('cameraSettings.recognizeObjectsHelp')} />
          <CameraObjects offered={m.offered} value={s.objects ?? []} onChange={(objects) => edit({ objects })} disabled={off || s.no_ai === true} />
          <Check checked={s.objects_required === true} disabled={off} onChange={(objects_required) => edit({ objects_required })} label={t('motionPanel.onlyWhenTheAIRecognizes')} help={t('motionPanel.motionInWhichTheAI')} />
          {s.enabled && s.no_ai === true && s.objects_required === true && m.by === 'rustnvr' && (
            <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.noEventLeft')}</p>
          )}
          {s.objects_required === true && (
            <Check
              className="ml-6"
              checked={s.drop_video_without_objects === true}
              disabled={off || camera.record_mode !== 'motion'}
              onChange={(drop_video_without_objects) => edit({ drop_video_without_objects })}
              label={t('motionPanel.alsoDeleteTheVideoOf')}
              help={camera.record_mode !== 'motion' ? t('motionPanel.onlyForACameraRecording') : t('motionPanel.onceTheMotionIsWritten')}
            />
          )}
          <Check checked={s.keep_counts === true} disabled={off || s.no_ai === true} onChange={(keep_counts) => edit({ keep_counts })} label={t('motionPanel.keepCounts')} help={t('motionPanel.keepCountsHelp')} />
          <Check checked={s.confirm_people === true} disabled={off || s.no_ai === true} onChange={(confirm_people) => edit({ confirm_people })} label={t('motionPanel.confirmPeople')} help={t('motionPanel.confirmPeopleHelp')} />
          <Check checked={s.ignore_parked === true} disabled={off || s.no_ai === true} onChange={(ignore_parked) => edit({ ignore_parked })} label={t('motionPanel.ignoreParked')} help={t('motionPanel.ignoreParkedHelp')} />
          <VisionChoice m={m} />
        </>
      ) : (
        <p className="text-sm text-muted">{t('motionPanel.objectRecognitionOffSettingsArtificial')}</p>
      )}
      <AdvancedFold count={1}>
        <CameraPhotoOption camera={camera} checked={s.camera_photo === true} width={s.camera_photo_width ?? 1920} reason={reason} onChange={(camera_photo) => edit({ camera_photo })} onWidth={(camera_photo_width) => edit({ camera_photo_width })} />
      </AdvancedFold>
    </div>
  )
}

/** The vision language model for this camera: a sentence per event and a
 * second opinion on persons. */
function VisionChoice({ m }: { m: MotionEditor }) {
  const { s, edit, reason } = m
  if (!m.vision && s.vision !== true) {
    return <p className="text-xs text-muted">{t('motionPanel.visionNotSetUp')}</p>
  }
  const off = reason !== null || s.no_ai === true
  return (
    <div className="space-y-2 rounded-md border border-line p-3">
      <Check checked={s.vision === true} disabled={off} onChange={(vision) => edit({ vision })} label={t('motionPanel.vision')} help={t('motionPanel.visionHelp')} />
      {s.vision === true && (
        <div className="ml-6 space-y-2">
          <CameraObjects
            offered={m.offered}
            value={s.vision_objects ?? []}
            onChange={(vision_objects) => edit({ vision_objects })}
            disabled={off}
            hint={(s.vision_objects ?? []).length === 0 ? t('motionPanel.visionAnyObject') : t('motionPanel.visionTheseObjects')}
          />
          <Check checked={s.vision_check === true} disabled={off} onChange={(vision_check) => edit({ vision_check })} label={t('motionPanel.visionCheck')} help={t('motionPanel.visionCheckHelp')} />
        </div>
      )}
    </div>
  )
}

/** Camera settings › Notifications et time-lapse. */
export function MotionAlerts({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const { s, edit, reason } = m
  const off = reason !== null
  return (
    <div className="space-y-3">
      <Check checked={!s.mute_notifications} disabled={off} onChange={(on) => edit({ mute_notifications: !on })} label={t('motionPanel.sendTheNotificationsOfThis')} help={t('motionPanel.untickedNoMoreNotificationsOf')} />
      <Check checked={s.timelapse === true} disabled={off} onChange={(timelapse) => edit({ timelapse })} label={t('motionPanel.dailyTimeLapse')} help={t('motionPanel.everyNightAVideoOf')} />
      <TimelapseRulesEditor value={s.timelapses ?? []} reason={reason} motionOnly={camera.record_mode === 'motion'} onChange={(timelapses) => edit({ timelapses })} />
    </div>
  )
}
