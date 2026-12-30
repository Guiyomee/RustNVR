import { Mic, MicOff, Speaker } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { getTalk } from '../../api/endpoints'
import { useCapability } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { startTalking, type Talk, type TalkPhase } from '../../lib/talk'
import type { Camera } from '../../types/api'
import { Button } from '../ui/Button'
import { Card, CardHeader } from '../ui/Card'
import { SayBox } from './SayBox'
import { SoundMenu } from './SoundMenu'
import { t } from '../../lib/i18n'

/** Text of a reason given by `startTalking` when the talk stopped by itself. */
function reasonText(reason: string): string {
  if (reason === 'microphone-denied') return t('talk.microphoneDenied')
  if (reason === 'no-microphone') return t('talk.noMicrophone')
  if (reason === 'closed') return t('talk.connectionClosed')
  return t('talk.stoppedBecause', { reason })
}

/**
 * The « Haut-parleur » card next to the live view: « Parler » (one click
 * opens the microphone and sends the voice at once, until the next click)
 * « Message » (pre-recorded sounds) and « Dire » (text to speech, once
 * installed). Shown only when the camera has a
 * loudspeaker RustNVR can use (ONVIF backchannel).
 */
export function TalkButton({ camera }: { camera: Camera }) {
  const capable = useCapability('talk') === true
  const state = useAsync(() => (capable ? getTalk(camera.id) : Promise.resolve(null)), [capable, camera.id])
  const [phase, setPhase] = useState<TalkPhase | null>(null)
  const [error, setError] = useState<string | null>(null)
  const talk = useRef<Talk | null>(null)

  // Leaving the page stops talking.
  useEffect(() => () => talk.current?.stop(), [])

  const info = state.data
  if (!capable || !info?.available) return null

  const start = () => {
    setError(null)
    talk.current = startTalking(camera.id, (next, reason) => {
      setPhase(next === 'ended' ? null : next)
      if (next === 'ended') {
        talk.current = null
        if (reason) setError(reasonText(reason))
      }
    })
  }
  const stop = () => {
    talk.current?.stop()
    talk.current = null
    setPhase(null)
  }
  // One click on, one click off (also Space and Enter: it is a button).
  const toggle = () => (talk.current ? stop() : start())

  const disabledReason = !window.isSecureContext
    ? t('talk.needsHttps')
    : !info.allowed
      ? t('talk.notAllowed')
      : info.busy && !talk.current
        ? t('talk.busy')
        : null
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
            disabledReason={disabledReason}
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
