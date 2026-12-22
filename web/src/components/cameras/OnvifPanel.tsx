import { RefreshCw } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { getOnvifDetections, type OnvifDetections } from '../../api/endpoints'
import { useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { Camera } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { EmptyState, LoadingState } from '../ui/States'
import type { MotionEditor } from './MotionPanel'

/** Name of each kind of detection the server sends. */
function kindName(kind: string): string {
  const names: Record<string, string> = {
    motion: t('onvifPanel.kindMotion'),
    motion_alarm: t('onvifPanel.kindMotionAlarm'),
    person: t('onvifPanel.kindPerson'),
    vehicle: t('onvifPanel.kindVehicle'),
    animal: t('onvifPanel.kindAnimal'),
    face: t('onvifPanel.kindFace'),
    visitor: t('onvifPanel.kindVisitor'),
    package: t('onvifPanel.kindPackage'),
  }
  return names[kind] ?? t('onvifPanel.kindOther')
}

/**
 * Camera settings › Détections de la caméra: what the camera detects itself,
 * read from its ONVIF events. The ticks go into the detection draft `m`,
 * saved with the other detection settings.
 */
export function OnvifPanel({ camera, m }: { camera: Camera; m: MotionEditor }) {
  const demo = useIsDemo()
  const [fresh, setFresh] = useState<OnvifDetections | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const kept = useAsync(() => (demo || !camera.ptz ? Promise.resolve(null) : getOnvifDetections(camera.id)), [demo, camera.id, camera.ptz])
  const reload = async () => {
    setBusy(true)
    setError(null)
    try {
      setFresh(await getOnvifDetections(camera.id, true))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const read = fresh ?? kept.data
  const listening = read?.listening ?? null
  const activeNames = (listening?.active ?? []).map((topic) => kindName(read?.detections.find((d) => d.topic === topic)?.kind ?? 'other'))
  const failure = error ?? (kept.error ? describeError(kept.error) : null)
  const used = m.s.onvif_detections ?? []
  const reason = m.reason
  const toggle = (topic: string, on: boolean) => m.edit({ onvif_detections: on ? [...used.filter((u) => u !== topic), topic] : used.filter((u) => u !== topic) })
  // Kept, but nothing opens an event with them now.
  const unused = !m.s.enabled || m.by === 'rustnvr'
  return (
    <div>
      {unused && camera.ptz && !demo && <p className="mx-4 mb-3 rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">{t('cameraSettings.onvifUnused')}</p>}
      {camera.ptz && !demo && (
        <div className="flex flex-wrap items-center justify-between gap-2 px-4 pb-3 text-xs text-muted">
          <span>{read ? t('onvifPanel.readOn', { date: formatDateTime(read.read_ms) }) : null}</span>
          <Button size="sm" icon={<RefreshCw className="size-4" />} disabledReason={busy ? t('onvifPanel.reading') : null} onClick={() => void reload()}>
            {t('onvifPanel.readAgain')}
          </Button>
        </div>
      )}
      {demo ? (
        <EmptyState title={t('common.notAvailableInDemoMode')} />
      ) : !camera.ptz ? (
        <EmptyState title={t('cameraRecord.oNVIFPortNotSet')}>{t('cameraRecord.setTheCamerasONVIFPort')}</EmptyState>
      ) : read ? (
        <>
          {read.detections.length === 0 ? (
            <EmptyState title={t('onvifPanel.noDetection')} />
          ) : (
            <div className="overflow-x-auto px-1">
              <table className="w-full min-w-[40rem] text-left text-sm">
                <thead className="text-xs text-muted">
                  <tr className="border-b border-line">
                    <th className="w-20 px-3 py-2 font-medium">{t('onvifPanel.use')}</th>
                    <th className="px-3 py-2 font-medium">{t('onvifPanel.detection')}</th>
                    <th className="px-3 py-2 font-medium">{t('onvifPanel.onvifTopic')}</th>
                    <th className="px-3 py-2 font-medium">{t('onvifPanel.listedByTheCamera')}</th>
                    <th className="px-3 py-2 font-medium">{t('onvifPanel.stateRead')}</th>
                  </tr>
                </thead>
                <tbody>
                  {read.detections.map((d) => (
                    <tr key={d.topic} className="border-b border-line last:border-b-0">
                      <td className="px-3 py-2">
                        <input
                          type="checkbox"
                          className="size-4 accent-accent"
                          aria-label={t('onvifPanel.useName', { name: kindName(d.kind) })}
                          title={reason ?? undefined}
                          checked={used.includes(d.topic)}
                          disabled={reason !== null}
                          onChange={(e) => toggle(d.topic, e.target.checked)}
                        />
                      </td>
                      <th scope="row" className="px-3 py-2 font-medium">{kindName(d.kind)}</th>
                      <td className="px-3 py-2 font-mono text-xs break-all">{d.topic}</td>
                      <td className={`px-3 py-2 ${d.announced ? '' : 'text-warn'}`}>{d.announced ? t('onvifPanel.yes') : t('onvifPanel.noSentAnyway')}</td>
                      <td className="px-3 py-2">
                        {d.state === null ? (
                          <span className="text-muted">—</span>
                        ) : (
                          <Badge tone={d.state ? 'ok' : 'neutral'}>{d.state ? t('onvifPanel.on') : t('onvifPanel.off')}</Badge>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <div className="space-y-1 border-t border-line px-4 py-3 text-xs text-muted">
            <p>{t('onvifPanel.stateHelp')}</p>
            {listening && (
              <p className={listening.error ? 'text-err' : undefined}>
                {listening.connected
                  ? t('onvifPanel.listeningSince', { date: formatDateTime(listening.since_ms) })
                  : listening.error
                    ? t('onvifPanel.notReceivedError', { error: listening.error })
                    : t('onvifPanel.connecting')}
                {activeNames.length > 0 && ` · ${t('onvifPanel.activeNow', { names: activeNames.join(', ') })}`}
              </p>
            )}
            {read.other_topics > 0 && <p>{t('onvifPanel.otherTopics', { count: read.other_topics })}</p>}
            {error && <p className="text-err">{error}</p>}
          </div>
        </>
      ) : failure ? (
        <p className="px-4 py-3 text-sm text-err">{failure}</p>
      ) : (
        <LoadingState compact />
      )}
    </div>
  )
}
