import { Square, Volume2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { getSounds, playSound, stopSound } from '../../api/endpoints'
import { useAsync } from '../../hooks/useAsync'
import { soundLength, soundName } from '../../lib/sounds'
import type { Camera, Sound } from '../../types/api'
import { Button } from '../ui/Button'
import { Popover } from '../ui/Popover'
import { t } from '../../lib/i18n'

/**
 * « Message » under the live view, next to « Parler »: plays a sound of
 * Paramètres → Sons through the camera's loudspeaker. Shown only with
 * « Parler » (a loudspeaker RustNVR can use).
 */
export function SoundMenu({ camera, disabledReason }: { camera: Camera; disabledReason: string | null }) {
  // Read again at each opening: sounds may have been added meanwhile.
  const [opens, setOpens] = useState(0)
  const library = useAsync(() => (opens > 0 ? getSounds() : Promise.resolve(null)), [opens])
  const [playing, setPlaying] = useState<Sound | null>(null)
  const [starting, setStarting] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const timer = useRef<number | null>(null)

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current)
    },
    [],
  )

  const play = async (sound: Sound) => {
    setError(null)
    setStarting(sound.id)
    try {
      const played = await playSound(camera.id, sound.id)
      setPlaying(sound)
      if (timer.current !== null) window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setPlaying(null), played.duration_ms + 500)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setStarting(null)
    }
  }

  const stop = async () => {
    if (timer.current !== null) window.clearTimeout(timer.current)
    setPlaying(null)
    try {
      await stopSound(camera.id)
    } catch (e) {
      setError(describeError(e))
    }
  }

  if (playing) {
    return (
      <Button size="sm" variant="danger" className="animate-pulse" icon={<Square className="size-3.5" />} onClick={() => void stop()}>
        {t('sounds.playingClickToStop', { name: soundName(playing) })}
      </Button>
    )
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Popover
        align="right"
        onOpen={() => setOpens((n) => n + 1)}
        trigger={(_open, toggle) => (
          <Button size="sm" icon={<Volume2 className="size-3.5" />} disabledReason={disabledReason} title={t('sounds.messageHelp')} onClick={toggle}>
            {t('sounds.message')}
          </Button>
        )}
      >
        <div className="max-h-72 overflow-y-auto p-1.5 text-sm">
          {!library.data && !library.error && <p className="px-2 py-1.5 text-muted">{t('common.loading')}</p>}
          {library.error != null && <p className="px-2 py-1.5 text-err">{describeError(library.error)}</p>}
          {library.data?.sounds.map((sound) => (
            <button
              key={sound.id}
              type="button"
              disabled={starting !== null}
              title={starting !== null ? t('talk.connecting') : undefined}
              className="flex w-full items-center justify-between gap-3 rounded-md px-2 py-1.5 text-left hover:bg-line/60 disabled:cursor-wait disabled:opacity-60"
              onClick={() => void play(sound)}
            >
              <span className="truncate">{soundName(sound)}</span>
              <span className="shrink-0 text-xs text-muted">{starting === sound.id ? t('talk.connecting') : soundLength(sound.duration_ms)}</span>
            </button>
          ))}
          <p className="border-t border-line px-2 pt-1.5 text-xs text-muted">{t('sounds.manageInSettings')}</p>
        </div>
      </Popover>
      {error && <span className="text-xs text-err">{error}</span>}
    </div>
  )
}
