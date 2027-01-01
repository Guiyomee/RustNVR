import { Video } from 'lucide-react'
import { NAV_ITEMS } from '../layout/nav'

/** The icon of a page, in the look of the interface's menu; a camera has that of « Cameras ». */
export function AppTile({ app, size }: { app: string; size: 'sm' | 'lg' }) {
  const Icon = NAV_ITEMS.find((i) => i.to === app)?.icon ?? Video
  return size === 'sm' ? (
    <Icon className="size-4 shrink-0 text-accent" strokeWidth={1.8} aria-hidden />
  ) : (
    <span className="flex size-14 items-center justify-center rounded-2xl border border-line bg-card text-accent shadow-lg shadow-black/20 transition-colors group-hover:border-accent/60 group-hover:bg-line">
      <Icon className="size-7" strokeWidth={1.6} aria-hidden />
    </span>
  )
}
