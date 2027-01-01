import { LoaderCircle, MonitorX, Volume2, VolumeX } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { liveUrl, type LiveStream } from '../../api/endpoints'
import { playLive, useLiveSound } from '../../hooks/useLiveSound'
import { t } from '../../lib/i18n'
import { useTalking } from '../../lib/talk'

type Status =
  /** `refused`: the server never accepted the connection (a reverse proxy without WebSockets, usually). */
  | { kind: 'connecting'; refused?: boolean }
  | { kind: 'playing'; converted: boolean }
  | { kind: 'unsupported'; codec: string }
  | { kind: 'error'; message: string }

/** Seconds behind the newest buffered frame before jumping forward. */
const MAX_LATENCY_S = 1.5
/** Seconds of video kept behind the playhead. */
const KEEP_BEHIND_S = 10
/** Reconnect if nothing arrives for this long. */
const STALL_MS = 10_000
/** Pending fragments beyond which the browser is considered too slow. */
const MAX_QUEUE = 300
/** Video received with nothing more to play for this long: the sound is missing. */
const SILENT_TRACK_MS = 3_000

/**
 * What is heard of a live view that asked for sound: `heard`; `blocked`, the
 * browser cut it until the next click; `none`, there is nothing to hear (no
 * sound in this stream, or a sound this browser cannot play).
 */
export type LiveSoundState = 'heard' | 'blocked' | 'none'

/** Streams this browser could not decode, converted to H.264 from then on. */
const needsConversion = new Set<string>()

/**
 * The Media Source of this browser: the standard one, else Apple's
 * `ManagedMediaSource` (iPhone since iOS 17.1, which has no `MediaSource`),
 * else none. `managed` sources need `disableRemotePlayback` on the video,
 * or they never open.
 */
function mediaSource(): { Source: typeof MediaSource; managed: boolean } | null {
  if (typeof MediaSource !== 'undefined') return { Source: MediaSource, managed: false }
  const managed = (window as unknown as { ManagedMediaSource?: typeof MediaSource }).ManagedMediaSource
  return managed ? { Source: managed, managed: true } : null
}

function codecLabel(codec: string): string {
  if (codec.startsWith('hvc1') || codec.startsWith('hev1')) return 'H.265'
  if (codec.startsWith('avc1')) return 'H.264'
  return codec
}

/**
 * Live view through Media Source Extensions (Apple's Managed Media Source on
 * iPhone). The server sends an init message, an MP4 initialization segment
 * and one fragment per frame
 * (`/api/v1/cameras/{id}/live`). Mount it only while the camera is visible:
 * unmounting closes the connection and frees the decoder.
 *
 * If the browser cannot decode the camera codec (H.265 in Firefox) and the
 * server can convert (`canConvert`), the player asks for an H.264 conversion
 * and remembers that choice for this stream.
 */
export function LivePlayer({
  cameraId,
  stream,
  canConvert,
  large = false,
  audio = false,
  sound,
  startSound,
  onSound,
}: {
  cameraId: string
  stream?: LiveStream
  canConvert: boolean
  large?: boolean
  /** Ask for the camera's sound, heard at once unless the viewer turned it off last time. */
  audio?: boolean
  /** Sound chosen by the page (the grid of the control center): asked for and heard when true, no sound button of its own. */
  sound?: boolean
  /** Sound at the start, the viewer's choice not kept (the large view starts as its tile). */
  startSound?: boolean
  /** Told what is really heard while asking for sound (null otherwise, or not playing yet). Must be stable. */
  onSound?: (state: LiveSoundState | null) => void
}) {
  const videoRef = useRef<HTMLVideoElement>(null)
  const [status, setStatus] = useState<Status>({ kind: 'connecting' })
  const [hasAudio, setHasAudio] = useState(false)
  // Talking through this camera: its sound is cut (else the voice comes back).
  const talking = useTalking(cameraId)
  // Heard at once unless turned off last time (kept in this browser).
  const { heard, toggle, refused } = useLiveSound(videoRef, talking, sound, startSound)
  const playing = status.kind === 'playing'
  useEffect(() => {
    onSound?.(!audio || !playing ? null : !hasAudio ? 'none' : heard ? 'heard' : 'blocked')
  }, [onSound, audio, playing, hasAudio, heard])
  useEffect(() => () => onSound?.(null), [onSound])

  useEffect(() => {
    const video = videoRef.current
    if (!video) return
    const media = mediaSource()
    if (!media) {
      setStatus({ kind: 'error', message: t('livePlayer.thisBrowserDoesNotSupport') })
      return
    }
    const { Source } = media
    // A managed source does not open while AirPlay could take the video.
    if (media.managed) video.disableRemotePlayback = true
    let stopped = false
    const streamKey = `${cameraId}/${stream ?? 'default'}`
    let convert = needsConversion.has(streamKey)
    // Dropped if the browser cannot play this sound with this video, or if
    // the camera announces a sound it does not send.
    let withAudio = audio
    let ws: WebSocket | null = null
    let objectUrl = ''
    let retryTimer: number | undefined
    let delay = 1000
    let lastData = Date.now()
    // Connections closed before opening, in a row.
    let refusals = 0

    const teardown = () => {
      const socket = ws
      ws = null
      socket?.close()
      if (objectUrl) {
        video.removeAttribute('src')
        video.load()
        URL.revokeObjectURL(objectUrl)
        objectUrl = ''
      }
    }

    const scheduleReconnect = () => {
      teardown()
      if (stopped) return
      setStatus({ kind: 'connecting', refused: refusals >= 3 })
      retryTimer = window.setTimeout(connect, delay * (1 - Math.random() * 0.2))
      delay = Math.min(delay * 2, 15_000)
    }

    function connect() {
      const ms = new Source()
      objectUrl = URL.createObjectURL(ms)
      video!.src = objectUrl
      let sb: SourceBuffer | null = null
      const queue: ArrayBuffer[] = []
      let streamHasAudio = false
      let playableEnd = -1
      let stuckSince: number | null = null

      // The browser only plays what it has for both tracks: a camera that
      // announces a sound track and leaves it empty (some EZVIZ) would never
      // start, without any error. True once the pictures arrive for a while
      // and nothing more becomes playable.
      const soundIsMissing = () => {
        if (!streamHasAudio) return false
        const b = video!.buffered
        const end = b.length > 0 ? b.end(b.length - 1) : -1
        if (end !== playableEnd) {
          playableEnd = end
          stuckSince = null
          return false
        }
        stuckSince ??= Date.now()
        return Date.now() - stuckSince > SILENT_TRACK_MS
      }

      const followLiveEdge = () => {
        const b = video!.buffered
        if (b.length === 0) return
        const start = b.start(b.length - 1)
        const end = b.end(b.length - 1)
        if (end - video!.currentTime > MAX_LATENCY_S || video!.currentTime < start) {
          video!.currentTime = Math.max(start, end - 0.3)
        }
        if (video!.paused) playLive(video!, refused)
      }

      const pump = () => {
        if (!sb || sb.updating) return
        const next = queue.shift()
        if (next) {
          try {
            sb.appendBuffer(next)
          } catch {
            scheduleReconnect() // QuotaExceededError or a closed source
          }
          return
        }
        // Idle: drop what is far behind the playhead to bound memory.
        const b = video!.buffered
        if (b.length > 0 && video!.currentTime - b.start(0) > 3 * KEEP_BEHIND_S) {
          try {
            sb.remove(0, video!.currentTime - KEEP_BEHIND_S)
          } catch {
            // Removal is an optimisation; ignore failures.
          }
        }
      }

      ms.addEventListener(
        'sourceopen',
        () => {
          const socket = new WebSocket(liveUrl(cameraId, { stream, transcode: convert, audio: withAudio }))
          socket.binaryType = 'arraybuffer'
          ws = socket
          let opened = false
          socket.onopen = () => {
            opened = true
            refusals = 0
          }
          socket.onmessage = (ev: MessageEvent) => {
            lastData = Date.now()
            if (typeof ev.data === 'string') {
              type Init = { type?: string; codec?: string; codecs?: string; audio?: string | null }
              let msg: Init
              try {
                msg = JSON.parse(ev.data) as Init
              } catch {
                return
              }
              if (msg.type === 'init' && msg.codec) {
                const video = `video/mp4; codecs="${msg.codec}"`
                const mime = `video/mp4; codecs="${msg.codecs ?? msg.codec}"`
                if (Source.isTypeSupported(video) && !Source.isTypeSupported(mime)) {
                  // The video plays but not with this sound: go on without it.
                  teardown()
                  withAudio = false
                  connect()
                  return
                }
                streamHasAudio = Boolean(msg.audio)
                setHasAudio(streamHasAudio)
                if (!Source.isTypeSupported(mime)) {
                  teardown()
                  if (canConvert && !convert) {
                    // Ask the server for an H.264 conversion instead.
                    convert = true
                    needsConversion.add(streamKey)
                    setStatus({ kind: 'connecting' })
                    connect()
                  } else {
                    stopped = true
                    setStatus({ kind: 'unsupported', codec: msg.codec })
                  }
                  return
                }
                sb = ms.addSourceBuffer(mime)
                sb.mode = 'segments'
                sb.addEventListener('updateend', () => {
                  if (ws !== socket) return
                  if (soundIsMissing()) {
                    teardown()
                    withAudio = false
                    setStatus({ kind: 'connecting' })
                    connect()
                    return
                  }
                  followLiveEdge()
                  pump()
                })
              }
              return
            }
            queue.push(ev.data as ArrayBuffer)
            if (queue.length > MAX_QUEUE) scheduleReconnect()
            else pump()
          }
          socket.onclose = (ev: CloseEvent) => {
            if (ws !== socket) return
            if (ev.reason.startsWith('transcode:')) {
              // Conversion failure (e.g. FFmpeg missing): retrying will not help.
              stopped = true
              teardown()
              setStatus({ kind: 'error', message: t('livePlayer.h264ConversionFailedReason', { reason: ev.reason.slice('transcode:'.length).trim() }) })
              return
            }
            if (!opened) refusals += 1
            scheduleReconnect()
          }
        },
        { once: true },
      )
    }

    video.onplaying = () => {
      delay = 1000
      setStatus({ kind: 'playing', converted: convert })
    }
    connect()
    const watchdog = window.setInterval(() => {
      if (!stopped && ws && Date.now() - lastData > STALL_MS) scheduleReconnect()
    }, 2_000)

    return () => {
      stopped = true
      window.clearTimeout(retryTimer)
      window.clearInterval(watchdog)
      video.onplaying = null
      teardown()
    }
  }, [cameraId, stream, canConvert, audio, refused])

  return (
    <div className="relative h-full w-full bg-black">
      <video ref={videoRef} muted autoPlay playsInline className="h-full w-full object-contain" />
      {status.kind === 'playing' && hasAudio && sound === undefined && (
        <button
          type="button"
          // The player often sits in a clickable tile (wall, overview): the
          // sound button must not also open or close it.
          data-live-sound
          onClick={(e) => {
            e.stopPropagation()
            toggle()
          }}
          onKeyDown={(e) => e.stopPropagation()}
          aria-label={heard ? t('livePlayer.muteLiveSound') : t('livePlayer.turnLiveSoundOn')}
          title={heard ? t('common.mute') : t('livePlayer.turnSoundOn')}
          // About 44 px, easy to hit with a finger; above the wall's clock.
          className="absolute right-3 bottom-8 rounded-lg bg-black/60 p-2.5 text-white hover:bg-black/80"
        >
          {heard ? <Volume2 className="size-6" /> : <VolumeX className="size-6" />}
        </button>
      )}
      {/* No « Live » badge: an online camera is obviously live, and the top
          left corner belongs to the recording state (REC, motion). */}
      {status.kind === 'playing' && status.converted && (
        <div className="pointer-events-none absolute top-2 right-2 flex gap-1">
          {(
            <span
              className="rounded bg-black/60 px-1.5 py-0.5 text-[11px] text-fg/90"
              title={t('livePlayer.thisBrowserCannotDecodeThe')}
            >
              {t('livePlayer.convertedH264')}
            </span>
          )}
        </div>
      )}
      {status.kind !== 'playing' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-bg-2/80 p-4 text-center">
          {status.kind === 'connecting' ? (
            <>
              <LoaderCircle className={`${large ? 'size-8' : 'size-6'} animate-spin text-muted`} aria-hidden />
              <p className="text-sm text-muted @max-[12rem]:hidden">{t('livePlayer.connectingToTheLiveView')}</p>
              {status.refused && (
                <p className={`max-w-md text-xs text-warn @max-[12rem]:hidden ${large ? '' : 'line-clamp-3'}`}>
                  {t('livePlayer.theServerRefusesTheLive')}
                </p>
              )}
            </>
          ) : (
            <>
              <MonitorX className={`${large ? 'size-9' : 'size-7'} text-warn`} aria-hidden />
              <p className="text-sm font-medium @max-[12rem]:hidden">
                {status.kind === 'unsupported' ? t('livePlayer.thisBrowserCannotDecodeCodec', { codec: codecLabel(status.codec) }) : t('livePlayer.liveViewImpossible')}
              </p>
              <p className={`max-w-md text-xs text-muted @max-[12rem]:hidden ${large ? '' : 'line-clamp-3'}`}>
                {status.kind === 'unsupported'
                  ? t('livePlayer.codecCodecTurnOnServer', { codec: status.codec })
                  : status.message}
              </p>
            </>
          )}
        </div>
      )}
    </div>
  )
}
