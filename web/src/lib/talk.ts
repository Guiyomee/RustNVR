// « Parler » : the browser's microphone sent to a camera's loudspeaker.
//
// The microphone goes through an audio worklet (`talkWorklet.js`) that makes
// 16-bit mono samples at 8 kHz, sent as binary WebSocket messages; the
// server codes them in G.711 for the camera (ONVIF backchannel). While a
// camera is talked through, its live sound is muted here (else the voice
// comes back through the camera's microphone): players read `useTalking`.

import { useSyncExternalStore } from 'react'
import { talkUrl } from '../api/endpoints'
import workletUrl from './talkWorklet.js?url&no-inline'

const talking = new Set<string>()
const listeners = new Set<() => void>()
let version = 0

function changed() {
  version += 1
  for (const l of listeners) l()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** True while this browser talks through the camera (its live sound is then muted). */
export function useTalking(cameraId: string): boolean {
  useSyncExternalStore(subscribe, () => version)
  return talking.has(cameraId)
}

/** States of a talk shown by the button. */
export type TalkPhase = 'connecting' | 'live' | 'ended'

/** A talk in progress; `stop` ends it (idempotent). */
export interface Talk {
  stop: () => void
}

/**
 * Starts talking through `cameraId`. `onPhase` gets `live` once the camera
 * accepted, then `ended` with a reason when it stops by itself (camera
 * refused, connection lost, microphone denied), or with none after `stop`.
 */
export function startTalking(cameraId: string, onPhase: (phase: TalkPhase, reason?: string) => void): Talk {
  let stopped = false
  let socket: WebSocket | null = null
  let stream: MediaStream | null = null
  let context: AudioContext | null = null
  talking.add(cameraId)
  changed()

  const cleanup = () => {
    stream?.getTracks().forEach((track) => track.stop())
    void context?.close().catch(() => {})
    if (socket && socket.readyState <= WebSocket.OPEN) socket.close(1000)
    if (talking.delete(cameraId)) changed()
  }
  const end = (reason?: string) => {
    if (stopped) return
    stopped = true
    cleanup()
    onPhase('ended', reason)
  }

  onPhase('connecting')
  void (async () => {
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      })
      if (stopped) return cleanup()
      context = new AudioContext()
      await context.audioWorklet.addModule(workletUrl)
      if (stopped) return cleanup()
      const source = context.createMediaStreamSource(stream)
      const node = new AudioWorkletNode(context, 'rustnvr-talk')
      socket = new WebSocket(talkUrl(cameraId))
      socket.binaryType = 'arraybuffer'
      const ws = socket
      node.port.onmessage = (e: MessageEvent<ArrayBuffer>) => {
        if (ws.readyState === WebSocket.OPEN) ws.send(e.data)
      }
      ws.onmessage = (e) => {
        if (typeof e.data !== 'string') return
        try {
          const msg = JSON.parse(e.data) as { type?: string }
          if (msg.type === 'ready') onPhase('live')
        } catch {
          // Not for us.
        }
      }
      ws.onclose = (e) => end(e.reason || (stopped ? undefined : 'closed'))
      ws.onerror = () => end('closed')
      source.connect(node)
      // Silent output; connected so that every browser runs the worklet.
      node.connect(context.destination)
    } catch (e) {
      const name = e instanceof DOMException ? e.name : ''
      end(name === 'NotAllowedError' || name === 'SecurityError' ? 'microphone-denied' : name === 'NotFoundError' ? 'no-microphone' : String(e))
    }
  })()

  return { stop: () => end() }
}
