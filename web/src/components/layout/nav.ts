import { CirclePlay, FastForward, Film, HardDrive, Images, Info, LayoutDashboard, MonitorPlay, ScanFace, Settings, Activity, Video } from 'lucide-react'
import { t } from '../../lib/i18n'

export const NAV_ITEMS = [
  { to: '/', label: t('common.overview'), icon: LayoutDashboard },
  { to: '/cameras', label: t('common.cameras'), icon: Video },
  { to: '/events', label: t('common.events'), icon: Activity },
  { to: '/images', label: t('common.pictures'), icon: Images },
  { to: '/visages', label: t('faces.title'), icon: ScanFace },
  { to: '/videos', label: t('common.videos'), icon: Film },
  { to: '/timelapses', label: t('nav.timeLapses'), icon: FastForward },
  { to: '/playback', label: t('common.playback'), icon: CirclePlay },
  { to: '/mur', label: t('nav.videoWall'), icon: MonitorPlay },
  { to: '/storage', label: t('common.storage'), icon: HardDrive },
  { to: '/settings', label: t('nav.settings'), icon: Settings },
  { to: '/about', label: t('nav.about'), icon: Info },
] as const

/** Pages of the administrators: a viewer cannot change anything there. */
const ADMIN_PAGES: readonly string[] = ['/cameras', '/storage', '/visages']

/** True for a page a viewer account has no use of (the detail of a camera stays). */
export function adminPage(path: string): boolean {
  return ADMIN_PAGES.includes(path)
}

/** The menu of an account. */
export function navItems(viewer: boolean) {
  return viewer ? NAV_ITEMS.filter((item) => !adminPage(item.to)) : NAV_ITEMS
}

export function isActive(itemTo: string, path: string): boolean {
  return itemTo === '/' ? path === '/' : path === itemTo || path.startsWith(`${itemTo}/`)
}
