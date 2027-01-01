import { useEffect, useState } from 'react'
import { snapshotUrl } from '../../api/endpoints'
import { useCapability, useIsDemo } from '../../data/DataContext'
import { demoPicture } from '../../data/demo/fixtures'
import { useInView, usePageVisible } from '../../hooks/useUi'
import { t } from '../../lib/i18n'
import type { Camera } from '../../types/api'
import { CameraCard } from './CameraCard'
import { CameraPlayer } from './CameraPlayer'

/** A small picture of the camera refreshes this often (one JPEG, not video). */
const REFRESH_MS = 15_000

/** Current picture of a camera, refreshed while on screen: for cameras a phone may not decode live. */
function Picture({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const snapshots = useCapability('snapshots') === true
  const [ref, visible] = useInView<HTMLSpanElement>()
  const pageVisible = usePageVisible()
  const [stamp, setStamp] = useState(() => Date.now())
  const [failed, setFailed] = useState<number | null>(null)
  const online = camera.status === 'online'
  useEffect(() => {
    if (demo || !visible || !pageVisible || !online) return
    setStamp(Date.now())
    const timer = window.setInterval(() => setStamp(Date.now()), REFRESH_MS)
    return () => window.clearInterval(timer)
  }, [demo, visible, pageVisible, online])
  const src = demo ? demoPicture(camera.id) : snapshots && online && failed !== stamp ? `${snapshotUrl(camera.id, stamp)}&stream=sub` : null
  return (
    <span ref={ref} className="absolute inset-0 block">
      {src && <img src={src} alt="" decoding="async" className="h-full w-full object-cover" onError={() => setFailed(stamp)} />}
    </span>
  )
}

/**
 * Small tile of a camera (phone grid, Cameras page). Live from its H.264 sub stream: the server only
 * passes it on, while each still picture makes it decode the stream with a
 * new FFmpeg. Anything else (H.265, no sub stream) stays a still picture.
 */
export function CameraPreview({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const live = useCapability('live_video') === true
  const [ref, visible] = useInView<HTMLSpanElement>()
  if (demo || !live || !camera.has_sub_stream || camera.codec !== 'h264') return <Picture camera={camera} />
  return (
    <span ref={ref} className="@container pointer-events-none absolute inset-0 block">
      {camera.status === 'online' && <CameraPlayer camera={camera} active={visible} stream="sub" />}
    </span>
  )
}

/**
 * The cameras on a phone: one large in live view, the others small
 * under it; touching one puts it large. Without a choice, the
 * large one is the first camera in motion, else the first online.
 */
export function PhoneCameras({ cameras, heard = [], onToggleSound }: { cameras: Camera[]; heard?: string[]; onToggleSound?: (id: string) => void }) {
  const [picked, setPicked] = useState<string | null>(null)
  const large = cameras.find((c) => c.id === picked) ?? cameras.find((c) => c.motion.active) ?? cameras.find((c) => c.status === 'online') ?? cameras[0]
  if (!large) return null
  const others = cameras.filter((c) => c.id !== large.id)
  return (
    <div className="flex flex-col gap-3">
      <CameraCard camera={large} heard={heard.includes(large.id)} onToggleSound={onToggleSound} />
      {others.length > 0 && (
        <ul className="grid grid-cols-3 gap-2">
          {others.map((c) => (
            <li key={c.id}>
              <button type="button" onClick={() => setPicked(c.id)} aria-label={t('phoneCameras.showNameLarge', { name: c.name })} className="flex w-full flex-col gap-1 text-left">
                <span className={`relative block aspect-video w-full overflow-hidden rounded-lg bg-black ${c.motion.active ? 'ring-2 ring-motion' : ''}`}>
                  <CameraPreview camera={c} />
                  {c.status !== 'online' && <span className="absolute inset-0 flex items-center justify-center bg-black/60 text-[10px] text-white/80">{c.status === 'paused' ? t('common.paused') : c.status === 'connecting' ? t('common.connecting') : t('phoneCameras.offline')}</span>}
                </span>
                <span className="truncate text-xs">{c.name}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
