import { LoaderCircle, TriangleAlert, Volume2, VolumeX } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { API_BASE, UNAUTHORIZED_EVENT } from '../../api/client'
import type { LiveStream } from '../../api/endpoints'
import { playLive, useLiveSound } from '../../hooks/useLiveSound'
import { t } from '../../lib/i18n'
import { useTalking } from '../../lib/talk'

type Status = { kind: 'connecting' } | { kind: 'playing' } | { kind: 'error'; message: string }

/**
 * Low-latency live view over WebRTC (WHEP): the browser sends its offer, the
 * server answers and sends H.264 over UDP (H.265 cameras go through the
 * H.264 conversion). Needs a direct UDP path to the server (local network).
 * `audio`: also ask for the sound, sent when it is Opus (G.711 cameras).
 */
export function WebrtcPlayer({ cameraId, stream, large = false, audio = false }: { cameraId: string; stream?: LiveStream; large?: boolean; audio?: boolean }) {
  const videoRef = useRef<HTMLVideoElement>(null)
  const [status, setStatus] = useState<Status>({ kind: 'connecting' })
  // Talking through this camera: its sound is cut (else the voice comes back).
  const talking = useTalking(cameraId)
  // Heard at once unless turned off last time (kept in this browser).
  const { heard, toggle, refused } = useLiveSound(videoRef, talking)

  useEffect(() => {
    const video = videoRef.current
    if (!video) return
    if (typeof RTCPeerConnection === 'undefined') {
      setStatus({ kind: 'error', message: t('webrtcPlayer.thisBrowserDoesNotSupport') })
      return
    }
    let closed = false
    const pc = new RTCPeerConnection()
    pc.addTransceiver('video', { direction: 'recvonly' })
    if (audio) pc.addTransceiver('audio', { direction: 'recvonly' })
    // WHEP can signal audio and video in separate streams. Keep both tracks
    // on one playback stream regardless of arrival order or missing MSIDs.
    const playback = new MediaStream()
    video.srcObject = playback
    pc.ontrack = (e) => {
      if (closed) return
      playback.addTrack(e.track)
      playLive(video, refused)
    }
    pc.oniceconnectionstatechange = () => {
      if (closed) return
      if (pc.iceConnectionState === 'failed') {
        setStatus({ kind: 'error', message: t('webrtcPlayer.webRTCConnectionFailedNoDirect') })
      }
    }
    // Without any connection after a while, explain instead of spinning.
    const timer = window.setTimeout(() => {
      if (!closed && pc.iceConnectionState !== 'connected' && pc.iceConnectionState !== 'completed') {
        setStatus({ kind: 'error', message: t('webrtcPlayer.webRTCConnectionTooSlowThe') })
      }
    }, 15_000)
    void (async () => {
      try {
        await pc.setLocalDescription(await pc.createOffer())
        // Non-trickle WHEP: wait for the candidates (bounded).
        await new Promise<void>((resolve) => {
          if (pc.iceGatheringState === 'complete') return resolve()
          pc.onicegatheringstatechange = () => pc.iceGatheringState === 'complete' && resolve()
          window.setTimeout(resolve, 2_000)
        })
        const q = stream ? `?stream=${stream}` : ''
        const res = await fetch(`${API_BASE}/cameras/${encodeURIComponent(cameraId)}/live/webrtc${q}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/sdp' },
          body: pc.localDescription?.sdp ?? '',
          credentials: 'same-origin',
        })
        const body = await res.text()
        if (res.status === 401) window.dispatchEvent(new Event(UNAUTHORIZED_EVENT))
        if (res.status !== 201) {
          let message = t('webrtcPlayer.errorStatus', { status: res.status })
          try {
            message = (JSON.parse(body) as { error: { message: string } }).error.message
          } catch {
            // keep the generic message
          }
          throw new Error(message)
        }
        if (closed) return
        await pc.setRemoteDescription({ type: 'answer', sdp: body })
      } catch (e) {
        if (!closed) setStatus({ kind: 'error', message: e instanceof Error ? e.message : String(e) })
      }
    })()
    return () => {
      closed = true
      window.clearTimeout(timer)
      pc.ontrack = null
      if (video.srcObject === playback) video.srcObject = null
      pc.close()
    }
  }, [cameraId, stream, audio, refused])

  return (
    <div className="relative h-full w-full bg-black">
      <video
        ref={videoRef}
        muted
        autoPlay
        playsInline
        className="h-full w-full object-contain"
        onPlaying={() => setStatus({ kind: 'playing' })}
      />
      <span className="pointer-events-none absolute top-2 right-2 rounded bg-black/60 px-1.5 py-0.5 text-[10px] font-semibold text-ok">WEBRTC</span>
      {status.kind === 'playing' && audio && (
        <button
          type="button"
          data-live-sound
          onClick={toggle}
          aria-label={heard ? t('webrtcPlayer.muteLiveSound') : t('webrtcPlayer.turnLiveSoundOn')}
          title={heard ? t('common.mute') : t('webrtcPlayer.turnSoundOn')}
          className="absolute right-2 bottom-2 rounded bg-black/60 p-1.5 text-white hover:bg-black/80"
        >
          {heard ? <Volume2 className="size-4" /> : <VolumeX className="size-4" />}
        </button>
      )}
      {status.kind === 'connecting' && (
        <div className="absolute inset-0 flex items-center justify-center text-muted">
          <LoaderCircle className={`${large ? 'size-8' : 'size-5'} animate-spin`} aria-label={t('webrtcPlayer.webRTCConnection')} />
        </div>
      )}
      {status.kind === 'error' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 p-4 text-center text-sm text-muted">
          <TriangleAlert className="size-5 text-warn" aria-hidden />
          {status.message}
        </div>
      )}
    </div>
  )
}
