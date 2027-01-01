import { CirclePlay, LayoutGrid, Radio } from 'lucide-react'
import type { ReactNode } from 'react'
import { useLive } from '../../data/DataContext'
import { t } from '../../lib/i18n'
import { Link } from '../../lib/router'

const TAB = 'inline-flex h-8 items-center gap-1.5 rounded px-3 text-[13px] font-medium transition-colors'

/**
 * Title of the control center and its two tabs: « Direct » (`/`, the grid
 * and the large view of a camera) and « Lecture » (`/playback`). Links, so
 * that each tab keeps its address (bookmarks, Home Assistant links).
 * `camera` carries the camera of the large view over to Playback, and back
 * to Direct when it has a live view (not off, not a copy received from
 * another RustNVR). The wall is a button, an icon alone on a phone.
 */
export function ControlTabs({ current, camera, actions }: { current: 'live' | 'playback'; camera?: string | null; actions?: ReactNode }) {
  const playback = camera ? `/playback?camera=${encodeURIComponent(camera)}` : '/playback'
  const liveCamera = useLive((s) => (camera ? s.cameras.some((c) => c.id === camera && c.enabled && !c.received_from) : false))
  const live = camera && liveCamera ? `/?camera=${encodeURIComponent(camera)}` : '/'
  const tab = (to: string, key: 'live' | 'playback', icon: ReactNode, label: string) => (
    <Link to={to} aria-current={current === key ? 'page' : undefined} className={`${TAB} ${current === key ? 'bg-card text-fg shadow-sm' : 'text-muted hover:text-fg'}`}>
      {icon}
      {label}
    </Link>
  )
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
      <h1 className="text-xl font-semibold tracking-tight">{t('nav.controlCenter')}</h1>
      <nav aria-label={t('control.views')} className="inline-flex rounded-md border border-line bg-bg-2 p-0.5">
        {tab(live, 'live', <Radio className="size-3.5" aria-hidden />, t('control.live'))}
        {tab(playback, 'playback', <CirclePlay className="size-3.5" aria-hidden />, t('common.playback'))}
      </nav>
      {actions}
      <Link
        to="/mur"
        title={t('control.wallHelp')}
        aria-label={t('control.fullScreenWall')}
        className="inline-flex h-8 items-center gap-2 rounded-lg border border-line px-2 text-[13px] font-medium text-muted hover:text-fg sm:px-3"
      >
        <LayoutGrid className="size-4" aria-hidden />
        <span className="hidden sm:inline">{t('control.fullScreenWall')}</span>
      </Link>
    </div>
  )
}
