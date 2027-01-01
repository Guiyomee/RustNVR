import { useEffect } from 'react'
import { getTalk } from '../api/endpoints'
import { useCapability } from '../data/DataContext'
import { t } from '../lib/i18n'
import { talkShown, toggleTalk, useTalkSession, type TalkSession } from '../lib/talk'
import type { TalkState } from '../types/api'
import { useAsync } from './useAsync'

/** Questions being asked: two buttons of one page ask the camera once. */
const asking = new Map<string, Promise<TalkState>>()

function askTalk(cameraId: string): Promise<TalkState> {
  const current = asking.get(cameraId)
  if (current) return current
  const next = getTalk(cameraId).finally(() => asking.delete(cameraId))
  asking.set(cameraId, next)
  return next
}

/** Text of a reason given by `startTalking` when the talk stopped by itself. */
function reasonText(reason: string): string {
  if (reason === 'microphone-denied') return t('talk.microphoneDenied')
  if (reason === 'no-microphone') return t('talk.noMicrophone')
  if (reason === 'closed') return t('talk.connectionClosed')
  return t('talk.stoppedBecause', { reason })
}

export interface CameraTalk {
  /** What the server says of the loudspeaker; null while unknown or without the feature. */
  info: TalkState | null
  /** null: not talking. */
  phase: TalkSession['phase']
  /** Why the last talk stopped by itself. */
  error: string | null
  /** Why one cannot talk now. */
  blocked: string | null
  /** One click on, one click off. */
  toggle: () => void
}

/**
 * Talking through a camera, for every button that does it: they share the
 * same talk, which stops when the last of them leaves the page.
 */
export function useCameraTalk(cameraId: string): CameraTalk {
  const capable = useCapability('talk') === true
  const state = useAsync(() => (capable ? askTalk(cameraId) : Promise.resolve(null)), [capable, cameraId])
  const { phase, reason } = useTalkSession(cameraId)
  useEffect(() => talkShown(cameraId), [cameraId])

  const info = capable ? state.data : null
  const blocked = !window.isSecureContext
    ? t('talk.needsHttps')
    : info && !info.allowed
      ? t('talk.notAllowed')
      : info?.busy && phase === null
        ? t('talk.busy')
        : null
  return { info, phase, error: reason === null ? null : reasonText(reason), blocked, toggle: () => toggleTalk(cameraId) }
}
