import { ArrowLeft, Camera as CameraIcon, ChevronDown, ChevronUp, CirclePlay, CopyPlus, Download, Info, Maximize, Moon, Pencil, Radio, Settings2, Shapes, Video } from 'lucide-react'
import { useMemo, useRef, useState, type ReactNode } from 'react'
import { CameraForm } from '../components/cameras/CameraForm'
import { CameraPlayer } from '../components/cameras/CameraPlayer'
import { CameraSettings, type CamCategory } from '../components/cameras/CameraSettings'
import { MotionStatus } from '../components/cameras/MotionPanel'
import { CameraRecord } from '../components/cameras/CameraRecord'
import { PauseButton } from '../components/cameras/PauseButton'
import { RebootButton } from '../components/cameras/RebootButton'
import { PtzPanel } from '../components/cameras/PtzPanel'
import { TalkButton } from '../components/cameras/TalkButton'
import { RecordingBadge } from '../components/cameras/RecordingBadge'
import { SeenObjects } from '../components/cameras/SeenObjects'
import { TimelapseCard } from '../components/cameras/TimelapseCard'
import { Button, buttonClass } from '../components/ui/Button'
import { Badge, Card, CardHeader, InfoList } from '../components/ui/Card'
import { EmptyState, ErrorState, LoadingState, reloadPage } from '../components/ui/States'
import { CameraStatusBadge } from '../components/ui/StatusIndicator'
import { Segmented, Tabs } from '../components/ui/Tabs'
import { useIsViewer, useReadOnly } from '../auth/AuthGate'
import { describeError } from '../api/client'
import { snapshotUrl } from '../api/endpoints'
import { useCapability, useData, useIsDemo, useLive } from '../data/DataContext'
import { useAsync } from '../hooks/useAsync'
import { useInHomeAssistant } from '../hooks/useHomeAssistant'
import { useNow } from '../hooks/useUi'
import {
  formatBitrate,
  formatBytes,
  formatDateTime,
  destinationsLabel,
  formatDuration,
  formatNumber,
  formatResolution,
  formatTime,
  fromDateInput,
  startOfDay,
  toDateInput,
} from '../lib/format'
import { Link, navigate } from '../lib/router'
import { recordingToggleBlocker, setRecording } from '../lib/recording'
import type { LiveStream } from '../api/endpoints'
import type { Camera } from '../types/api'
import { t } from '../lib/i18n'
import { restreamHost } from '../lib/restream'
import { withBase } from '../lib/build'
import { leave } from '../lib/unsaved'

type TabKey = 'live' | 'recordings' | 'settings' | 'tech'

const DAY = 86_400_000
/** Recordings shown before « Show the others »: the time-lapses stay in sight below. */
const FIRST_SHOWN = 10

function useDayRecordings(cameraId: string, day: number) {
  const { source } = useData()
  return useAsync((signal) => source.recordings(cameraId, day, day + DAY, signal), [source, cameraId, day])
}

function RecordingsTab({ camera }: { camera: Camera }) {
  const now = useNow(60_000)
  const [day, setDay] = useState(() => startOfDay(now))
  const [all, setAll] = useState(false)
  const list = useDayRecordings(camera.id, day)
  const total = list.data?.reduce((a, r) => a + r.duration_ms, 0) ?? 0
  const newest = list.data ? [...list.data].reverse() : []
  const shown = all ? newest : newest.slice(0, FIRST_SHOWN)
  const hidden = newest.length - FIRST_SHOWN
  return (
    <Card>
      <CardHeader
        title={t('cameraDetail.recordings')}
        subtitle={list.data ? t('cameraDetail.dataSegmentsTotal', { data: list.data.length, total: formatDuration(total) }) : undefined}
        actions={
          <input
            type="date"
            aria-label={t('common.day')}
            className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm"
            value={toDateInput(day)}
            max={toDateInput(now)}
            onChange={(e) => {
              const d = fromDateInput(e.target.value)
              if (d !== null) {
                setDay(d)
                setAll(false)
              }
            }}
          />
        }
      />
      {list.error ? (
        <ErrorState error={list.error} onRetry={list.reload} />
      ) : !list.data ? (
        <LoadingState />
      ) : list.data.length === 0 ? (
        <EmptyState title={t('cameraDetail.noRecordingOnThatDay')} />
      ) : (
        <>
        <ul className="max-h-[520px] divide-y divide-line overflow-y-auto">
          {shown.map((r) => (
            <li key={r.start_ms} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2 text-sm">
              <span className="tabular w-32 shrink-0">
                {formatTime(r.start_ms, true)} → {formatTime(r.end_ms)}
              </span>
              <span className="tabular hidden text-muted sm:inline">{formatDuration(r.duration_ms)}</span>
              <span className="tabular hidden text-muted md:inline">{formatBytes(r.bytes)}</span>
              <div className="ml-auto flex gap-1">
                <Button size="sm" icon={<CirclePlay className="size-3.5" />} onClick={() => navigate(`/playback?camera=${encodeURIComponent(camera.id)}&t=${r.start_ms}`)}>
                  {t('common.play')}
                </Button>
                {r.url ? (
                  <a href={withBase(r.url)} download className={buttonClass('secondary', 'sm')}>
                    <Download className="size-3.5" aria-hidden /> MP4
                  </a>
                ) : (
                  <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={t('cameraDetail.fictionalRecordingDemoModeNo')}>
                    MP4
                  </Button>
                )}
              </div>
            </li>
          ))}
        </ul>
        {hidden > 0 && (
          <button
            type="button"
            aria-expanded={all}
            onClick={() => setAll(!all)}
            className="flex w-full items-center justify-center gap-1.5 border-t border-line px-4 py-2 text-xs text-muted hover:bg-line/40 hover:text-fg"
          >
            {all ? <ChevronUp className="size-4" aria-hidden /> : <ChevronDown className="size-4" aria-hidden />}
            {all ? t('cameraDetail.showFewer') : t('cameraDetail.showTheHiddenOthers', { hidden })}
          </button>
        )}
        </>
      )}
    </Card>
  )
}

function TodayRecordedDuration({ cameraId }: { cameraId: string }) {
  const now = useNow(60_000)
  const list = useDayRecordings(cameraId, startOfDay(now))
  if (list.error) return <span className="text-muted">{t('cameraDetail.unavailable')}</span>
  if (!list.data) return <span className="text-muted">…</span>
  return <>{formatDuration(list.data.reduce((a, r) => a + r.duration_ms, 0))}</>
}

export function CameraDetailPage({ id }: { id: string }) {
  const camera = useLive((s) => s.cameras.find((c) => c.id === id))
  const loaded = useLive((s) => s.loaded)
  const error = useLive((s) => s.error)
  const ids = useLive((s) => s.cameras).map((c) => c.id)
  const demo = useIsDemo()
  const live = useCapability('live_video')
  const snapshots = useCapability('snapshots')
  const canManage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  // A viewer has no list of cameras to manage: back to the overview.
  const viewer = useIsViewer()
  const back = viewer ? '/' : '/cameras'
  const { source, capabilities } = useData()
  const [toggling, setToggling] = useState(false)
  const [tab, setTab] = useState<TabKey>('live')
  const [editing, setEditing] = useState(false)
  const [copying, setCopying] = useState(false)
  const [setting, setSetting] = useState<CamCategory>('motion')
  const liveRef = useRef<HTMLDivElement>(null)
  const [liveStream, setLiveStream] = useState<LiveStream>('sub')
  const webrtc = useCapability('live_webrtc') === true
  const ptz = useCapability('ptz') === true
  const [transport, setTransport] = useState<'mse' | 'webrtc'>('mse')
  const inHomeAssistant = useInHomeAssistant()
  const tabs = useMemo(
    () => [
      { key: 'live' as const, label: t('cameraDetail.live'), icon: <Radio className="size-4" /> },
      { key: 'recordings' as const, label: t('cameraDetail.recordings'), icon: <Video className="size-4" /> },
      { key: 'settings' as const, label: t('cameraDetail.settings'), icon: <Settings2 className="size-4" /> },
      { key: 'tech' as const, label: t('cameraDetail.technicalInformation'), icon: <Info className="size-4" /> },
    ],
    [],
  )

  if (!camera) {
    if (!loaded) return error ? <ErrorState error={error} onRetry={reloadPage} /> : <LoadingState />
    return (
      <Card>
        <EmptyState title={t('cameraDetail.cameraNotFound')}>
          {t('cameraDetail.noCamera')}{id} ». <Link to={back} className="text-accent hover:underline">{t('cameraDetail.backToTheList')}</Link>
        </EmptyState>
      </Card>
    )
  }

  const noLive = demo ? t('cameraDetail.noVideoToEnlargeIn') : live ? (camera.status === 'online' ? null : t('cameraDetail.cameraOffline')) : t('cameraDetail.liveVideoIsNotAvailable')
  // Addresses other programs read this camera at, while RustNVR republishes it.
  const restreamPort = capabilities?.restream_port
  const restreamBase = restreamPort ? `rtsp://${restreamHost(capabilities?.restream_local_only === true)}:${restreamPort}/${camera.id}` : null
  const restreamRows: [string, ReactNode][] = restreamBase
    ? [
        [t('cameraDetail.rTSPRepublication'), <code key="main" className="select-all">{restreamBase}</code>],
        ...(camera.has_sub_stream ? [[t('cameraDetail.rTSPRepublicationSubStream'), <code key="sub" className="select-all">{`${restreamBase}/sub`}</code>] as [string, ReactNode]] : []),
      ]
    : []
  const tech: [string, ReactNode][] = [
    [t('cameraDetail.codec'), camera.codec?.toUpperCase() ?? '—'],
    [t('cameraDetail.resolution'), formatResolution(camera.width, camera.height)],
    [t('cameraDetail.framesPerSecondMeasured'), camera.fps === null ? '—' : formatNumber(camera.fps, 1)],
    [t('cameraDetail.receivedBitrate'), formatBitrate(camera.bitrate_kbps)],
    [t('cameraDetail.sound'), camera.audio ? `${camera.audio}${camera.audio.startsWith('opus') ? t('cameraDetail.g711OfTheCamera') : ''}, ${camera.record_audio ? t('cameraDetail.recorded') : t('cameraDetail.notRecorded')}` : camera.record_audio ? t('cameraDetail.noAACOrG711') : t('cameraDetail.notRecorded')],
    [t('cameraDetail.onlineFor'), camera.online_since_ms ? formatDateTime(camera.online_since_ms) : '—'],
    [t('cameraDetail.recordedToday'), <TodayRecordedDuration cameraId={camera.id} />],
  ]

  return (
    <>
      <div className="mb-4">
        <Link to={back} className="inline-flex items-center gap-1 text-xs text-muted hover:text-fg">
          <ArrowLeft className="size-3.5" aria-hidden />{viewer ? t('cameraDetail.overview') : t('cameraDetail.cameras')}
        </Link>
      </div>
      <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="min-w-0 text-xl font-semibold">{camera.name}</h1>
            {demo && <Badge tone="demo">{t('common.demo')}</Badge>}
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
            <CameraStatusBadge status={camera.status} demo={demo} />
            {camera.night && (
              <span className="inline-flex items-center gap-1" title={t('cameraDetail.thePictureIsBlackAnd')}>
                <Moon className="size-3.5" aria-hidden />
                {t('cameraDetail.nightVision')}
              </span>
            )}
            {!demo && <MotionStatus camera={camera} />}
            <span className="min-w-0 font-mono break-all">{camera.endpoint}</span>
            {!demo && <SeenObjects camera={camera.id} />}
            {!demo && <RecordingBadge camera={camera} />}
            <span>{camera.recording_enabled ? `${camera.record_mode === 'motion' ? t('cameraDetail.recordingOnMotion') : t('cameraDetail.continuousRecording')} (${destinationsLabel(camera.record_destinations)})` : t('cameraDetail.recordingOff')}</span>
          </div>
        </div>
        <div className="flex flex-wrap gap-2">
          <PauseButton camera={camera} />
          <RebootButton camera={camera} />
          <Button
            icon={<Maximize className="size-4" />}
            disabledReason={noLive}
            onClick={() => {
              setTab('live')
              // The live tab renders on the next frame; the click still counts as a user gesture.
              requestAnimationFrame(() => void liveRef.current?.requestFullscreen().catch(() => undefined))
            }}
          >
            {t('common.fullScreen')}
          </Button>
          <Button
            icon={<CameraIcon className="size-4" />}
            disabledReason={
              demo
                ? t('common.notAvailableInDemoMode')
                : !snapshots
                  ? t('cameraDetail.snapshotsNeedFFmpegWhichCould')
                  : camera.status !== 'online'
                    ? t('cameraDetail.cameraOffline')
                    : null
            }
            onClick={() => {
              // Full-resolution picture of the main stream, downloaded as a file.
              const a = document.createElement('a')
              a.href = `${snapshotUrl(camera.id)}&stream=main`
              a.download = `${camera.id}-${new Date().toISOString().replace(/[:.]/g, '-')}.jpg`
              a.click()
            }}
          >
            {t('cameraDetail.snapshot')}
          </Button>
          <Button
            disabledReason={recordingToggleBlocker(camera, canManage, demo, readOnly) ?? (toggling ? t('common.changing') : null)}
            onClick={async () => {
              setToggling(true)
              try {
                source.store.upsertCamera(await setRecording(camera, !camera.recording_enabled))
              } catch (err) {
                source.store.notify('error', `${camera.name} : ${describeError(err)}`, camera.id)
              } finally {
                setToggling(false)
              }
            }}
          >
            {camera.recording_enabled ? t('cameraDetail.turnRecordingOff') : t('cameraDetail.turnRecordingOn')}
          </Button>
          <Button
            icon={<Shapes className="size-4" />}
            onClick={() => {
              setSetting('zones')
              setTab('settings')
            }}
          >
            {t('cameraDetail.motionZones')}
          </Button>
          <Button variant="primary" icon={<CirclePlay className="size-4" />} onClick={() => navigate(`/playback?camera=${encodeURIComponent(camera.id)}`)}>
            {t('common.playback')}
          </Button>
        </div>
      </div>

      <Tabs tabs={tabs} active={tab} onChange={(next) => leave(() => setTab(next))} />
      <div className="mt-4">
        {tab === 'live' && (
          <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_320px]">
            <div className="space-y-2">
              {!demo && (camera.has_sub_stream || webrtc) && (
                <div className="flex flex-wrap items-center justify-end gap-2 text-xs text-muted">
                  {webrtc && (
                    <>
                      {t('cameraDetail.mode')}
                      <Segmented
                        label={t('cameraDetail.liveViewMode')}
                        options={[
                          { value: 'mse', label: t('cameraDetail.standard') },
                          { value: 'webrtc', label: t('cameraDetail.lowLatencyWebRTCExperimental') },
                        ]}
                        value={transport}
                        onChange={setTransport}
                      />
                    </>
                  )}
                  {camera.has_sub_stream && (
                    <>
                  {t('cameraDetail.liveStream')}
                  <Segmented
                    label={t('cameraDetail.liveStream')}
                    options={[
                      { value: 'sub', label: t('cameraDetail.subStream') },
                      { value: 'main', label: t('cameraDetail.mainHD') },
                    ]}
                    value={liveStream}
                    onChange={setLiveStream}
                  />
                    </>
                  )}
                </div>
              )}
              <div ref={liveRef} className="card aspect-video overflow-hidden">
                {camera.received_from ? (
                  // A copy received from another RustNVR: recordings only.
                  <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center text-sm text-muted">
                    <p>{t('cameras.receivedNoLive', { origin: camera.received_from })}</p>
                    <Link to={`/playback?camera=${encodeURIComponent(camera.id)}`} className="text-accent hover:underline">
                      {t('cameras.receivedPlayback')}
                    </Link>
                  </div>
                ) : (
                  <CameraPlayer camera={camera} active large stream={camera.has_sub_stream ? liveStream : undefined} lowLatency={webrtc && transport === 'webrtc'} />
                )}
              </div>
            </div>
            <div className="space-y-4">
              {ptz && camera.ptz && <PtzPanel camera={camera} />}
              {!demo && camera.status === 'online' && <TalkButton camera={camera} />}
              <Card>
                <CardHeader title={t('cameraDetail.streams')} />
                <div className="px-4 py-2">
                  <InfoList items={tech} />
                </div>
              </Card>
            </div>
          </div>
        )}
        {tab === 'recordings' && (
          <div className="space-y-4">
            <RecordingsTab camera={camera} />
            <TimelapseCard camera={camera} />
          </div>
        )}
        {tab === 'settings' && (
          <CameraSettings
            camera={camera}
            category={setting}
            onCategory={setSetting}
            connection={{
              actions: (
                <div className="flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    icon={<CopyPlus className="size-3.5" />}
                    disabledReason={demo ? t('common.notAvailableInDemoMode') : readOnly ? readOnly : canManage ? null : t('cameras.duplicateNeedsManagement')}
                    onClick={() => setCopying(true)}
                  >
                    {t('cameraDetail.duplicate')}
                  </Button>
                  <Button size="sm" icon={<Pencil className="size-3.5" />} onClick={() => setEditing(true)}>
                    {t('common.edit')}
                  </Button>
                </div>
              ),
              body: (
                <div className="px-4 py-2">
                  <InfoList
                    items={[
                      [t('cameraDetail.technicalIdentifier'), camera.id],
                      [t('common.name'), camera.name],
                      [t('cameraDetail.on'), camera.enabled ? t('cameraDetail.yes') : t('cameraDetail.no')],
                      [t('cameraDetail.mainStream'), camera.endpoint],
                      [t('cameraDetail.subStream'), camera.has_sub_stream ? t('cameraDetail.connectedForTheLiveView', { sub_status: camera.sub_status ?? '—' }) : t('common.none')],
                      [t('cameraDetail.continuousRecording'), camera.recording_enabled ? t('cameraDetail.yes') : t('cameraDetail.no')],
                      ...restreamRows,
                    ]}
                  />
                  <p className="py-3 text-xs text-muted">
                    {t('cameraDetail.theRTSPPathAndThe')}
                    {restreamBase && t('cameraDetail.giveTheRepublicationAddressesTo') + (capabilities?.restream_local_only ? t('cameraDetail.usableFromTheMachineRunning') : '.')}
                    {restreamBase && inHomeAssistant && ` ${t('cameraDetail.homeAssistantRestreamPort', { port: restreamPort ?? 8554 })}`}
                  </p>
                </div>
              ),
            }}
          />
        )}
        {tab === 'tech' && (
          <div className="grid gap-4 lg:grid-cols-2">
            <Card>
              <CardHeader title={t('cameraDetail.rTSPIngestion')} subtitle={t('cameraDetail.sinceRustNVRStarted')} />
              <div className="px-4 py-2">
                <InfoList
                  items={[
                    ...tech.slice(0, 5),
                    [t('cameraDetail.framesReceived'), formatNumber(camera.stream.frames)],
                    [t('cameraDetail.keyFrames'), formatNumber(camera.stream.key_frames)],
                    [t('cameraDetail.dataReceived'), formatBytes(camera.stream.bytes)],
                    [t('cameraDetail.rTPPacketsLost'), formatNumber(camera.stream.lost_packets)],
                    [t('cameraDetail.sessions'), formatNumber(camera.stream.sessions)],
                    [t('cameraDetail.sessionFailuresLosses'), formatNumber(camera.stream.failures)],
                    [t('cameraDetail.framesDroppedQueueFull'), formatNumber(camera.stream.dropped_frames)],
                    [t('cameraDetail.lastError'), camera.last_error ?? '—'],
                  ]}
                />
              </div>
            </Card>
            <Card>
              <CardHeader title={t('cameraDetail.recorder')} subtitle={t('cameraDetail.sinceRustNVRStarted')} />
              <div className="px-4 py-2">
                {camera.recorder ? (
                  <InfoList
                    items={[
                      [t('cameraDetail.finishedSegments'), formatNumber(camera.recorder.segments)],
                      [t('cameraDetail.framesWritten'), formatNumber(camera.recorder.frames_written)],
                      [t('cameraDetail.bytesWritten'), formatBytes(camera.recorder.bytes_written)],
                      [t('cameraDetail.framesSkipped'), formatNumber(camera.recorder.frames_skipped)],
                      [t('cameraDetail.writeErrors'), formatNumber(camera.recorder.write_errors)],
                      [t('cameraDetail.discontinuities'), formatNumber(camera.recorder.discontinuities)],
                    ]}
                  />
                ) : (
                  <EmptyState title={t('cameraDetail.recordingOffForThisCamera')} />
                )}
              </div>
            </Card>
            <CameraRecord camera={camera} />
          </div>
        )}
      </div>
      <CameraForm open={editing} camera={camera} existingIds={ids} onClose={() => setEditing(false)} />
      <CameraForm open={copying} camera={null} copyOf={camera} existingIds={ids} onClose={() => setCopying(false)} />
    </>
  )
}
