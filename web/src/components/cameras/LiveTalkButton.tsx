import { Mic, MicOff } from 'lucide-react'
import { useState } from 'react'
import { useCameraTalk } from '../../hooks/useCameraTalk'
import { t } from '../../lib/i18n'

/**
 * « Parler » over the picture of a large live view (also full screen): one
 * click opens the microphone, the next one closes it. Nothing for a camera
 * without a loudspeaker, or an account that may not talk.
 */
export function LiveTalkButton({ cameraId }: { cameraId: string }) {
  const { info, phase, error, blocked, toggle } = useCameraTalk(cameraId)
  const [explained, setExplained] = useState(false)
  if (!info?.available || !info.allowed) return null

  const on = phase !== null
  // A finger has no tooltip: a click says why one cannot talk.
  const note = on ? null : blocked !== null ? (explained ? blocked : null) : error
  return (
    // Bottom left, away from the sound button.
    <div className="pointer-events-none absolute bottom-8 left-3 flex max-w-[calc(100%-5.5rem)] flex-col items-start gap-1.5">
      {note !== null && (
        <p role="status" className="rounded bg-black/75 px-2 py-1 text-xs text-white">
          {note}
        </p>
      )}
      <button
        type="button"
        // The player often sits in a clickable tile (wall): the button must
        // not also close it.
        onClick={(e) => {
          e.stopPropagation()
          if (blocked !== null && !on) setExplained(!explained)
          else toggle()
        }}
        onKeyDown={(e) => e.stopPropagation()}
        aria-pressed={on}
        aria-disabled={blocked !== null && !on}
        title={blocked !== null && !on ? blocked : t('talk.help', { codec: info.codec ?? 'G.711' })}
        className={`pointer-events-auto flex max-w-full items-center gap-2 rounded-lg p-2.5 text-sm font-medium text-white ${on ? 'bg-err hover:brightness-110' : 'bg-black/60 hover:bg-black/80'} ${phase === 'live' ? 'animate-pulse' : ''} ${blocked !== null && !on ? 'opacity-60' : ''}`}
      >
        {on ? <MicOff className="size-6 shrink-0" aria-hidden /> : <Mic className="size-6 shrink-0" aria-hidden />}
        <span className="truncate">{phase === 'connecting' ? t('talk.connecting') : phase === 'live' ? t('talk.talkingClickToStop') : t('talk.talk')}</span>
      </button>
    </div>
  )
}
