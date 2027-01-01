import { CircleAlert, CircleCheck, TriangleAlert, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useData, useLive } from '../../data/DataContext'
import type { Notification } from '../../state/liveStore'
import { t } from '../../lib/i18n'

/** How long a message stays on the screen; the bell keeps it afterwards. */
const TOAST_MS = 5000
/** At most this many at once: the newest ones. */
const MAX_TOASTS = 3

const LOOK: Record<Notification['level'], { icon: typeof CircleCheck; color: string }> = {
  info: { icon: CircleCheck, color: 'text-ok' },
  warning: { icon: TriangleAlert, color: 'text-warn' },
  error: { icon: CircleAlert, color: 'text-err' },
}

/**
 * What the interface says (saved, deleted, stream lost…) shown for a few
 * seconds in a corner of the screen, besides the list of the bell. Only the
 * messages that come after the page opened.
 */
export function Toaster({ className = 'bottom-20 lg:bottom-5' }: { className?: string }) {
  const { source } = useData()
  const list = useLive((s) => s.notifications)
  const last = useRef(source.store.getState().notifications[0]?.id ?? 0)
  const [toasts, setToasts] = useState<Notification[]>([])
  useEffect(() => {
    const fresh = list.filter((n) => n.id > last.current)
    if (fresh.length === 0) return
    last.current = fresh[0]?.id ?? last.current
    setToasts((prev) => [...fresh, ...prev].slice(0, MAX_TOASTS))
  }, [list])
  const remove = (id: number) => setToasts((prev) => prev.filter((n) => n.id !== id))
  return (
    <div className={`pointer-events-none fixed right-4 z-[9999] flex w-[min(24rem,calc(100vw-2rem))] flex-col-reverse gap-2 ${className}`}>
      {toasts.map((n) => (
        <Toast key={n.id} n={n} onDone={() => remove(n.id)} />
      ))}
    </div>
  )
}

function Toast({ n, onDone }: { n: Notification; onDone: () => void }) {
  const done = useRef(onDone)
  done.current = onDone
  useEffect(() => {
    const timer = window.setTimeout(() => done.current(), TOAST_MS)
    return () => window.clearTimeout(timer)
  }, [])
  const { icon: Icon, color } = LOOK[n.level]
  return (
    <div
      role={n.level === 'error' ? 'alert' : 'status'}
      className="pointer-events-auto flex items-start gap-3 rounded-lg border border-line bg-card px-3.5 py-3 text-sm shadow-[var(--shadow-pop)] [animation:toast-in_160ms_ease-out]"
    >
      <Icon className={`mt-0.5 size-4 shrink-0 ${color}`} aria-hidden />
      <p className="min-w-0 flex-1 break-words">{n.message}</p>
      <button type="button" aria-label={t('common.close')} title={t('common.close')} onClick={onDone} className="-m-1 shrink-0 rounded p-1 text-muted hover:bg-line/60 hover:text-fg">
        <X className="size-3.5" aria-hidden />
      </button>
    </div>
  )
}
