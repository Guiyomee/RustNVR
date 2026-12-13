import { updateCamera } from '../api/endpoints'
import type { Camera } from '../types/api'
import { t } from './i18n'

export type RecordingTone = 'rec' | 'idle' | 'warn' | 'off'

/** What the camera is doing right now regarding recording, as shown in the interface. */
export function recordingState(c: Camera): { tone: RecordingTone; label: string; title: string } {
  if (!c.enabled) return { tone: 'off', label: t('common.off'), title: t('recording.cameraOffNothingIsRecorded') }
  if (!c.recording_enabled) return { tone: 'off', label: t('recording.notRecorded'), title: t('recording.recordingOffForThisCamera') }
  if (c.status === 'paused') return { tone: 'off', label: t('common.paused'), title: t('recording.cameraPausedNothingIsRecorded') }
  if (c.status !== 'online') return { tone: 'warn', label: t('recording.interrupted'), title: t('recording.recordingOnButCameraOffline') }
  if ((c.recorder?.write_errors ?? 0) > 0) return { tone: 'warn', label: t('recording.rECErrors'), title: t('recording.writeErrorsWriteErrorS', { write_errors: c.recorder?.write_errors }) }
  if (c.record_mode === 'motion') {
    if (!c.motion.enabled) return { tone: 'warn', label: t('recording.detectionOff'), title: t('recording.recordingOnMotionButDetection') }
    return c.motion.active
      ? { tone: 'rec', label: 'REC', title: t('recording.motionNowRecording') }
      : { tone: 'idle', label: t('recording.onMotion'), title: t('recording.waitingForMotionEarlierPictures') }
  }
  return { tone: 'rec', label: 'REC', title: t('recording.continuousRecordingInProgress') }
}

/** Why recording cannot be switched from the interface for `camera`, or null. */
export function recordingToggleBlocker(camera: Camera, canManage: boolean, demo: boolean, readOnly: string | null = null): string | null {
  if (demo) return t('common.notAvailableInDemoMode')
  if (readOnly) return readOnly
  if (!canManage || !camera.managed || !camera.edit) return t('recording.cameraDeclaredInConfigToml')
  return null
}

/**
 * Enables or disables the recording of a camera managed from the interface.
 * The password is omitted (the server keeps the stored one); enabling a
 * camera that had no destination uses the default destination.
 */
export async function setRecording(camera: Camera, record: boolean): Promise<Camera> {
  const e = camera.edit
  if (!e) throw new Error(t('recording.cameraCannotBeChangedFrom'))
  const stream = (url: string) => ({ url, username: e.username, transport: e.transport })
  return updateCamera(camera.id, {
    name: camera.name,
    enabled: camera.enabled,
    record,
    // Everything else as it is: the webcam, or the streams and the ONVIF port.
    ...(e.usb
      ? { main: null, sub: null, usb: e.usb, onvif_port: null }
      : { main: stream(e.main_url), sub: e.sub_url ? stream(e.sub_url) : null, usb: null, onvif_port: e.onvif_port ?? null }),
    record_destinations: camera.record_destinations,
    record_mode: camera.record_mode,
    retention_days: camera.retention_days,
    max_size_gb: camera.max_size_gb,
    record_audio: camera.record_audio,
  })
}
