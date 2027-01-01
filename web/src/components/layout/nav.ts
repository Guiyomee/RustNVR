import { Activity, DatabaseBackup, Film, HardDrive, Images, Info, LayoutGrid, MonitorPlay, ScanFace, Settings, Sparkles, FastForward, Video } from 'lucide-react'
import { t } from '../../lib/i18n'

export const NAV_ITEMS = [
  // Surveillance: what the cameras see and kept. Live and Playback are the
  // two tabs of the control center (see ControlTabs).
  { to: '/', label: t('nav.controlCenter'), icon: MonitorPlay, group: 'watch' },
  { to: '/cameras', label: t('common.cameras'), icon: Video, group: 'watch' },
  { to: '/events', label: t('common.events'), icon: Activity, group: 'watch' },
  { to: '/images', label: t('common.pictures'), icon: Images, group: 'watch' },
  { to: '/videos', label: t('common.videos'), icon: Film, group: 'watch' },
  { to: '/timelapses', label: t('nav.timeLapses'), icon: FastForward, group: 'watch' },
  // System: where it is kept and how the NVR runs.
  { to: '/storage', label: t('common.storage'), icon: HardDrive, group: 'system' },
  { to: '/backup', label: t('settings.backup'), icon: DatabaseBackup, group: 'system' },
  { to: '/ai', label: t('nav.ai'), icon: Sparkles, group: 'system' },
  { to: '/visages', label: t('faces.title'), icon: ScanFace, group: 'system' },
  { to: '/settings', label: t('nav.settings'), icon: Settings, group: 'system' },
  { to: '/about', label: t('nav.about'), icon: Info, group: 'system' },
] as const

/** The groups of the menu, in their order, with their title. */
export const NAV_GROUPS = [
  { key: 'watch', label: t('nav.groupWatch') },
  { key: 'system', label: t('nav.groupSystem') },
] as const

/** Pages that have no entry in the menu but a window of their own on the desktop. */
const OTHER_PAGES = [{ to: '/mur', label: t('nav.videoWall'), icon: LayoutGrid }] as const

/** The menu entry, or the page, whose window is `app` (desktop titles and icons). */
export function pageEntry(app: string) {
  return [...NAV_ITEMS, ...OTHER_PAGES].find((i) => i.to === app)
}

/** Pages of the administrators: a viewer cannot change anything there. */
const ADMIN_PAGES: readonly string[] = ['/cameras', '/storage', '/backup', '/ai', '/visages']

/** True for a page a viewer account has no use of (the detail of a camera stays). */
export function adminPage(path: string): boolean {
  return ADMIN_PAGES.includes(path)
}

/** The menu of an account. */
export function navItems(viewer: boolean) {
  return viewer ? NAV_ITEMS.filter((item) => !adminPage(item.to)) : NAV_ITEMS
}

/** Pages shown under an entry of the menu besides its own (the control center's Playback tab). */
const UNDER: Record<string, readonly string[]> = { '/': ['/playback'] }

export function isActive(itemTo: string, path: string): boolean {
  if (UNDER[itemTo]?.some((p) => path === p || path.startsWith(`${p}/`))) return true
  return itemTo === '/' ? path === '/' : path === itemTo || path.startsWith(`${itemTo}/`)
}
