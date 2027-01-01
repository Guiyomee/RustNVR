import { ChevronRight, CircleStop, CopyPlus, Mic, MicOff, Pencil, PlugZap, Plus, Radar, Radio, Trash, Video } from 'lucide-react'
import { useState } from 'react'
import { CameraForm, type CameraPreset } from '../components/cameras/CameraForm'
import { DiscoveryDialog } from '../components/cameras/DiscoveryDialog'
import { RecordingBadge } from '../components/cameras/RecordingBadge'
import { Button, IconButton } from '../components/ui/Button'
import { Badge, Card, PageHeader } from '../components/ui/Card'
import { ConfirmDialog, Modal } from '../components/ui/Modal'
import { EmptyState, ErrorState, LoadingState, reloadPage } from '../components/ui/States'
import { CameraStatusBadge } from '../components/ui/StatusIndicator'
import { Switch } from '../components/ui/Switch'
import { useReadOnly } from '../auth/AuthGate'
import { describeError } from '../api/client'
import { deleteCamera, probeCamera, setAudio } from '../api/endpoints'
import { PauseButton } from '../components/cameras/PauseButton'
import { CameraPreview } from '../components/cameras/PhoneCameras'
import { useCapability, useData, useIsDemo, useLive } from '../data/DataContext'
import { destinationsLabel, formatBitrate, formatDuration, formatNumber, formatResolution } from '../lib/format'
import { Link, navigate } from '../lib/router'
import { recordingToggleBlocker, setRecording } from '../lib/recording'
import type { Camera, ProbeResult } from '../types/api'
import { t } from '../lib/i18n'


/** Page of a camera (its settings, detection, time-lapses, recordings). */
const cameraHref = (c: Camera) => `/cameras/${encodeURIComponent(c.id)}`

/** Name of a camera, shown as a link to its page. */
function CameraLink({ camera }: { camera: Camera }) {
  return (
    <Link to={cameraHref(camera)} className="inline-flex items-center gap-0.5 font-medium text-accent hover:underline">
      {camera.name}
      <ChevronRight className="size-3.5 shrink-0" aria-hidden />
    </Link>
  )
}
/** A small live preview of the camera (sub stream, else a still picture); opens its page. */
function Preview({ camera, className = '' }: { camera: Camera; className?: string }) {
  return (
    <Link to={cameraHref(camera)} aria-label={t('cameraCard.openName', { name: camera.name })} className={`relative block aspect-video overflow-hidden rounded-md bg-black ${camera.motion.active ? 'ring-2 ring-motion' : ''} ${className}`}>
      <CameraPreview camera={camera} />
      {camera.status !== 'online' && (
        <span className="absolute inset-0 flex items-center justify-center bg-black/60 text-[11px] text-white/80">
          {camera.received_from
            ? t('cameras.receivedFrom', { origin: camera.received_from })
            : !camera.enabled || camera.status === 'disabled'
              ? t('common.off')
              : camera.status === 'paused'
                ? t('common.paused')
                : camera.status === 'connecting'
                  ? t('common.connecting')
                  : t('phoneCameras.offline')}
        </span>
      )}
    </Link>
  )
}

function rtspState(c: Camera): string {
  switch (c.status) {
    case 'online':
      return c.online_since_ms ? t('cameras.sessionActiveForNow', { now: formatDuration(Date.now() - c.online_since_ms) }) : t('cameras.sessionActive')
    case 'connecting':
      return t('cameras.attemptAttemptInProgress', { attempt: c.attempt ?? 1 })
    case 'retrying':
      return t('cameras.failedAttemptAttemptRetryIn', { attempt: c.attempt ?? '?', retry_in_ms: formatDuration(c.retry_in_ms) })
    case 'disabled':
      return t('cameras.notConnected')
    case 'paused':
      return t('cameras.pausedUntilResumedOrRestarted')
    default:
      return '—'
  }
}

type Dialog =
  | { kind: 'none' }
  | { kind: 'form'; camera: Camera | null; preset?: CameraPreset; copyOf?: Camera }
  | { kind: 'discover' }
  | { kind: 'probe'; camera: Camera; state: 'running' | { ok: ProbeResult } | { error: string } }
  | { kind: 'delete'; camera: Camera; error: string | null; busy: boolean }

function Actions({ camera, onDialog }: { camera: Camera; onDialog: (d: Dialog) => void }) {
  const demo = useIsDemo()
  const manage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  const probe = async () => {
    onDialog({ kind: 'probe', camera, state: 'running' })
    try {
      onDialog({ kind: 'probe', camera, state: { ok: await probeCamera(camera.id) } })
    } catch (e) {
      onDialog({ kind: 'probe', camera, state: { error: describeError(e) } })
    }
  }
  const fromFile = t('cameras.cameraDeclaredInConfigToml')
  return (
    <div className="flex flex-wrap justify-end gap-1">
      <IconButton
        label={t('cameras.testTheConnection')}
        icon={<PlugZap className="size-4" />}
        disabledReason={demo ? t('common.notAvailableInDemoMode') : readOnly ? readOnly : manage ? null : t('cameras.useRustnvrProbeCameraId', { id: camera.id })}
        onClick={() => void probe()}
      />
      <PauseButton camera={camera} compact />
      <IconButton label={t('common.edit')} icon={<Pencil className="size-4" />} onClick={() => onDialog({ kind: 'form', camera })} />
      <IconButton
        label={t('cameras.duplicateName', { name: camera.name })}
        icon={<CopyPlus className="size-4" />}
        disabledReason={demo ? t('common.notAvailableInDemoMode') : readOnly ? readOnly : manage ? null : t('cameras.duplicateNeedsManagement')}
        onClick={() => onDialog({ kind: 'form', camera: null, copyOf: camera })}
      />
      <IconButton
        label={t('common.delete')}
        icon={<Trash className="size-4" />}
        disabledReason={demo ? t('common.notAvailableInDemoMode') : readOnly ? readOnly : !manage ? fromFile : camera.managed ? null : fromFile}
        onClick={() => onDialog({ kind: 'delete', camera, error: null, busy: false })}
      />
    </div>
  )
}

/** Recording on/off for one camera. */
function RecordingToggle({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const canManage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  const { source } = useData()
  const [busy, setBusy] = useState(false)
  return (
    <Switch
      label={camera.recording_enabled ? t('cameras.stopRecordingName', { name: camera.name }) : t('cameras.recordName', { name: camera.name })}
      checked={camera.recording_enabled}
      busy={busy}
      disabledReason={recordingToggleBlocker(camera, canManage, demo, readOnly)}
      onChange={async (record) => {
        setBusy(true)
        try {
          source.store.upsertCamera(await setRecording(camera, record))
        } catch (e) {
          source.store.notify('error', `${camera.name} : ${describeError(e)}`, camera.id)
        } finally {
          setBusy(false)
        }
      }}
    />
  )
}

/** Sound recording on/off for one camera. */
function AudioToggle({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const canManage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  const { source } = useData()
  const [busy, setBusy] = useState(false)
  const label = camera.record_audio ? t('cameras.stopRecordingTheSoundOf', { name: camera.name }) : t('cameras.recordTheSoundOfName', { name: camera.name })
  return (
    <IconButton
      label={label}
      icon={camera.record_audio ? <Mic className="size-4" /> : <MicOff className="size-4 text-muted" />}
      disabledReason={recordingToggleBlocker(camera, canManage, demo, readOnly) ?? (busy ? t('common.changing') : null)}
      onClick={async () => {
        setBusy(true)
        try {
          source.store.upsertCamera(await setAudio(camera.id, !camera.record_audio))
        } catch (e) {
          source.store.notify('error', `${camera.name} : ${describeError(e)}`, camera.id)
        } finally {
          setBusy(false)
        }
      }}
    />
  )
}

/** What the camera's sound looks like, for the recording column. */
function audioText(c: Camera): string {
  if (!c.record_audio) return t('cameras.soundNotRecorded')
  const kind = (a: string) => (a.startsWith('mp4a') ? 'AAC' : a.startsWith('opus') ? t('cameras.g711ConvertedToOpus') : a)
  if (c.audio) return t('cameras.soundRecordedAudio', { audio: kind(c.audio) })
  return c.status === 'online' ? t('cameras.noAACOrG711') : t('cameras.soundRecordedIfTheCamera')
}

/** Starts or stops the recording of every camera managed from the interface. */
function RecordAll({ cameras }: { cameras: Camera[] }) {
  const demo = useIsDemo()
  const canManage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  const { source } = useData()
  const [busy, setBusy] = useState(false)
  const [confirmStop, setConfirmStop] = useState(false)
  const switchable = cameras.filter((c) => recordingToggleBlocker(c, canManage, demo, readOnly) === null)
  const fixed = cameras.length - switchable.length
  const allOn = switchable.length > 0 && switchable.every((c) => c.recording_enabled)
  const apply = async (record: boolean) => {
    setBusy(true)
    let failed = 0
    for (const c of switchable.filter((c) => c.recording_enabled !== record)) {
      try {
        source.store.upsertCamera(await setRecording(c, record))
      } catch (e) {
        failed++
        source.store.notify('error', `${c.name} : ${describeError(e)}`, c.id)
      }
    }
    setBusy(false)
    const note = fixed > 0 ? t('cameras.fixedConfigTomlCameraS', { fixed }) : ''
    if (failed === 0) source.store.notify('info', record ? t('cameras.recordingOnForEveryCamera', { note }) : t('cameras.recordingStoppedForEveryCamera', { note }))
  }
  const reason = demo
    ? t('common.notAvailableInDemoMode')
    : readOnly
      ? readOnly
      : switchable.length === 0
      ? t('cameras.noCameraCanBeChanged')
      : busy
        ? t('common.changing')
        : null
  return (
    <>
      {allOn ? (
        <Button icon={<CircleStop className="size-4" />} disabledReason={reason} onClick={() => setConfirmStop(true)}>
          {t('cameras.stopAll')}
        </Button>
      ) : (
        <Button icon={<Radio className="size-4" />} disabledReason={reason} onClick={() => void apply(true)}>
          {t('cameras.recordAll')}
        </Button>
      )}
      <ConfirmDialog
        open={confirmStop}
        title={t('cameras.stopAllRecordings')}
        danger
        confirmLabel={t('cameras.stopAll')}
        message={
          <>
            {t('cameras.noneOfThe')}{switchable.length}{t('cameras.cameraSManagedFromThe')}
            {fixed > 0 && <span className="mt-2 block">{fixed}{t('cameras.configTomlCameraSAre')}</span>}
          </>
        }
        onCancel={() => setConfirmStop(false)}
        onConfirm={() => {
          setConfirmStop(false)
          void apply(false)
        }}
      />
    </>
  )
}

function Origin({ camera }: { camera: Camera }) {
  if (camera.received_from) return <Badge tone="info">{t('cameras.receivedFrom', { origin: camera.received_from })}</Badge>
  return camera.managed ? <Badge tone="info">{t('cameras.interface')}</Badge> : <Badge>config.toml</Badge>
}

/** Codec, size, rate and sub stream of a camera. */
function StreamDetails({ camera: c }: { camera: Camera }) {
  return (
    <>
      <div>
        {c.codec?.toUpperCase() ?? '—'} · {formatResolution(c.width, c.height)}
      </div>
      <div className="text-muted">
        {c.fps === null ? '—' : t('cameras.fpsFps', { fps: formatNumber(c.fps, 1) })} · {formatBitrate(c.bitrate_kbps)}
      </div>
      <div className="text-muted">{t('cameras.subStream')}{c.has_sub_stream ? (c.sub_status === 'online' ? t('cameras.onlineLiveView') : t('cameras.liveViewSubStatus', { sub_status: c.sub_status ?? '—' })) : t('cameras.none')}</div>
    </>
  )
}

/** Sound, mode, destinations and counters of the recording. */
function RecordingDetails({ camera: c }: { camera: Camera }) {
  return (
    <>
      <div>{audioText(c)}</div>
      <div>{c.recording_enabled ? `${c.record_mode === 'motion' ? t('cameras.onMotion') : t('cameras.continuous')} · ${destinationsLabel(c.record_destinations)}` : t('cameras.turnOnToRecord')}</div>
      {c.recorder && (
        <div>
          {formatNumber(c.recorder.segments)}{t('cameras.segments')}{formatNumber(c.recorder.write_errors)}{t('cameras.errors')}
        </div>
      )}
    </>
  )
}

export function CamerasPage() {
  const cameras = useLive((s) => s.cameras)
  const readOnly = useReadOnly()
  const loaded = useLive((s) => s.loaded)
  const error = useLive((s) => s.error)
  const demo = useIsDemo()
  const { source } = useData()
  const [dialog, setDialog] = useState<Dialog>({ kind: 'none' })
  const discovery = useCapability('discovery') === true
  const ids = cameras.map((c) => c.id)
  const remove = async (camera: Camera) => {
    setDialog({ kind: 'delete', camera, error: null, busy: true })
    try {
      await deleteCamera(camera.id)
      source.store.removeCamera(camera.id)
      source.store.notify('info', t('cameras.nameDeletedRecordingsKept', { name: camera.name }), camera.id)
      setDialog({ kind: 'none' })
    } catch (e) {
      setDialog({ kind: 'delete', camera, error: describeError(e), busy: false })
    }
  }

  return (
    <>
      <PageHeader
        title={t('common.cameras')}
        description={t('cameras.camerasOfConfigTomlAnd')}
        actions={
          <div className="flex flex-wrap gap-2">
            {loaded && cameras.length > 0 && <RecordAll cameras={cameras} />}
            <Button
              icon={<Radar className="size-4" />}
              disabledReason={readOnly ?? (demo ? t('common.notAvailableInDemoMode') : discovery ? null : t('cameras.thisServerCannotFindCameras'))}
              onClick={() => setDialog({ kind: 'discover' })}
            >
              {t('cameras.findOnTheNetwork')}
            </Button>
            <Button variant="primary" icon={<Plus className="size-4" />} disabledReason={readOnly} onClick={() => setDialog({ kind: 'form', camera: null })}>
              {t('cameras.addACamera')}
            </Button>
          </div>
        }
      />
      {!loaded ? (
        error ? <ErrorState error={error} onRetry={reloadPage} /> : <LoadingState />
      ) : cameras.length === 0 ? (
        <Card>
          <EmptyState
            title={t('cameras.noCameraConfigured')}
            icon={<Video className="size-7" />}
            action={
              <Button variant="primary" icon={<Plus className="size-4" />} disabledReason={readOnly} onClick={() => setDialog({ kind: 'form', camera: null })}>
                {t('cameras.addACamera')}
              </Button>
            }
          >
            {t('cameras.useAddACameraTo')}
          </EmptyState>
        </Card>
      ) : (
        <>
          {/* Table only where its seven columns stay readable (window width) */}
          <Card className="hidden overflow-x-auto xl:block">
            <table className="w-full text-sm">
              <thead className="border-b border-line text-left text-xs text-muted">
                <tr>
                  <th className="px-4 py-3 font-medium">{t('cameras.preview')}</th>
                  <th className="px-4 py-3 font-medium">{t('common.camera')}</th>
                  <th className="px-4 py-3 font-medium">{t('cameras.rTSPState')}</th>
                  <th className="px-4 py-3 font-medium">{t('cameras.streams')}</th>
                  <th className="px-4 py-3 font-medium">{t('cameras.recording')}</th>
                  <th className="px-4 py-3 font-medium">{t('cameras.address')}</th>
                  <th className="px-4 py-3" />
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {cameras.map((c) => (
                  <tr key={c.id} className="align-top hover:bg-line/20">
                    <td className="py-3 pr-1 pl-4">
                      <Preview camera={c} className="w-40" />
                    </td>
                    <td className="px-4 py-3">
                      <CameraLink camera={c} />
                      <div className="mt-0.5 flex items-center gap-2 text-xs text-muted">
                        {c.id} <Origin camera={c} />
                      </div>
                    </td>
                    <td className="px-4 py-3">
                      <CameraStatusBadge status={c.status} demo={demo} />
                      <div className="mt-0.5 text-xs text-muted">{rtspState(c)}</div>
                      {c.last_error && <div className="mt-0.5 max-w-xs truncate text-xs text-err" title={c.last_error}>{c.last_error}</div>}
                    </td>
                    <td className="tabular px-4 py-3 text-xs">
                      <StreamDetails camera={c} />
                    </td>
                    <td className="px-4 py-3 text-xs">
                      <div className="mb-1 flex items-center gap-2">
                        <RecordingToggle camera={c} />
                        <RecordingBadge camera={c} />
                        <AudioToggle camera={c} />
                      </div>
                      <div className="text-muted">
                        <RecordingDetails camera={c} />
                      </div>
                    </td>
                    <td className="px-4 py-3 font-mono text-xs text-muted">{c.endpoint}</td>
                    <td className="px-4 py-3">
                      <Actions camera={c} onDialog={setDialog} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>

          {/* Cards below that, in as many columns as fit */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:hidden">
            {cameras.map((c) => (
              // The whole card opens the camera, except its links, switches and buttons.
              <div
                key={c.id}
                className="grid min-w-0 cursor-pointer"
                onClick={(e) => {
                  if (!(e.target as HTMLElement).closest('a, button, input, label, select, [role="switch"], [role="button"], [role="dialog"]')) navigate(cameraHref(c))
                }}
              >
                <Card className="flex flex-col gap-2 p-3 hover:bg-line/20">
                  <Preview camera={c} />
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <CameraLink camera={c} />
                      <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-muted">
                        {c.id} <Origin camera={c} />
                      </div>
                      <div className="font-mono text-xs break-all text-muted">{c.endpoint}</div>
                    </div>
                    <CameraStatusBadge status={c.status} demo={demo} />
                  </div>
                  <p className="text-xs text-muted">{rtspState(c)}</p>
                  {c.last_error && <p className="text-xs text-err">{c.last_error}</p>}
                  <div className="flex flex-wrap items-center gap-2 text-xs">
                    <RecordingToggle camera={c} />
                    <RecordingBadge camera={c} />
                    <AudioToggle camera={c} />
                  </div>
                  <div className="text-xs text-muted">
                    <RecordingDetails camera={c} />
                  </div>
                  <div className="tabular text-xs">
                    <StreamDetails camera={c} />
                  </div>
                  <div className="mt-auto">
                    <Actions camera={c} onDialog={setDialog} />
                  </div>
                </Card>
              </div>
            ))}
          </div>
        </>
      )}
      <CameraForm open={dialog.kind === 'form'} camera={dialog.kind === 'form' ? dialog.camera : null} preset={dialog.kind === 'form' ? dialog.preset : null} copyOf={dialog.kind === 'form' ? dialog.copyOf : null} existingIds={ids} onClose={() => setDialog({ kind: 'none' })} />
      <DiscoveryDialog open={dialog.kind === 'discover'} onClose={() => setDialog((d) => (d.kind === 'discover' ? { kind: 'none' } : d))} onChoose={(preset) => setDialog({ kind: 'form', camera: null, preset })} />
      <Modal
        open={dialog.kind === 'probe'}
        title={dialog.kind === 'probe' ? t('cameras.connectionTestName', { name: dialog.camera.name }) : ''}
        onClose={() => setDialog({ kind: 'none' })}
        footer={<Button onClick={() => setDialog({ kind: 'none' })}>{t('common.close')}</Button>}
      >
        {dialog.kind === 'probe' &&
          (dialog.state === 'running' ? (
            <p className="text-sm text-muted">{t('cameras.connectingToTheCameraUp')}</p>
          ) : 'error' in dialog.state ? (
            <p className="text-sm text-err">{t('common.failed')}{dialog.state.error}</p>
          ) : (
            <div className="space-y-1 text-sm">
              {dialog.state.ok.video ? (
                <p className="text-ok">
                  {t('cameras.connected')}{dialog.state.ok.video.codec.toUpperCase()} {formatResolution(dialog.state.ok.video.width, dialog.state.ok.video.height)}{t('cameras.firstPictureAfter')}{dialog.state.ok.video.time_to_key_frame_ms}{t('cameras.ms')}
                </p>
              ) : (
                <p className="text-warn">{t('cameras.theCameraAnswersButAnnounces')}</p>
              )}
              <p className="text-xs text-muted">{t('cameras.announcedStreams')}{dialog.state.ok.streams.map((x) => `${x.media}/${x.encoding}`).join(', ')}</p>
            </div>
          ))}
      </Modal>
      <ConfirmDialog
        open={dialog.kind === 'delete'}
        title={t('cameras.deleteTheCamera')}
        danger
        confirmLabel={dialog.kind === 'delete' && dialog.busy ? t('common.deleting') : t('common.delete')}
        message={
          dialog.kind === 'delete' ? (
            <>
              <strong className="text-fg">{dialog.camera.name}</strong>{t('cameras.willBeDisconnectedAndRemoved')}
              {dialog.error && <span className="mt-2 block text-err">{t('common.failed')}{dialog.error}</span>}
            </>
          ) : null
        }
        onCancel={() => setDialog({ kind: 'none' })}
        onConfirm={() => dialog.kind === 'delete' && !dialog.busy && void remove(dialog.camera)}
      />
    </>
  )
}
