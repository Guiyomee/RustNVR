import { PanelLeftClose, PanelLeftOpen, X } from 'lucide-react'
import { Link, useLocation } from '../../lib/router'
import { useIsDemo } from '../../data/DataContext'
import { Badge } from '../ui/Card'
import { IconButton } from '../ui/Button'
import { Logo } from './Logo'
import { useIsViewer } from '../../auth/AuthGate'
import { isActive, NAV_GROUPS, navItems } from './nav'
import { t } from '../../lib/i18n'

interface Props {
  collapsed: boolean
  onToggleCollapsed: () => void
  /** Mobile drawer. */
  mobileOpen: boolean
  onCloseMobile: () => void
}

export function Sidebar({ collapsed, onToggleCollapsed, mobileOpen, onCloseMobile }: Props) {
  const { path } = useLocation()
  const demo = useIsDemo()
  const all = navItems(useIsViewer())
  // Settings and About at the bottom of the bar.
  const bottom = new Set<string>(['/settings', '/about'])
  const nav = (compact: boolean, onNavigate?: () => void) => {
    const item = (i: (typeof all)[number]) => <NavLink key={i.to} item={i} path={path} compact={compact} onNavigate={onNavigate} />
    return (
      <nav aria-label={t('sidebar.mainNavigation')} className="flex h-full flex-col gap-1 px-3">
        {NAV_GROUPS.map((g, n) => {
          const items = all.filter((i) => i.group === g.key && !bottom.has(i.to))
          if (items.length === 0) return null
          return (
            <div key={g.key} role="group" aria-label={g.label} className="flex flex-col gap-1">
              {compact ? (
                n > 0 && <div className="mx-auto my-2 h-px w-8 bg-line" aria-hidden />
              ) : (
                <p className={`px-3 pb-1 text-[11px] font-semibold tracking-wider text-muted/80 uppercase ${n > 0 ? 'pt-4' : 'pt-1'}`}>{g.label}</p>
              )}
              {items.map(item)}
            </div>
          )
        })}
        <div className="min-h-4 flex-1" />
        {all.filter((i) => bottom.has(i.to)).map(item)}
      </nav>
    )
  }

  return (
    <>
      {/* Desktop */}
      <aside className={`sticky top-0 hidden h-screen shrink-0 flex-col border-r border-line bg-bg-2 lg:flex ${collapsed ? 'w-[72px]' : 'w-60'}`}>
        <div className={`flex h-[72px] items-center ${collapsed ? 'justify-center' : 'px-5'}`}>
          <Logo compact={collapsed} />
        </div>
        {demo && !collapsed && (
          <div className="px-5 pb-3">
            <Badge tone="demo">{t('sidebar.demoMode')}</Badge>
          </div>
        )}
        <div className="flex-1 overflow-y-auto pt-2 pb-2">{nav(collapsed)}</div>
        <div className={`border-t border-line p-2 ${collapsed ? 'flex justify-center' : ''}`}>
          <IconButton
            label={collapsed ? t('sidebar.expandTheSidebar') : t('sidebar.collapseTheSidebar')}
            icon={collapsed ? <PanelLeftOpen className="size-4" /> : <PanelLeftClose className="size-4" />}
            onClick={onToggleCollapsed}
          />
        </div>
      </aside>

      {/* Mobile drawer */}
      {mobileOpen && (
        <div className="fixed inset-0 z-50 lg:hidden" role="dialog" aria-modal="true" aria-label={t('sidebar.menu')}>
          <button type="button" aria-label={t('sidebar.closeTheMenu')} className="absolute inset-0 bg-black/60" onClick={onCloseMobile} />
          <aside className="relative flex h-full w-72 max-w-[85vw] flex-col border-r border-line bg-bg-2">
            <div className="flex h-16 items-center justify-between px-5">
              <Logo />
              <IconButton label={t('sidebar.closeTheMenu')} icon={<X className="size-4" />} onClick={onCloseMobile} />
            </div>
            {demo && (
              <div className="px-5 pb-3">
                <Badge tone="demo">{t('sidebar.demoMode')}</Badge>
              </div>
            )}
            <div className="flex-1 overflow-y-auto pt-2">{nav(false, onCloseMobile)}</div>
          </aside>
        </div>
      )}
    </>
  )
}

/** One entry of the bar: an icon in a 48 px square (rail), or with its label. */
function NavLink({ item, path, compact, onNavigate }: { item: ReturnType<typeof navItems>[number]; path: string; compact: boolean; onNavigate?: () => void }) {
  const { to, label, icon: Icon } = item
  const active = isActive(to, path)
  return (
    <Link
      to={to}
      onClick={onNavigate}
      aria-current={active ? 'page' : undefined}
      aria-label={compact ? label : undefined}
      title={compact ? label : undefined}
      className={`flex items-center gap-3 rounded-xl text-sm font-medium transition-colors ${
        active ? 'bg-accent/15 text-accent' : 'text-muted hover:bg-card hover:text-fg'
      } ${compact ? 'mx-auto size-12 justify-center' : 'h-10 px-3'} relative`}
    >
      {/* The active page also gets a bar on the edge: not only a color. */}
      {active && <span className="absolute top-1/2 -left-3 h-5 w-[3px] -translate-y-1/2 rounded-full bg-accent" aria-hidden />}
      <Icon className="size-[22px] shrink-0" strokeWidth={1.8} aria-hidden />
      {!compact && <span className="truncate">{label}</span>}
    </Link>
  )
}
