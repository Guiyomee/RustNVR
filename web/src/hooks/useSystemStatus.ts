import { useLive } from '../data/DataContext'
import type { Tone } from '../components/ui/StatusIndicator'
import { t } from '../lib/i18n'

export interface GlobalStatus {
  tone: Tone
  label: string
  detail: string
  /** Cameras on and not paused by hand, and how many of them are online. */
  counts?: { online: number; expected: number; paused: number }
}

/** Overall NVR state shown in the top bar, derived from real live data only. */
export function useGlobalStatus(): GlobalStatus {
  const connection = useLive((s) => s.connection)
  const error = useLive((s) => s.error)
  const authRequired = useLive((s) => s.authRequired)
  const cameras = useLive((s) => s.cameras)
  const loaded = useLive((s) => s.loaded)

  if (authRequired) return { tone: 'warn', label: t('common.signInRequired'), detail: t('useSystemStatus.reloadThePageToSign') }
  if (error && connection !== 'open') return { tone: 'err', label: t('useSystemStatus.connectionLost'), detail: error }
  if (!loaded) return { tone: 'neutral', label: t('common.connecting'), detail: t('useSystemStatus.connectingToTheRustNVRServer') }
  const on = cameras.filter((c) => c.enabled)
  // A camera paused by hand is not a fault: neither offline nor expected.
  const enabled = on.filter((c) => c.status !== 'paused')
  const online = enabled.filter((c) => c.status === 'online').length
  const counts = { online, expected: enabled.length, paused: on.length - enabled.length }
  const pausedNote = counts.paused > 0 ? t('useSystemStatus.pausedCameraSPaused', { paused: counts.paused }) : ''
  const writeErrors = enabled.some((c) => (c.recorder?.write_errors ?? 0) > 0)
  if (on.length === 0) return { tone: 'neutral', label: t('useSystemStatus.noCamera'), detail: t('useSystemStatus.noCameraOnInThe') }
  if (enabled.length === 0) return { tone: 'neutral', label: t('useSystemStatus.camerasPaused'), detail: t('useSystemStatus.everyCameraThatIsOn'), counts }
  if (online === 0) return { tone: 'err', label: t('useSystemStatus.noCameraOnline'), detail: t('useSystemStatus.enabledCameraSOffline', { enabled: enabled.length }) + pausedNote, counts }
  if (online < enabled.length) return { tone: 'warn', label: t('useSystemStatus.degraded'), detail: t('useSystemStatus.enabledCameraSOffline', { enabled: enabled.length - online }) + pausedNote, counts }
  if (writeErrors) return { tone: 'warn', label: t('useSystemStatus.degraded'), detail: t('useSystemStatus.writeErrorsHappenedSinceStartup'), counts }
  if (enabled.some((c) => c.motion.paused)) return { tone: 'warn', label: t('useSystemStatus.detectionPaused'), detail: t('useSystemStatus.motionDetectionIsPausedOn'), counts }
  if (connection === 'polling') return { tone: 'warn', label: t('useSystemStatus.operational'), detail: t('useSystemStatus.realTimeInterruptedRefreshedEvery') + pausedNote, counts }
  return { tone: 'ok', label: t('useSystemStatus.operational'), detail: t('useSystemStatus.allCamerasThatAreOn') + pausedNote, counts }
}
