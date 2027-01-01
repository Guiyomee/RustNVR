import type { ReactNode } from 'react'
import { useLocation } from '../../lib/router'
import { isActive, NAV_ITEMS } from '../layout/nav'

export function Card({ children, className = '' }: { children: ReactNode; className?: string }) {
  return <section className={`card ${className}`}>{children}</section>
}

export function CardHeader({ title, icon, actions, subtitle }: { title: string; icon?: ReactNode; actions?: ReactNode; subtitle?: ReactNode }) {
  return (
    <header className="flex min-h-12 flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b border-line px-4 py-2.5">
      <div className="flex min-w-0 flex-1 basis-40 items-center gap-2.5">
        {icon && <span className="flex shrink-0 text-muted">{icon}</span>}
        <div className="min-w-0">
          <h2 className="truncate text-sm font-semibold">{title}</h2>
          {subtitle && <p className="truncate text-xs text-muted">{subtitle}</p>}
        </div>
      </div>
      {actions && <div className="ml-auto flex max-w-full flex-wrap items-center justify-end gap-1">{actions}</div>}
    </header>
  )
}

/**
 * The head of every page: the icon of its menu entry, its title, one line
 * saying what it is for, and its main actions on the right (under the title
 * on narrow screens and windows).
 */
export function PageHeader({ title, description, actions }: { title: string; description?: ReactNode; actions?: ReactNode }) {
  const { path } = useLocation()
  const Icon = NAV_ITEMS.find((i) => isActive(i.to, path))?.icon
  return (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
      <div className="flex min-w-0 flex-1 basis-64 items-center gap-3">
        {Icon && (
          <span className="hidden size-10 shrink-0 items-center justify-center rounded-xl border border-accent/25 bg-accent/12 text-accent sm:flex" aria-hidden>
            <Icon className="size-5" strokeWidth={1.8} />
          </span>
        )}
        <div className="min-w-0">
          <h1 className="text-xl leading-tight font-semibold">{title}</h1>
          {description && <p className="mt-1 max-w-3xl text-sm text-muted">{description}</p>}
        </div>
      </div>
      {actions && <div className="flex max-w-full flex-wrap items-center gap-2">{actions}</div>}
    </div>
  )
}

export function Badge({ children, tone = 'neutral' }: { children: ReactNode; tone?: 'neutral' | 'ok' | 'warn' | 'err' | 'info' | 'demo' }) {
  const tones = {
    neutral: 'bg-line/70 text-muted',
    ok: 'bg-ok/15 text-ok',
    warn: 'bg-warn/15 text-warn',
    err: 'bg-err/15 text-err',
    info: 'bg-info/15 text-info',
    demo: 'bg-warn text-bg-2',
  }
  return <span className={`inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[11px] leading-4 font-semibold tracking-wide uppercase ${tones[tone]}`}>{children}</span>
}

/** Key/value rows for technical details. */
export function InfoList({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className="divide-y divide-line">
      {items.map(([k, v]) => (
        <div key={k} className="flex items-baseline justify-between gap-4 py-2 text-sm">
          <dt className="text-muted">{k}</dt>
          <dd className="tabular min-w-0 truncate text-right">{v}</dd>
        </div>
      ))}
    </dl>
  )
}
