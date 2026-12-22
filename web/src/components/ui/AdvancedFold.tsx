import { ChevronRight } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { t } from '../../lib/i18n'

/**
 * « Réglages avancés (n) »: rarely useful settings, folded until asked for.
 * `forceOpen` keeps it open, for a wrong value inside that a save button names.
 */
export function AdvancedFold({ count, forceOpen = false, children }: { count: number; forceOpen?: boolean; children: ReactNode }) {
  const [shown, setShown] = useState(false)
  const open = shown || forceOpen
  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setShown(!open)}
        className="inline-flex items-center gap-2 rounded-md border border-line px-3 py-1.5 text-sm hover:border-accent"
      >
        <ChevronRight className={`size-4 transition-transform ${open ? 'rotate-90' : ''}`} aria-hidden />
        {open ? t('advancedFold.hide') : t('advancedFold.show', { count })}
      </button>
      {open && (
        <div className="mt-3 space-y-3 rounded-lg border border-dashed border-line p-3">
          <p className="text-xs text-muted">{t('advancedFold.rarelyUseful')}</p>
          {children}
        </div>
      )}
    </div>
  )
}
