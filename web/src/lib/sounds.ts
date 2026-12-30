// Sounds played through the cameras' loudspeakers: names of those of
// RustNVR, length as text, and a recording of the browser's microphone
// (sent to the server like a file, which converts it).

import type { Sound } from '../types/api'
import { t } from './i18n'

/** The name shown for a sound: those of RustNVR in the language of the interface. */
export function soundName(sound: Sound): string {
  if (!sound.builtin) return sound.name
  switch (sound.id) {
    case 'builtin-chime':
      return t('sounds.chime')
    case 'builtin-beep':
      return t('sounds.beep')
    case 'builtin-alarm':
      return t('sounds.alarm')
    default:
      return sound.name
  }
}

/** « 2,5 s » */
export function soundLength(ms: number): string {
  return t('sounds.seconds', { seconds: (Math.round(ms / 100) / 10).toLocaleString() })
}

/** A recording in progress; `stop` ends it and gives the sound (null: nothing recorded). */
export interface MicRecording {
  stop: () => Promise<Blob | null>
}

/**
 * Starts recording the microphone (needs HTTPS). Stops by itself after
 * `maxSeconds`, then calls `onLimit`.
 */
export async function recordMicrophone(maxSeconds: number, onLimit: () => void): Promise<MicRecording> {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
  })
  const recorder = new MediaRecorder(stream)
  const chunks: Blob[] = []
  recorder.ondataavailable = (e) => {
    if (e.data.size > 0) chunks.push(e.data)
  }
  const done = new Promise<Blob | null>((resolve) => {
    recorder.onstop = () => {
      stream.getTracks().forEach((track) => track.stop())
      resolve(chunks.length ? new Blob(chunks, { type: recorder.mimeType || 'audio/webm' }) : null)
    }
  })
  recorder.start()
  const timer = window.setTimeout(() => {
    if (recorder.state !== 'inactive') {
      recorder.stop()
      onLimit()
    }
  }, maxSeconds * 1000)
  return {
    stop: () => {
      window.clearTimeout(timer)
      if (recorder.state !== 'inactive') recorder.stop()
      return done
    },
  }
}
