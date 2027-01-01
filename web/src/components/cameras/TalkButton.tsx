import { Mic, MicOff, Speaker } from 'lucide-react'
import { useCameraTalk } from '../../hooks/useCameraTalk'
import type { Camera } from '../../types/api'
import { Button } from '../ui/Button'
import { Card, CardHeader } from '../ui/Card'
import { SayBox } from './SayBox'
import { SoundMenu } from './SoundMenu'
import { t } from '../../lib/i18n'

/**
 * The « Haut-parleur » card next to the live view: « Parler » (one click
 * opens the microphone and sends the voice at once, until the next click)
 * « Message » (pre-recorded sounds) and « Dire » (text to speech, once
 * installed). Shown only when the camera has a
 * loudspeaker RustNVR can use.
 */
export function TalkButton({ camera }: { camera: Camera }) {
  const { info, phase, error, blocked, toggle } = useCameraTalk(camera.id)
  if (!info?.available) return null

  const on = phase !== null
  return (
    <Card>
      <CardHeader title={t('talk.loudspeaker')} icon={<Speaker className="size-4" />} subtitle={info.codec ?? undefined} />
      <div className="space-y-2 px-4 py-3">
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant={on ? 'danger' : 'secondary'}
            icon={on ? <MicOff className="size-3.5" /> : <Mic className="size-3.5" />}
            disabledReason={blocked}
            title={t('talk.help', { codec: info.codec ?? 'G.711' })}
            aria-pressed={on}
            className={phase === 'live' ? 'animate-pulse' : ''}
            onClick={toggle}
          >
            {phase === 'connecting' ? t('talk.connecting') : phase === 'live' ? t('talk.talkingClickToStop') : t('talk.talk')}
          </Button>
          <SoundMenu camera={camera} disabledReason={!info.allowed ? t('talk.notAllowed') : on ? t('sounds.stopTalkingFirst') : null} />
        </div>
        {!on && !error && <p className="text-xs text-muted">{t('talk.clickToTalk')}</p>}
        {error && <p className="text-xs text-err">{error}</p>}
        <SayBox camera={camera.id} disabledReason={!info.allowed ? t('talk.notAllowed') : on ? t('sounds.stopTalkingFirst') : null} />
      </div>
    </Card>
  )
}
