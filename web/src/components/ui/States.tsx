import { TriangleAlert, Construction, Inbox, LoaderCircle, LockKeyhole, RefreshCw } from 'lucide-react'
import type { ReactNode } from 'react'
import { ApiError, UnavailableError, describeError } from '../../api/client'
import { Button } from './Button'
import { t } from '../../lib/i18n'

/** The one spinner of the interface, with what is loading. */
export function LoadingState({ label = t('common.loading'), compact = false }: { label?: string; compact?: boolean }) {
  return (
    <div role="status" aria-live="polite" className={`flex items-center justify-center gap-2 text-sm text-muted ${compact ? 'py-4' : 'py-12'}`}>
      <LoaderCircle className="size-4 animate-spin text-accent" aria-hidden />
      <span>{label}</span>
    </div>
  )
}

/** Grey blocks the size of what is coming, for lists and cards (no jump when it arrives). */
export function Skeleton({ className = 'h-4 w-full' }: { className?: string }) {
  return <div className={`skeleton ${className}`} aria-hidden />
}

/** A list or a page with nothing yet: an icon, one sentence and, when there is one, the action that fills it. */
export function EmptyState({ title, children, icon, action }: { title: string; children?: ReactNode; icon?: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-4 py-10 text-center">
      <div className="mb-1 flex size-12 items-center justify-center rounded-full bg-line/60 text-muted [&_svg]:size-6">{icon ?? <Inbox aria-hidden />}</div>
      <p className="font-medium">{title}</p>
      {children && <div className="max-w-md text-sm text-muted">{children}</div>}
      {action && <div className="mt-2 flex flex-wrap justify-center gap-2">{action}</div>}
    </div>
  )
}

/**
 * A feature the backend does not implement yet. Shows what is missing and
 * where its planned contract is documented, instead of fake data.
 */
export function Unavailable({ title, children, route, compact = false }: { title: string; children?: ReactNode; route?: string; compact?: boolean }) {
  return (
    <div className={`flex flex-col items-center justify-center gap-2 text-center ${compact ? 'px-3 py-5' : 'px-4 py-10'}`}>
      <Construction className="size-6 text-muted" aria-hidden />
      <p className="font-medium">{title}</p>
      {children && <div className="max-w-md text-sm text-muted">{children}</div>}
      {route && (
        <p className="text-xs text-muted">
          {t('states.plannedRoute')}<code className="rounded bg-bg-2 px-1 py-0.5">{route}</code>{t('states.seeAPICONTRACTMd')}
        </p>
      )}
    </div>
  )
}

/** Retry of what only a new start of the page brings back (the live connection of the server). */
export const reloadPage = () => window.location.reload()

export function ErrorState({ error, onRetry, compact = false }: { error: unknown; onRetry?: () => void; compact?: boolean }) {
  if (error instanceof UnavailableError) {
    return <Unavailable title={t('states.featureNotAvailable')} route={error.route} compact={compact}>{error.message}</Unavailable>
  }
  const auth = error instanceof ApiError && error.kind === 'auth'
  return (
    <div role="alert" className={`flex flex-col items-center justify-center gap-2 text-center ${compact ? 'py-5' : 'py-10'}`}>
      {auth ? <LockKeyhole className="size-6 text-warn" aria-hidden /> : <TriangleAlert className="size-6 text-err" aria-hidden />}
      <p className="font-medium">{auth ? t('common.signInRequired') : t('states.cannotLoadTheData')}</p>
      <p className="max-w-md text-sm text-muted">
        {auth ? t('states.reloadThePageToEnter') : describeError(error)}
      </p>
      {onRetry && (
        <Button size="sm" onClick={onRetry} icon={<RefreshCw className="size-3.5" aria-hidden />}>
          {t('states.retry')}
        </Button>
      )}
    </div>
  )
}
