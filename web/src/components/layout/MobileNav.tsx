import { Activity, CirclePlay, Ellipsis, MonitorPlay } from 'lucide-react'
import { t } from '../../lib/i18n'
import { Link, useLocation } from '../../lib/router'
import { isActive, NAV_ITEMS } from './nav'

/** The four entries of the phone bar (the control center's two tabs first); « Plus » opens the full menu. */
const MAIN = [
  { to: '/', label: t('control.live'), icon: MonitorPlay },
  { to: '/playback', label: t('common.playback'), icon: CirclePlay },
  { to: '/events', label: t('common.events'), icon: Activity },
] as const

/** The phone bar lights Live only on its own page (the menu's entry also covers Playback). */
const lit = (to: string, path: string) => (to === '/' ? path === '/' : isActive(to, path))

const ENTRY = 'relative flex min-w-0 flex-col items-center gap-1 rounded-lg py-1.5 text-[11px] font-medium transition-colors active:bg-line/50'
/** The bar over the lit entry: not only a color. */
const MARK = <span className="absolute -top-1.5 h-0.5 w-8 rounded-full bg-accent" aria-hidden />

/** Navigation bar at the bottom of the screen, on phones and small tablets (below `lg`). */
export function MobileNav({ onMore }: { onMore: () => void }) {
  const { path } = useLocation()
  // « Plus » is lit on the pages it leads to (Cameras, Images, Settings…).
  const elsewhere = !MAIN.some((m) => lit(m.to, path)) && NAV_ITEMS.some((n) => isActive(n.to, path))
  return (
    <nav aria-label={t('mobileNav.navigation')} className="fixed inset-x-0 bottom-0 z-40 grid grid-cols-4 border-t border-line bg-bg-2/95 px-2 pt-1.5 pb-[max(0.5rem,env(safe-area-inset-bottom))] backdrop-blur lg:hidden">
      {MAIN.map(({ to, label, icon: Icon }) => {
        const active = lit(to, path)
        return (
          <Link key={to} to={to} aria-current={active ? 'page' : undefined} className={`${ENTRY} ${active ? 'text-accent' : 'text-muted'}`}>
            {active && MARK}
            <Icon className="size-[22px]" strokeWidth={1.8} aria-hidden />
            {label}
          </Link>
        )
      })}
      <button type="button" onClick={onMore} className={`${ENTRY} ${elsewhere ? 'text-accent' : 'text-muted'}`}>
        {elsewhere && MARK}
        <Ellipsis className="size-[22px]" strokeWidth={1.8} aria-hidden />
        {t('mobileNav.more')}
      </button>
    </nav>
  )
}
