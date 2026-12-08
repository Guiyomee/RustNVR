import { CircleCheck, CircleDashed, CircleOff, LoaderCircle, CirclePause, CircleX } from 'lucide-react'
import type { CameraStatus } from '../../types/api'
import { t } from '../../lib/i18n'

export type Tone = 'ok' | 'warn' | 'err' | 'info' | 'neutral'

export const toneText: Record<Tone, string> = {
  ok: 'text-ok',
  warn: 'text-warn',
  err: 'text-err',
  info: 'text-info',
  neutral: 'text-muted',
}

export const cameraStatusInfo: Record<CameraStatus, { tone: Tone; label: string }> = {
  online: { tone: 'ok', label: t('En ligne', 'Online') },
  connecting: { tone: 'warn', label: t('Connexion…', 'Connecting…') },
  retrying: { tone: 'err', label: t('Hors ligne', 'Offline') },
  idle: { tone: 'neutral', label: t('En attente', 'Waiting') },
  stopped: { tone: 'neutral', label: t('Arrêtée', 'Stopped') },
  disabled: { tone: 'neutral', label: t('Désactivée', 'Off') },
  paused: { tone: 'warn', label: t('En pause', 'Paused') },
}

const icons: Record<CameraStatus, typeof CircleCheck> = {
  online: CircleCheck,
  connecting: LoaderCircle,
  retrying: CircleX,
  idle: CircleDashed,
  stopped: CirclePause,
  disabled: CircleOff,
  paused: CirclePause,
}

export function CameraStatusBadge({ status, demo = false }: { status: CameraStatus; demo?: boolean }) {
  const { tone, label } = cameraStatusInfo[status]
  const Icon = icons[status]
  return (
    <span className={`inline-flex items-center gap-1 text-xs font-medium ${toneText[tone]}`}>
      <Icon className={`size-3.5 ${status === 'connecting' ? 'animate-spin' : ''}`} aria-hidden />
      {label}
      {demo && <span className="text-muted">{t('(démo)', '(demo)')}</span>}
    </span>
  )
}
