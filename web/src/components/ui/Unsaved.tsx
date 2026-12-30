import { useEffect, useState, type ReactNode } from 'react'
import { t } from '../../lib/i18n'
import { setUnsavedAsker, useUnsaved } from '../../lib/unsaved'
import { ConfirmDialog } from './Modal'

/**
 * The buttons of a form (Cancel, Save…) at its end. While `dirty`, they stay
 * in view at the bottom of the screen, in a bar saying the changes are not
 * saved yet, and leaving the page or the category asks first.
 */
export function SaveBar({ dirty, className = '', children }: { dirty: boolean; className?: string; children: ReactNode }) {
  useUnsaved(dirty)
  return (
    <div
      className={`flex flex-wrap items-center gap-3 ${
        dirty ? 'sticky bottom-[4.75rem] z-20 rounded-lg border border-warn/50 bg-bg-2/95 px-3 py-2 shadow-lg backdrop-blur lg:bottom-4' : className
      }`}
    >
      {dirty && (
        <span role="status" className="mr-auto text-sm font-medium text-warn">
          {t('unsaved.notSaved')}
        </span>
      )}
      {children}
    </div>
  )
}

/** The one question of the app before unsaved changes are lost. */
export function UnsavedDialog() {
  const [pending, setPending] = useState<(() => void) | null>(null)
  useEffect(() => {
    setUnsavedAsker((proceed) => setPending(() => proceed))
    return () => setUnsavedAsker(null)
  }, [])
  return (
    <ConfirmDialog
      open={pending !== null}
      title={t('unsaved.title')}
      message={t('unsaved.message')}
      confirmLabel={t('unsaved.leave')}
      cancelLabel={t('unsaved.stay')}
      danger
      onConfirm={() => {
        const proceed = pending
        setPending(null)
        proceed?.()
      }}
      onCancel={() => setPending(null)}
    />
  )
}
